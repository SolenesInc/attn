use std::collections::BTreeMap;

use attn_adapters::chatdef::Terminal;
use attn_harness::Error;
use attn_harness::harness::{Accounts, Installation, Kind, SignInAnswer, own_program};
use attn_protocol::{ChatInstallResult, ChatProvider, ChatProviderStatus, ChatSignIn};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;
use futures_util::future::BoxFuture;

use super::Harness;
use super::model::{Probed, SignIn};
use crate::chat::{Account, exists};

/// A command that signs in or out, typed in a terminal.
struct Typed {
    args: Vec<String>,
    env: BTreeMap<String, String>,
    terminal: Terminal,
}

impl Typed {
    fn of(terminal: &Terminal) -> Typed {
        Typed {
            args: terminal.args.iter().map(|arg| arg.to_string()).collect(),
            env: BTreeMap::new(),
            terminal: terminal.clone(),
        }
    }
}

pub(super) fn optional(text: &str) -> Option<String> {
    Some(text.to_string()).filter(|text| !text.is_empty())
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
            provider.message = optional(&health.reason);
            if let (version, true) = self.program.downloadable(ctx).await {
                (provider.can_install, provider.version) = (Some(true), optional(&version));
            }
            return Ok(provider);
        }
        if self.program.downloaded().await {
            provider.can_remove = Some(true);
            provider.update = optional(&self.program.newer(ctx).await);
        }
        let said = match self.said(ctx, refresh).await {
            Ok(said) => said,
            Err(err) => {
                provider.status = ChatProviderStatus::Unavailable;
                provider.message = optional(&err.to_string());
                return Ok(provider);
            }
        };
        provider.version = optional(&said.version);
        if self.login(&said).is_some() {
            provider.sign_in = vec!["terminal".into()];
        }
        let account = self.account_of(&said);
        if account.status == ChatProviderStatus::Ready {
            provider.account = optional(&account.label);
        }
        let signs_out = def.logout.is_some() && account.status != ChatProviderStatus::SignedOut;
        provider.can_sign_out = signs_out.then_some(true);
        provider.status = account.status;
        Ok(provider)
    }

    fn account_of(&self, said: &Probed) -> Account {
        let (status, label) = match &said.sign_in {
            SignIn::Out => (ChatProviderStatus::SignedOut, ""),
            SignIn::Unknown if self.chats.def().sign_in_unconfirmed => {
                (ChatProviderStatus::Unconfirmed, "")
            }
            SignIn::Unknown => (ChatProviderStatus::Ready, ""),
            SignIn::In { account } => (ChatProviderStatus::Ready, &account[..]),
        };
        Account {
            status,
            label: label.into(),
        }
    }

    async fn said(&self, ctx: &CancelCtx, refresh: bool) -> Result<Probed, Error> {
        let mut kept = self.probed.lock().await;
        if !refresh && let Some(said) = &*kept {
            return Ok(said.clone());
        }
        let said = self.probe(ctx).await?;
        *kept = Some(said.clone());
        Ok(said)
    }

    fn login(&self, said: &Probed) -> Option<Typed> {
        let def = self.chats.def();
        let Some(login) = said.logins.first() else {
            return def.login.as_ref().map(Typed::of);
        };
        let args = def.args.iter().map(|arg| arg.to_string());
        Some(Typed {
            args: args.chain(login.args.iter().cloned()).collect(),
            env: login.env.clone(),
            terminal: Terminal::default(),
        })
    }

    async fn start_sign_in(&self, ctx: &CancelCtx) -> Result<ChatSignIn, Error> {
        self.chats.off().await?;
        let said = self.said(ctx, true).await?;
        let Some(login) = self.login(&said) else {
            let name = &self.chats.def().harness.display_name;
            return Err(format!("{name} offers no sign-in attn can run in a terminal").into());
        };
        let (command, env) = self.typed(login).await?;
        Ok(ChatSignIn {
            env,
            ..self.chats.sign_in_with(command)
        })
    }

    async fn start_sign_out(&self) -> Result<ChatSignIn, Error> {
        self.chats.off().await?;
        let def = self.chats.def();
        let Some(logout) = &def.logout else {
            let name = &def.harness.display_name;
            return Err(format!("{name} has no sign-out attn can run").into());
        };
        let (command, env) = self.typed(Typed::of(logout)).await?;
        Ok(ChatSignIn {
            env,
            ..self.chats.sign_out_with(command)
        })
    }

    /// The command line to type, and the variables to type it with when it needs any.
    async fn typed(
        &self,
        typed: Typed,
    ) -> Result<(Vec<String>, Option<BTreeMap<String, String>>), Error> {
        let executable = self.terminal_executable(&typed.terminal).await?;
        let mut env = typed.env;
        let login_env = self.chats.host().login_env().await;
        if let Some(path) = self.agents().own_path(&executable, &login_env) {
            env.insert("PATH".into(), path);
        }
        let command = [vec![executable], typed.args].concat();
        Ok((command, Some(env).filter(|env| !env.is_empty())))
    }

    async fn terminal_executable(&self, typed: &Terminal) -> Result<String, Error> {
        let (host, def) = (self.chats.host(), self.chats.def());
        let of_terminal = self.terminal.as_ref().filter(|_| typed.of_terminal);
        let (kind, executable) = match of_terminal {
            Some(terminal) => (Kind::Terminal, terminal.facts().executable),
            None => (Kind::Chat, def.executable.clone()),
        };
        let found = host.executable(def.id(), kind, &executable, "").await;
        if found.is_err() && !typed.beside.is_empty() {
            let own = own_program(host.data_dir(), def.id(), Kind::Chat, &def.executable);
            let beside = filepath::join(&[&filepath::dir(&own), typed.beside]);
            if exists(&beside).await.unwrap_or(false) {
                return Ok(beside);
            }
        }
        found
    }

    async fn account(&self, ctx: &CancelCtx) -> Result<Account, Error> {
        Ok(self.account_of(&self.said(ctx, true).await?))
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

    fn sign_in<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<ChatSignIn, Error>> {
        Box::pin(self.start_sign_in(ctx))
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
        Box::pin(async move { self.start_sign_out().await.map(Some) })
    }

    fn install<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        cancel: bool,
    ) -> BoxFuture<'a, Result<ChatInstallResult, Error>> {
        Box::pin(async move {
            self.chats.off().await?;
            let provider = || self.read_provider(ctx, true);
            self.program.install(ctx, cancel, provider).await
        })
    }

    fn remove<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.chats.off().await?;
            self.program.remove().await
        })
    }
}
