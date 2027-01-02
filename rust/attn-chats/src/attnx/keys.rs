use super::check::{Plan, tested_with};
use crate::chat::{UNSUBSCRIBED, at_millis, limit_in_words, millis_of};
use attn_foundation::setting::{
    ATTNX_ANTHROPIC_KEY, ATTNX_OPEN_AI_KEY, ATTNX_OPEN_CODE_KEY, Setting,
};
use attn_harness::Error;
use attn_harness::chatlog::{Failure, FailureKind};
use attn_protocol::{ChatConnection, ChatLimit, ChatPayer};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, golang};
use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use super::Attnx;
use super::accounts::{Account, ReadAccount, SIGN_IN_ENDED};
use super::spawn::MCP_SERVERS_ENV;
use super::wire::ModelRef;

pub(super) const OPEN_AI: &str = "openai";
pub(super) const OPEN_CODE: &str = "opencode";
pub(super) const GO: &str = "opencode-go";
const CHATGPT_URL: &str = "ATTNX_CHATGPT_URL";
const NO_GO: &str = "This OpenCode key has no Go subscription.";

#[derive(Clone, Copy)]
pub(super) enum KeyState {
    Accepted(SystemTime),
    Refused(SystemTime),
}

impl KeyState {
    fn since(&self) -> String {
        let (Self::Accepted(at) | Self::Refused(at)) = self;
        golang::rfc3339_nano(*at)
    }
}

#[derive(Default, Clone)]
pub(super) struct Standing {
    keys: HashMap<&'static str, KeyState>,
    pub unavailable: HashSet<String>,
    pub plan: Plan,
    pub last_failure: u64,
}

impl Standing {
    fn refused(&self, id: &str) -> bool {
        matches!(self.keys.get(id), Some(KeyState::Refused(_)))
    }

    pub(super) fn observe(&mut self, id: &'static str, state: KeyState) {
        if self.refused(id) != matches!(state, KeyState::Refused(_)) {
            self.keys.insert(id, state);
        }
    }
}

/// Who answers for a model, and the one key that pays for all it `sells`.
pub(super) struct Provider {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    pub(super) env: &'static str,
    pub(super) root: &'static str,
    pub(super) list: &'static str,
    page: &'static str,
    console: &'static str,
    usage_page: Option<&'static str>,
    sign_in_name: Option<&'static str>,
    model_group: Option<&'static str>,
    key_starts: &'static [&'static str],
    sells: &'static [Sold],
    address: &'static str,
    pub(super) key: &'static Setting,
}

/// What people see as a provider: models under one prefix, paid in one way.
struct Sold {
    prefix: &'static str,
    name: &'static str,
}

pub(super) static PROVIDERS: [Provider; 3] = [
    Provider {
        id: OPEN_AI,
        name: "OpenAI",
        root: "https://api.openai.com",
        list: "/v1/models",
        page: "https://platform.openai.com/api-keys",
        console: "OpenAI Platform",
        usage_page: Some("https://chatgpt.com/codex/settings/usage"),
        sign_in_name: Some("ChatGPT"),
        model_group: Some("GPT models"),
        key_starts: &["sk-"],
        sells: &[Sold {
            prefix: OPEN_AI,
            name: "OpenAI",
        }],
        env: "OPENAI_API_KEY",
        address: "OPENAI_BASE_URL",
        key: &ATTNX_OPEN_AI_KEY,
    },
    Provider {
        id: "anthropic",
        name: "Anthropic",
        root: "https://api.anthropic.com",
        list: "/v1/models",
        page: "https://console.anthropic.com/settings/keys",
        console: "Anthropic Console",
        usage_page: None,
        sign_in_name: None,
        model_group: Some("Claude models"),
        key_starts: &["sk-ant-"],
        sells: &[Sold {
            prefix: "anthropic",
            name: "Anthropic",
        }],
        env: "ANTHROPIC_API_KEY",
        address: "ANTHROPIC_BASE_URL",
        key: &ATTNX_ANTHROPIC_KEY,
    },
    Provider {
        id: OPEN_CODE,
        name: "OpenCode",
        root: "https://opencode.ai",
        list: "/inference/v1/models",
        page: "https://opencode.ai/console",
        console: "OpenCode Console",
        usage_page: Some("https://opencode.ai/console"),
        sign_in_name: None,
        model_group: None,
        key_starts: &["oc_sk_"],
        sells: &[
            Sold {
                prefix: GO,
                name: "OpenCode Go",
            },
            Sold {
                prefix: OPEN_CODE,
                name: "OpenCode",
            },
        ],
        env: "OPENCODE_API_KEY",
        address: "ATTNX_OPENCODE_URL",
        key: &ATTNX_OPEN_CODE_KEY,
    },
];

impl Provider {
    pub(super) fn serving(prefix: &str) -> Option<&'static Provider> {
        PROVIDERS
            .iter()
            .find(|provider| provider.sells.iter().any(|sold| sold.prefix == prefix))
    }

    pub(super) fn of(model: &str) -> Option<&'static Provider> {
        Self::serving(&ModelRef::of(model)?.provider)
    }

    pub(super) fn for_key(key: &str) -> Option<&'static Provider> {
        PROVIDERS.iter().find(|p| p.key.key == key)
    }

    fn logo(&self) -> Option<String> {
        let name = match self.id {
            OPEN_AI => "codex",
            "anthropic" => "claude",
            id => id,
        };
        let provider = attn_adapters::chatdef::of(name)?
            .harness
            .provider
            .as_ref()?;
        Some(provider.logo.hash()).filter(|hash| !hash.is_empty())
    }

    fn payer(&self, sold: &Sold, signed: bool, plan: &Plan) -> ChatPayer {
        let named = |name: String, short: &str, per_token| ChatPayer {
            serves: sold.prefix.into(),
            label: name.clone(),
            short: short.into(),
            name,
            per_token,
            detail: None,
        };
        match self.sign_in_name {
            Some(name) if signed => named(name.into(), name, false),
            Some(name) => {
                let paid = format!("{name} (API)");
                named(paid.clone(), &paid, true)
            }
            None if sold.prefix == GO => {
                let short = if plan.has_go.is_some() {
                    "included"
                } else {
                    "key"
                };
                named(sold.name.into(), short, false)
            }
            None if sold.prefix == OPEN_CODE => ChatPayer {
                detail: Some(
                    "From your balance. OpenCode does not tell attn how much is left.".into(),
                ),
                ..named(sold.name.into(), "balance", true)
            },
            None => ChatPayer {
                label: format!("{} key", self.name),
                ..named(format!("Your {} key", self.name), "key", true)
            },
        }
    }

    fn needs(&self, account: &Account) -> String {
        let (name, key) = (self.name, &self.key.key);
        if self.id != OPEN_AI {
            return format!("{name} needs an API key in {key}");
        }
        match account.has_ended() {
            true => format!(
                "{SIGN_IN_ENDED}: sign in again in Settings → Chat, or sign out there to use the API key in {key}"
            ),
            false => format!(
                "{name} needs a sign-in with ChatGPT, in Settings → Chat, or an API key in {key}"
            ),
        }
    }

    fn connection(
        &self,
        sold: &Sold,
        set: bool,
        account: Option<&Account>,
        facts: &Standing,
        now: i64,
    ) -> ChatConnection {
        let mut connection = ChatConnection {
            id: sold.prefix.into(),
            name: sold.name.into(),
            logo: self.logo(),
            serves: vec![sold.prefix.into()],
            key_set: Some(set),
            key_setting: Some(self.key.key.to_string()),
            key_page: Some(self.page.into()),
            key_starts: Some(self.key_starts.iter().copied().map(String::from).collect()),
            sign_in_name: self.sign_in_name.map(String::from),
            model_group: self.model_group.map(String::from),
            console: Some(self.console.into()),
            usage_page: self.usage_page.map(String::from),
            state: "none".into(),
            ..ChatConnection::default()
        };
        if self.sign_in_name.is_some() {
            connection.sign_in = vec!["terminal".into()];
        }
        let Some(account) = account else {
            return connection;
        };
        let signed = self.id == OPEN_AI && account.chatgpt.is_some();
        if self.id == OPEN_AI {
            connection.can_sign_out = signed.then_some(true);
            connection.account = account
                .chatgpt
                .as_ref()
                .map(|plan| plan.email.clone())
                .filter(|email| !email.is_empty());
        }
        if set && !signed {
            connection.since = facts.keys.get(self.id).map(KeyState::since);
        }
        if !self.answers_with(account, set) {
            if signed {
                connection.state = "ended".into();
                connection.payer = self.sign_in_name.map(String::from);
            }
            connection.message = Some(self.needs(account));
            return connection;
        }
        if !signed && facts.refused(self.id) {
            connection.state = "refused".into();
            connection.payer = Some(self.payer(sold, signed, &facts.plan).label);
            connection.message = Some(format!(
                "{} refused the key. Replace it in Settings → Chat.",
                self.name
            ));
            return connection;
        }
        if sold.prefix == GO && facts.plan.has_go == Some(false) {
            connection.state = UNSUBSCRIBED.into();
            connection.message = Some(NO_GO.into());
            return connection;
        }
        connection.state = "connected".into();
        let payer = self.payer(sold, signed, &facts.plan);
        connection.payer = Some(payer.label.clone());
        connection.payers = Some(vec![payer]);
        if sold.prefix == GO {
            let limits: Vec<_> = facts
                .plan
                .limits
                .iter()
                .filter(|l| l.resets_at > now)
                .cloned()
                .collect();
            connection.message = limit_message(&limits, now);
            connection.limits = Some(limits).filter(|limits| !limits.is_empty());
        }
        connection
    }

    /// Whether its models answer now. A sign-in with ChatGPT goes before the key, also once it has ended.
    fn answers_with(&self, account: &Account, has_key: bool) -> bool {
        match self.id == OPEN_AI && account.chatgpt.is_some() {
            true => account.is_signed_in(),
            false => has_key,
        }
    }
}

pub(super) fn cannot_answer<'a>(
    account: &Account,
    providers: impl IntoIterator<Item = &'a Provider>,
) -> String {
    let needs = providers
        .into_iter()
        .map(|provider| provider.needs(account));
    needs.collect::<Vec<_>>().join("; ")
}

/// The keys for an attnx, as entries of its environment, and the providers that it can ask with them.
pub(super) struct Keys {
    pub(super) env: Vec<String>,
    pub(super) of: Vec<String>,
}

impl Attnx {
    pub(super) async fn key_changed(&self, p: &Provider) {
        let mut plan = None;
        if p.id == OPEN_CODE {
            let checked = self.checked.lock().take();
            if let Some(checked) = checked {
                match self.host.secret(self.host.life().ctx(), p.key).await {
                    Ok(key) => plan = checked.for_key(&key),
                    Err(_) => self.host.logf("could not read the saved OpenCode key"),
                }
            }
        }
        let set = self.has_key(p).await;
        {
            let mut facts = self.standing.lock();
            self.connections.changed(p.id);
            if set {
                facts
                    .keys
                    .insert(p.id, KeyState::Accepted(self.host.clock().now()));
            } else {
                facts.keys.remove(p.id);
            }
            if p.id != OPEN_CODE {
                return;
            }
            facts.plan = plan.unwrap_or_default();
        }
        self.show_limits().await;
    }

    async fn has_key(&self, provider: &Provider) -> bool {
        !self.host.setting(provider.key).await.is_empty()
    }

    /// The limit of the plan that resets then, as a failure names it, or nothing for one attn has not read.
    pub(super) fn limit_resetting_at(&self, resets_at: i64) -> String {
        let facts = self.standing.lock();
        let reached = (facts.plan.limits.iter()).find(|limit| limit.resets_at == resets_at);
        reached.map_or_else(String::new, |limit| limit_in_words(&limit.name))
    }

    pub(super) async fn connections(&self, account: Option<&Account>) -> Vec<ChatConnection> {
        let facts = self.standing.lock().clone();
        let now = millis_of(self.host.clock().wall()) / 1000;
        let mut connections = Vec::new();
        for p in &PROVIDERS {
            let set = self.has_key(p).await;
            for sold in p.sells {
                connections.push(p.connection(sold, set, account, &facts, now));
            }
        }
        connections
    }

    /// The providers whose models answer now.
    pub(super) async fn answering(&self, account: &Account) -> Vec<&'static Provider> {
        let mut answering = Vec::new();
        for provider in &PROVIDERS {
            let signed = provider.id == OPEN_AI && account.is_signed_in();
            if provider.answers_with(account, self.has_key(provider).await)
                && (signed || !self.standing.lock().refused(provider.id))
            {
                answering.push(provider);
            }
        }
        answering
    }

    pub(super) async fn keys(&self, ctx: &CancelCtx, model: &str) -> Result<Keys, Error> {
        let account = self.account(ctx, ReadAccount::Probe).await?;
        let (mut env, mut of) = (Vec::new(), Vec::new());
        for provider in &PROVIDERS {
            let key = self.host.secret(ctx, provider.key).await?;
            if !key.is_empty() && !(provider.id == OPEN_AI && account.chatgpt.is_some()) {
                env.push(format!("{}={key}", provider.env));
            }
            if provider.answers_with(&account, !key.is_empty()) {
                of.push(provider.id.to_string());
            }
        }
        let runs = Provider::of(model);
        if let Some(provider) = runs.filter(|runs| !of.iter().any(|id| id == runs.id)) {
            let why = cannot_answer(&account, [provider]);
            return Err(Failure::new(FailureKind::SignedOut, why).into());
        }
        if of.is_empty() {
            let why = cannot_answer(&account, &PROVIDERS);
            return Err(Failure::new(FailureKind::SignedOut, why).into());
        }
        Ok(Keys { env, of })
    }
}

/// The variables that attnx gets from attn or not at all.
pub(super) fn only_from_attn() -> Vec<&'static str> {
    let own = PROVIDERS.iter();
    let own = own.flat_map(|provider| [provider.env, provider.address]);
    [MCP_SERVERS_ENV, CHATGPT_URL, "ATTNX_MODELS_URL"]
        .into_iter()
        .chain(own)
        .collect()
}

impl Attnx {
    /// What attn puts into the environment of attnx instead of what the person's shell has there: the name alone for what
    /// is taken away. A test's attnx has folders of its own, so it never finds the person's sign-in with ChatGPT.
    pub(super) fn environment(&self) -> Result<Vec<String>, Error> {
        let own = only_from_attn().into_iter();
        let Some(stand_in) = tested_with()? else {
            return Ok(own.map(String::from).collect());
        };
        let own = own.map(|name| match name {
            "OPENAI_BASE_URL" => format!("{name}={stand_in}/v1"),
            "ANTHROPIC_BASE_URL" | "ATTNX_OPENCODE_URL" | CHATGPT_URL => {
                format!("{name}={stand_in}")
            }
            "ATTNX_MODELS_URL" => format!("{name}={stand_in}/catalog"),
            _ => name.into(),
        });
        let folders = ["XDG_CONFIG_HOME", "XDG_CACHE_HOME"].map(|name| {
            let folder = filepath::join(&[self.host.data_dir(), "attnx-test", name]);
            format!("{name}={folder}")
        });
        Ok(own.chain(folders).collect())
    }
}

fn limit_message(limits: &[ChatLimit], now: i64) -> Option<String> {
    let limit = limits
        .iter()
        .filter(|l| l.percent >= 100)
        .max_by_key(|l| l.resets_at)?;
    let reset = golang::rfc3339_local(at_millis(limit.resets_at.saturating_mul(1000)));
    let name = if limit.name.is_empty() {
        String::new()
    } else {
        format!("{} ", limit.name)
    };
    let today = golang::rfc3339_local(at_millis(now.saturating_mul(1000)));
    let time = &reset[11..16];
    let when = if today[..10] == reset[..10] {
        time.to_string()
    } else {
        format!("{time} on {}", &reset[..10])
    };
    Some(format!(
        "OpenCode Go is at its {name}limit. It resets at {when}. If Use balance is on in OpenCode Console, OpenCode takes it from your balance."
    ))
}
