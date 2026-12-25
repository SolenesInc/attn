use attn_foundation::setting::{ATTNX_ANTHROPIC_KEY, ATTNX_OPEN_AI_KEY, Setting};
use attn_harness::Error;
use attn_rt::CancelCtx;

use super::Attnx;
use super::accounts::{Account, SIGN_IN_ENDED};
use super::spawn::MCP_SERVERS_ENV;
use super::wire::ModelRef;

const OPEN_AI: &str = "openai";

/// Who answers for a model.
pub(super) struct Provider {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    env: &'static str,
    address: &'static str,
    pub(super) key: &'static Setting,
}

pub(super) static PROVIDERS: [Provider; 2] = [
    Provider {
        id: OPEN_AI,
        name: "OpenAI",
        env: "OPENAI_API_KEY",
        address: "OPENAI_BASE_URL",
        key: &ATTNX_OPEN_AI_KEY,
    },
    Provider {
        id: "anthropic",
        name: "Anthropic",
        env: "ANTHROPIC_API_KEY",
        address: "ANTHROPIC_BASE_URL",
        key: &ATTNX_ANTHROPIC_KEY,
    },
];

impl Provider {
    pub(super) fn of(model: &str) -> Option<&'static Provider> {
        let model = ModelRef::of(model)?;
        PROVIDERS
            .iter()
            .find(|provider| provider.id == model.provider)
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
    async fn has_key(&self, provider: &Provider) -> bool {
        !self.host.setting(provider.key).await.is_empty()
    }

    pub(super) async fn starts_on(&self, provider: &Provider, account: &Account) -> bool {
        self.has_key(provider).await || (provider.id == OPEN_AI && account.chatgpt.is_some())
    }

    /// The providers whose models answer now.
    pub(super) async fn answering(&self, account: &Account) -> Vec<&'static Provider> {
        let mut answering = Vec::new();
        for provider in &PROVIDERS {
            if provider.answers_with(account, self.has_key(provider).await) {
                answering.push(provider);
            }
        }
        answering
    }

    pub(super) async fn keys(&self, ctx: &CancelCtx, model: &str) -> Result<Keys, Error> {
        let account = self.account(ctx, true).await?;
        let (mut env, mut of) = (Vec::new(), Vec::new());
        for provider in &PROVIDERS {
            let key = self.host.secret(ctx, provider.key).await?;
            if !key.is_empty() {
                env.push(format!("{}={key}", provider.env));
            }
            if provider.answers_with(&account, !key.is_empty()) {
                of.push(provider.id.to_string());
            }
        }
        let runs = Provider::of(model);
        if let Some(provider) = runs.filter(|runs| !of.iter().any(|id| id == runs.id)) {
            return Err(cannot_answer(&account, [provider]).into());
        }
        if of.is_empty() {
            return Err(cannot_answer(&account, &PROVIDERS).into());
        }
        Ok(Keys { env, of })
    }
}

/// The variables that attnx gets from attn or not at all.
pub(super) fn only_from_attn() -> Vec<&'static str> {
    let own = PROVIDERS.iter();
    let own = own.flat_map(|provider| [provider.env, provider.address]);
    [MCP_SERVERS_ENV].into_iter().chain(own).collect()
}
