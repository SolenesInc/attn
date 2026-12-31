//! The accounts and the installations of the harnesses that run chats.

use std::sync::Arc;

use attn_foundation::command::{Caller, ConnectionsArgs, HandlerError, Then};
use attn_harness::harness::{Accounts, Adapter, Kind, SignInAnswer};
use attn_protocol::{
    AgentCatalogMessage, AgentCatalogResult, ChatInstallMessage, ChatInstallResult,
    ChatInstallResultMessage, ChatProvidersMessage, ChatProvidersResult,
    ChatProvidersResultMessage, ChatRemoveMessage, ChatSignIn, ChatSignInAnswerMessage,
    ChatSignInMessage, ChatSignInResultMessage, ChatSignOutMessage, Command, ConnectionRow,
    ConnectionsResult,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, everyone};
use serde::Serialize;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.catalog_legacy("connections", Daemon::run_connections);
    let accounts = "chat provider accounts are machine-wide";
    let sign_in = "chat provider sign-in is machine-wide";
    f.commands.app(
        |d: Arc<Daemon>, from: From<Daemon>, m: ChatProvidersMessage| async move {
            let named = Named::new(&m.request_id, &m.host, &m.agent);
            d.answer_chat_providers(&from.client, named, m).await
        },
        Beside,
        everyone(accounts),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        |d: Arc<Daemon>, from: From<Daemon>, m: ChatSignOutMessage| async move {
            let named = Named::new(&m.request_id, &m.host, &m.agent);
            d.answer_chat_providers(&from.client, named, m).await
        },
        Beside,
        everyone("chat provider sign-out is machine-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        |d: Arc<Daemon>, from: From<Daemon>, m: ChatRemoveMessage| async move {
            let named = Named::new(&m.request_id, &m.host, &m.agent);
            d.answer_chat_providers(&from.client, named, m).await
        },
        Beside,
        everyone(accounts),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        |d: Arc<Daemon>, from: From<Daemon>, m: ChatSignInMessage| async move {
            let request = m.request_id.clone();
            d.answer_chat_sign_in(&from.client, request, m).await
        },
        Beside,
        everyone(sign_in),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        |d: Arc<Daemon>, from: From<Daemon>, m: ChatSignInAnswerMessage| async move {
            let request = m.request_id.clone();
            d.answer_chat_sign_in(&from.client, request, m).await
        },
        Beside,
        everyone(sign_in),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::answer_chat_install,
        Beside,
        everyone("harness installation is machine-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(true, Daemon::list_chat_providers);
    f.commands.machine(false, Daemon::sign_in_to_chat_provider);
    f.commands.machine(false, Daemon::take_chat_sign_in_answer);
    f.commands.machine(false, Daemon::sign_out_of_chat_provider);
    f.commands.machine(false, Daemon::install_chat_provider);
    f.commands.machine(false, Daemon::remove_chat_provider);
}

/// What a request about a provider names, which its answer repeats.
pub struct Named {
    request_id: String,
    host: String,
    agent: String,
}

impl Named {
    fn new(request: &str, host: &str, agent: &str) -> Named {
        Named {
            request_id: request.into(),
            host: host.into(),
            agent: agent.into(),
        }
    }
}

/// The adapter that runs the harness as a chat, which has accounts.
struct WithAccounts(Arc<dyn Adapter>);

impl WithAccounts {
    fn get(&self) -> &dyn Accounts {
        self.0.accounts().expect("it was looked up by its accounts")
    }
}

#[methods]
impl Daemon {
    async fn run_connections(
        self: Arc<Self>,
        ctx: CancelCtx,
        _: Caller,
        _: ConnectionsArgs,
    ) -> Result<Then, HandlerError> {
        let mut connections = Vec::new();
        for machine in self.machine_names().await? {
            let host = if machine.home {
                String::new()
            } else {
                machine.id
            };
            let name = match machine.name.is_empty() {
                true if machine.home => "home".into(),
                true => host.clone(),
                false => machine.name,
            };
            let row = |agent: &str, state: &str| ConnectionRow {
                agent: agent.into(),
                machine: name.clone(),
                provider: agent.into(),
                state: state.into(),
                payer: None,
            };
            let asked = AgentCatalogMessage {
                host: host.clone(),
                ..AgentCatalogMessage::new()
            };
            let catalog: Result<AgentCatalogResult, _> = self.call(&ctx, asked).await;
            let Ok(catalog) = catalog else {
                connections.push(row("—", "unreachable"));
                continue;
            };
            for agent in catalog.harnesses {
                let Some(chat) = agent.chat.filter(|chat| chat.offered) else {
                    continue;
                };
                if chat.installation == attn_protocol::HarnessInstallation::Missing {
                    connections.push(row(&agent.name, "not_installed"));
                    continue;
                }
                let asked = ChatProvidersMessage {
                    host: host.clone(),
                    agent: agent.id,
                    ..ChatProvidersMessage::new()
                };
                let result: Result<ChatProvidersResult, _> = self.call(&ctx, asked).await;
                let Ok(ChatProvidersResult { provider, .. }) = result else {
                    connections.push(row(&agent.name, "unavailable"));
                    continue;
                };
                if let Some(list) = provider.connections {
                    connections.extend(list.into_iter().map(|connection| ConnectionRow {
                        provider: connection.name,
                        payer: connection.payer,
                        ..row(&agent.name, &connection.state)
                    }));
                } else {
                    connections.push(row(&agent.name, provider.status.as_str()));
                }
            }
        }
        Then::answer(&ConnectionsResult { connections })
    }

    fn chat_accounts(&self, agent: &str) -> Result<WithAccounts, PartError> {
        let adapter = self.harnesses().find(agent)?.adapter(Kind::Chat);
        let with = adapter.filter(|adapter| adapter.accounts().is_some());
        let with = with.ok_or_else(|| format!("{agent} has no accounts to sign in to"))?;
        Ok(WithAccounts(with))
    }

    async fn list_chat_providers(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatProvidersMessage,
    ) -> Result<ChatProvidersResult, PartError> {
        let accounts = self.chat_accounts(&m.agent)?;
        let refresh = m.refresh.unwrap_or_default();
        Ok(ChatProvidersResult {
            provider: accounts.get().provider(&ctx, refresh).await?,
            sign_out: None,
        })
    }

    async fn sign_in_to_chat_provider(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatSignInMessage,
    ) -> Result<ChatSignIn, PartError> {
        let accounts = self.chat_accounts(&m.agent)?;
        accounts.get().sign_in(&ctx).await
    }

    async fn take_chat_sign_in_answer(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatSignInAnswerMessage,
    ) -> Result<ChatSignIn, PartError> {
        let accounts = self.chat_accounts(&m.agent)?;
        let answer = SignInAnswer {
            exited: m.exited,
            cancel: m.cancel.unwrap_or_default(),
        };
        accounts.get().sign_in_answer(&ctx, &m.flow, answer).await
    }

    async fn install_chat_provider(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatInstallMessage,
    ) -> Result<ChatInstallResult, PartError> {
        let accounts = self.chat_accounts(&m.agent)?;
        let cancel = m.cancel.unwrap_or_default();
        let result = accounts.get().install(&ctx, cancel).await?;
        if result.install.phase == attn_protocol::ChatInstallPhase::Succeeded {
            self.project_harness_catalog().await;
        }
        Ok(result)
    }

    async fn sign_out_of_chat_provider(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatSignOutMessage,
    ) -> Result<ChatProvidersResult, PartError> {
        let accounts = self.chat_accounts(&m.agent)?;
        let sign_out = accounts.get().sign_out(&ctx).await?;
        let refresh = sign_out.is_none();
        Ok(ChatProvidersResult {
            provider: accounts.get().provider(&ctx, refresh).await?,
            sign_out,
        })
    }

    async fn remove_chat_provider(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatRemoveMessage,
    ) -> Result<ChatProvidersResult, PartError> {
        let accounts = self.chat_accounts(&m.agent)?;
        accounts.get().remove(&ctx).await?;
        self.project_harness_catalog().await;
        Ok(ChatProvidersResult {
            provider: accounts.get().provider(&ctx, true).await?,
            sign_out: None,
        })
    }

    async fn answer_chat_providers<M: Command + Serialize + Send + 'static>(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        named: Named,
        m: M,
    ) {
        let mut result = ChatProvidersResultMessage {
            request_id: named.request_id,
            host: named.host,
            agent: named.agent,
            ..ChatProvidersResultMessage::new()
        };
        let answer: Result<ChatProvidersResult, _> = self.call(self.life.ctx(), m).await;
        match answer {
            Ok(answer) => {
                result.provider = Some(answer.provider);
                result.sign_out = answer.sign_out;
                result.success = true;
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(client, &result);
    }

    async fn answer_chat_sign_in<M: Command + Serialize + Send + 'static>(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        request_id: String,
        m: M,
    ) {
        let mut result = ChatSignInResultMessage {
            request_id,
            ..ChatSignInResultMessage::new()
        };
        match self.call(self.life.ctx(), m).await {
            Ok(sign_in) => {
                result.sign_in = Some(sign_in);
                result.success = true;
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(client, &result);
    }

    async fn answer_chat_install(self: Arc<Self>, from: From<Self>, m: ChatInstallMessage) {
        let mut result = ChatInstallResultMessage {
            request_id: m.request_id.clone(),
            host: m.host.clone(),
            agent: m.agent.clone(),
            ..ChatInstallResultMessage::new()
        };
        let answer: Result<ChatInstallResult, _> = self.call(self.life.ctx(), m).await;
        match answer {
            Ok(answer) => {
                result.install = Some(answer.install);
                result.provider = Some(answer.provider);
                result.success = true;
            }
            Err(err) => result.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &result);
    }
}
