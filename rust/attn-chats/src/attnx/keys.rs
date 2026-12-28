use super::check::Plan;
use crate::chat::{at_millis, millis_of};
use attn_foundation::setting::{
    ATTNX_ANTHROPIC_KEY, ATTNX_OPEN_AI_KEY, ATTNX_OPEN_CODE_KEY, Setting,
};
use attn_harness::Error;
use attn_harness::chatlog::{Failure, FailureKind};
use attn_protocol::{ChatConnection, ChatLimit, ChatPayer};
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

/// Who answers for a model.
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
    serves: &'static [&'static str],
    address: &'static str,
    pub(super) key: &'static Setting,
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
        serves: &[OPEN_AI],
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
        serves: &["anthropic"],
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
        serves: &[OPEN_CODE, GO],
        env: "OPENCODE_API_KEY",
        address: "ATTNX_OPENCODE_URL",
        key: &ATTNX_OPEN_CODE_KEY,
    },
];

impl Provider {
    pub(super) fn serving(prefix: &str) -> Option<&'static Provider> {
        PROVIDERS
            .iter()
            .find(|provider| provider.serves.contains(&prefix))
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

    fn payers(&self, signed: bool, plan: &Plan) -> Vec<ChatPayer> {
        if signed && let Some(name) = self.sign_in_name {
            return vec![ChatPayer {
                serves: self.id.into(),
                name: name.into(),
                label: name.into(),
                short: name.into(),
                per_token: false,
                detail: None,
            }];
        }
        if self.id == OPEN_CODE {
            let mut payers = Vec::new();
            if plan.has_go != Some(false) {
                payers.push(ChatPayer {
                    serves: GO.into(),
                    name: "Go plan".into(),
                    short: if plan.has_go.is_some() { "Go" } else { "key" }.into(),
                    label: "OpenCode Go".into(),
                    per_token: false,
                    detail: None,
                });
            }
            payers.push(ChatPayer {
                serves: OPEN_CODE.into(),
                name: "Pay as you go".into(),
                short: "balance".into(),
                label: "OpenCode balance".into(),
                per_token: true,
                detail: Some(
                    "From your balance. OpenCode does not tell attn how much is left.".into(),
                ),
            });
            return payers;
        }
        let (name, label, short) = match self.sign_in_name {
            Some(name) => {
                let paid = format!("{name} (API)");
                (paid.clone(), paid.clone(), paid)
            }
            None => (
                format!("Your {} key", self.name),
                format!("{} key", self.name),
                "key".into(),
            ),
        };
        vec![ChatPayer {
            serves: self.id.into(),
            name,
            label,
            short,
            per_token: true,
            detail: None,
        }]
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
        let mut facts = self.standing.lock();
        self.connections.changed(p.id);
        if set {
            facts
                .keys
                .insert(p.id, KeyState::Accepted(self.host.clock().now()));
        } else {
            facts.keys.remove(p.id);
        }
        if p.id == OPEN_CODE {
            facts.plan = plan.unwrap_or_default();
        }
    }

    async fn has_key(&self, provider: &Provider) -> bool {
        !self.host.setting(provider.key).await.is_empty()
    }

    pub(super) async fn connections(&self, account: Option<&Account>) -> Vec<ChatConnection> {
        let facts = self.standing.lock().clone();
        let now = millis_of(self.host.clock().wall()) / 1000;
        let mut connections = Vec::new();
        for p in &PROVIDERS {
            let set = self.has_key(p).await;
            let mut connection = ChatConnection {
                id: p.id.into(),
                name: p.name.into(),
                logo: p.logo(),
                serves: p.serves.iter().copied().map(String::from).collect(),
                key_set: Some(set),
                key_setting: Some(p.key.key.to_string()),
                key_page: Some(p.page.into()),
                key_starts: Some(p.key_starts.iter().copied().map(String::from).collect()),
                sign_in_name: p.sign_in_name.map(String::from),
                model_group: p.model_group.map(String::from),
                console: Some(p.console.into()),
                usage_page: p.usage_page.map(String::from),
                state: "none".into(),
                ..ChatConnection::default()
            };
            if p.sign_in_name.is_some() {
                connection.sign_in = vec!["terminal".into()];
            }
            let Some(account) = account else {
                connections.push(connection);
                continue;
            };
            let signed = p.id == OPEN_AI && account.chatgpt.is_some();
            if p.id == OPEN_AI {
                connection.can_sign_out = signed.then_some(true);
                connection.account = account
                    .chatgpt
                    .as_ref()
                    .map(|plan| plan.email.clone())
                    .filter(|email| !email.is_empty());
            }
            if set && !signed {
                connection.since = facts.keys.get(p.id).map(KeyState::since);
            }
            if !p.answers_with(account, set) {
                if signed {
                    connection.state = "ended".into();
                }
                connection.message = Some(p.needs(account));
            } else if !signed && facts.refused(p.id) {
                connection.state = "refused".into();
                connection.message = Some(format!(
                    "{} refused the key. Replace it in Settings → Chat.",
                    p.name
                ));
            } else {
                connection.state = "connected".into();
                let payers = p.payers(signed, &facts.plan);
                connection.payer = if p.id == OPEN_CODE && facts.plan.has_go.is_none() {
                    Some(format!("{} key", p.name))
                } else {
                    payers.first().map(|payer| payer.label.clone())
                };
                connection.payers = Some(payers);
                if p.id == OPEN_CODE {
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
            }
            connections.push(connection);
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
            let kind = match provider.id == OPEN_AI {
                true => FailureKind::SignedOut,
                false => FailureKind::KeyRefused,
            };
            return Err(Failure::new(kind, cannot_answer(&account, [provider])).into());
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
    [MCP_SERVERS_ENV, "ATTNX_CHATGPT_URL", "ATTNX_MODELS_URL"]
        .into_iter()
        .chain(own)
        .collect()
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
