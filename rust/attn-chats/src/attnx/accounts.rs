use std::collections::BTreeMap;

use attn_harness::Error;
use attn_harness::harness::{Accounts, Installation, SignInAnswer};
use attn_protocol::{ChatInstallResult, ChatProvider, ChatProviderStatus, ChatSignIn};
use attn_rt::gojson::from_json;
use attn_rt::golang::tolerant_text;
use attn_rt::{CancelCtx, gojson};
use futures_util::future::BoxFuture;

use super::keys::OPEN_AI;
use super::{Attnx, Harness};
use crate::chat::{self, doing};

pub(super) const SIGN_IN_ENDED: &str = "The sign-in with ChatGPT has ended";

const SIGN_IN: &str = "sign-in";
const SIGN_OUT: &str = "sign-out";

from_json! {
    #[derive(Clone, PartialEq)]
    pub(super) struct Account {
        pub(super) chatgpt: Option<ChatGpt>,
    }

    #[derive(Clone, PartialEq)]
    pub(super) struct ChatGpt {
        pub(super) email: String,
        pub(super) ended: bool,
    }
}

impl Account {
    pub(super) fn is_signed_in(&self) -> bool {
        self.chatgpt.as_ref().is_some_and(|chatgpt| !chatgpt.ended)
    }

    pub(super) fn has_ended(&self) -> bool {
        self.chatgpt.as_ref().is_some_and(|chatgpt| chatgpt.ended)
    }
}

pub(super) enum ReadAccount {
    Cached,
    Probe,
    AfterSignIn,
    RefreshingModels,
}

impl Attnx {
    pub(super) async fn account(
        &self,
        ctx: &CancelCtx,
        read: ReadAccount,
    ) -> Result<Account, Error> {
        let mut known = self.known.lock().await;
        if matches!(read, ReadAccount::Cached)
            && let Some(known) = &*known
        {
            return Ok(known.clone());
        }
        let (executable, said) = self.run(ctx, &["account"]).await?;
        let account: Account = gojson::parse(&said)
            .map_err(|err| doing(format!("read the account of {executable}"), err))?;
        let before = known.replace(account.clone());
        if matches!(read, ReadAccount::AfterSignIn) || before.is_some_and(|was| was != account) {
            self.connections.changed(OPEN_AI);
            drop(known);
            self.forget_models().await;
            if !matches!(read, ReadAccount::RefreshingModels) {
                self.enqueue_refresh().await;
            }
        }
        Ok(account)
    }

    async fn version(&self, ctx: &CancelCtx) -> Result<String, Error> {
        let (_, said) = self.run(ctx, &["--version"]).await?;
        let said = tolerant_text(&said);
        let said = said.trim();
        Ok(said.strip_prefix("attnx ").unwrap_or(said).into())
    }

    async fn standing(&self, account: &Account) -> chat::Account {
        if let Some(chatgpt) = account.chatgpt.as_ref().filter(|chatgpt| !chatgpt.ended) {
            let label = match chatgpt.email.is_empty() {
                true => "ChatGPT".into(),
                false => chatgpt.email.clone(),
            };
            return chat::Account {
                status: ChatProviderStatus::Ready,
                label,
            };
        }
        let answering = self.answering(account).await.into_iter();
        let keys: Vec<String> = answering
            .map(|provider| format!("{} API key", provider.name))
            .collect();
        let status = match keys.is_empty() {
            true => ChatProviderStatus::SignedOut,
            false => ChatProviderStatus::Ready,
        };
        chat::Account {
            status,
            label: keys.join(", "),
        }
    }

    async fn after_sign_in(&self, ctx: &CancelCtx) -> Result<chat::Account, Error> {
        let account = self.account(ctx, ReadAccount::AfterSignIn).await?;
        if account.is_signed_in() {
            return Ok(self.standing(&account).await);
        }
        Ok(chat::Account {
            status: ChatProviderStatus::SignedOut,
            ..chat::Account::default()
        })
    }
}

impl Harness {
    async fn read_provider(&self, ctx: &CancelCtx, refresh: bool) -> Result<ChatProvider, Error> {
        self.chats.off().await?;
        let (def, program) = (self.chats.def(), &self.attnx.program);
        let mut provider = ChatProvider {
            id: def.provider_id().into(),
            name: def.harness.display_name.clone(),
            kind: def.id().clone(),
            ..ChatProvider::default()
        };
        let health = self.chats.health().await;
        if health.installation == Installation::Missing {
            provider.connections = Some(self.attnx.connections(None).await);
            provider.status = ChatProviderStatus::NotInstalled;
            provider.message = Some(health.reason);
            provider.can_install = Some(true);
            let (version, can) = program.downloadable(ctx).await;
            provider.version = can.then_some(version);
            return Ok(provider);
        }
        provider.version = self.attnx.version(ctx).await.ok();
        if program.downloaded().await {
            provider.can_remove = Some(true);
            let newer = Some(program.newer(ctx).await);
            provider.update = newer.filter(|newer| !newer.is_empty());
        }
        let read = if refresh {
            ReadAccount::Probe
        } else {
            ReadAccount::Cached
        };
        let account = match self.attnx.account(ctx, read).await {
            Ok(account) => account,
            Err(err) => {
                let known = self.attnx.known.lock().await.clone();
                provider.connections = Some(self.attnx.connections(known.as_ref()).await);
                provider.status = ChatProviderStatus::Unavailable;
                provider.message = Some(err.to_string());
                return Ok(provider);
            }
        };
        provider.connections = Some(self.attnx.connections(Some(&account)).await);
        let now = self.attnx.standing(&account).await;
        provider.sign_in = vec!["terminal".into()];
        provider.status = now.status;
        provider.account = Some(now.label).filter(|label| !label.is_empty());
        provider.message = account.has_ended().then(|| SIGN_IN_ENDED.into());
        provider.can_sign_out = account.chatgpt.is_some().then_some(true);
        Ok(provider)
    }

    async fn in_terminal(
        &self,
        command: &str,
        with: impl FnOnce(&chat::Harness, Vec<String>) -> ChatSignIn,
    ) -> Result<ChatSignIn, Error> {
        self.chats.off().await?;
        let command = vec![self.attnx.executable().await?, command.into()];
        let environment = self.attnx.environment()?.into_iter();
        let set = environment.filter_map(|set| {
            let (name, value) = set.split_once('=')?;
            Some((name.into(), value.into()))
        });
        let env: BTreeMap<String, String> = set.collect();
        Ok(ChatSignIn {
            env: Some(env).filter(|env| !env.is_empty()),
            ..with(&self.chats, command)
        })
    }
}

impl Accounts for Harness {
    fn check_key<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        setting: &'a str,
        value: &'a str,
        machine: &'a str,
    ) -> Option<BoxFuture<'a, Result<Option<String>, Error>>> {
        let provider = super::keys::Provider::for_key(setting)?;
        Some(Box::pin(async move {
            let (notice, checked) = provider.check(ctx, value, machine).await?;
            if checked.is_some() {
                *self.attnx.checked.lock() = checked;
            }
            Ok(notice)
        }))
    }

    fn provider<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        refresh: bool,
    ) -> BoxFuture<'a, Result<ChatProvider, Error>> {
        Box::pin(self.read_provider(ctx, refresh))
    }

    fn sign_in<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<ChatSignIn, Error>> {
        Box::pin(self.in_terminal(SIGN_IN, chat::Harness::sign_in_with))
    }

    fn sign_in_answer<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        flow: &'a str,
        answer: SignInAnswer,
    ) -> BoxFuture<'a, Result<ChatSignIn, Error>> {
        let account = self.attnx.after_sign_in(ctx);
        Box::pin(self.chats.terminal_ended(flow, answer, account))
    }

    fn sign_out<'a>(
        &'a self,
        _: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Option<ChatSignIn>, Error>> {
        let signing_out = self.in_terminal(SIGN_OUT, chat::Harness::sign_out_with);
        Box::pin(async move { signing_out.await.map(Some) })
    }

    fn install<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        cancel: bool,
    ) -> BoxFuture<'a, Result<ChatInstallResult, Error>> {
        Box::pin(async move {
            self.chats.off().await?;
            let provider = || async {
                if !cancel && self.chats.health().await.installation == Installation::Installed {
                    self.attnx.refresh_after_change().await;
                }
                self.read_provider(ctx, true).await
            };
            self.attnx.program.install(ctx, cancel, provider).await
        })
    }

    fn remove<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.chats.off().await?;
            self.attnx.program.remove().await?;
            self.attnx.forget_models().await;
            Ok(())
        })
    }
}
