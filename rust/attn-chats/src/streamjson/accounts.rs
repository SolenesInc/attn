use attn_adapters::claude::{Account as CliAccount, Found};
use attn_harness::Error;
use attn_harness::harness::{Accounts, Installation, SignInAnswer};
use attn_protocol::{ChatInstallResult, ChatProvider, ChatProviderStatus, ChatSignIn};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use super::Harness;
use crate::chat::{Account, machine_name};

const LOGIN: [&str; 2] = ["auth", "login"];
const LOGOUT: [&str; 2] = ["auth", "logout"];

/// Anthropic's install of Claude Code on macOS and Linux, as https://code.claude.com/docs/en/setup gives it on 2026-12-20.
const INSTALL_CLAUDE: &str = "Install it as https://code.claude.com/docs/en/setup says: curl -fsSL https://claude.ai/install.sh | bash";

const NO_DOWNLOAD: &str = "attn downloads no Claude Code";

fn account_status(account: &CliAccount) -> ChatProviderStatus {
    match account.signed_in() {
        true => ChatProviderStatus::Ready,
        false => ChatProviderStatus::SignedOut,
    }
}

fn optional(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

impl Harness {
    async fn read_provider(&self, ctx: &CancelCtx, refresh: bool) -> Result<ChatProvider, Error> {
        self.chats.off().await?;
        let def = self.chats.def();
        let mut provider = ChatProvider {
            id: def.provider_id().into(),
            name: def.harness.display_name.clone(),
            kind: def.id().clone(),
            ..ChatProvider::default()
        };
        let health = self.chats.health().await;
        if health.installation == Installation::Missing {
            provider.status = ChatProviderStatus::NotInstalled;
            provider.message = optional(self.not_installed());
            return Ok(provider);
        }
        let found = match self.found(ctx, &health.executable, refresh).await {
            Ok(found) => found,
            Err(err) => {
                provider.status = ChatProviderStatus::Unavailable;
                provider.message = Some(err.to_string());
                return Ok(provider);
            }
        };
        provider.version = optional(found.version.clone());
        if let Some(err) = &found.err {
            provider.status = ChatProviderStatus::Unavailable;
            provider.message = optional(found.health()).or_else(|| Some(err.to_string()));
            return Ok(provider);
        }
        provider.sign_in = vec!["terminal".into()];
        provider.status = account_status(&found.account);
        if provider.status == ChatProviderStatus::Ready {
            provider.account = optional(found.account.label());
        }
        provider.can_sign_out = found.account.signs_out().then_some(true);
        Ok(provider)
    }

    async fn found(
        &self,
        ctx: &CancelCtx,
        executable: &str,
        refresh: bool,
    ) -> Result<Found, Error> {
        if !refresh && let Some(found) = self.cli.found(executable).await {
            return Ok(found);
        }
        self.cli.discover(ctx, executable).await
    }

    fn not_installed(&self) -> String {
        let machine = machine_name();
        let name = &self.chats.def().harness.display_name;
        format!("{name} is not installed on {machine}. {INSTALL_CLAUDE}")
    }

    async fn command(&self, args: [&str; 2]) -> Result<Vec<String>, Error> {
        self.chats.off().await?;
        let mut command = vec![self.executable().await?];
        command.extend(args.map(String::from));
        Ok(command)
    }

    async fn account(&self, ctx: &CancelCtx) -> Result<Account, Error> {
        let found = self.cli.discover(ctx, &self.executable().await?).await?;
        match found.err {
            Some(err) => Err(err.into()),
            None => Ok(Account {
                status: account_status(&found.account),
                label: found.account.label(),
            }),
        }
    }
}

impl Accounts for Harness {
    fn provider<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        refresh: bool,
    ) -> BoxFuture<'a, Result<ChatProvider, Error>> {
        Box::pin(self.read_provider(ctx, refresh))
    }

    fn sign_in<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<ChatSignIn, Error>> {
        Box::pin(async move { Ok(self.chats.sign_in_with(self.command(LOGIN).await?)) })
    }

    fn sign_in_answer<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        flow: &'a str,
        answer: SignInAnswer,
    ) -> BoxFuture<'a, Result<ChatSignIn, Error>> {
        Box::pin(self.chats.terminal_ended(flow, answer, self.account(ctx)))
    }

    fn sign_out<'a>(
        &'a self,
        _: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Option<ChatSignIn>, Error>> {
        Box::pin(async move { Ok(Some(self.chats.sign_out_with(self.command(LOGOUT).await?))) })
    }

    fn install<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: bool,
    ) -> BoxFuture<'a, Result<ChatInstallResult, Error>> {
        Box::pin(async move {
            self.chats.off().await?;
            Err(format!("{NO_DOWNLOAD}. {INSTALL_CLAUDE}").into())
        })
    }

    fn remove<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.chats.off().await?;
            let yours = "the Claude Code installed on this machine is yours to remove";
            Err(format!("{NO_DOWNLOAD}, so attn removes none; {yours}").into())
        })
    }
}
