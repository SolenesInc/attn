use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_protocol::{RenameResultMessage, RenameSessionMessage};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::golang::quote;
use attn_rt::receive::{From, Holds, Recovery, Refusal, Rules, SocketCaller, within_profile};
use attn_store::SESSION_NAME_RUNES;
use serde_json::Value;

use crate::prelude::*;
use crate::turn::outcome;
use attnd_base::daemon::facts::SESSION_RENAMED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const AGENT_SHELL: &str = "shell";

pub fn register(f: &mut Features) {
    f.commands.app(
        |d: Arc<Daemon>, from: From<Daemon>, m: RenameSessionMessage| async move {
            let (client, session) = (
                from.client.clone(),
                m.session_id.as_str().trim().to_string(),
            );
            let work = d.clone().rename_session_app(from, m);
            d.beside_in_order_when_remote(&client, &session, work).await;
        },
        Holds,
        within_profile(|d: &Daemon, profile, m: &RenameSessionMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(
                |d: &Daemon, client: &Arc<WsClient>, m: &RenameSessionMessage, why: &Refusal| {
                    d.answer_rename(client, m, Err(why.reason()));
                },
            ),
            ..Rules::default()
        },
    );
    f.commands.socket(
        Daemon::rename_session_socket,
        within_profile(|d: &Daemon, profile, m: &RenameSessionMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
    );
}

#[methods]
impl Daemon {
    async fn rename_session_app(self: Arc<Self>, from: From<Self>, m: RenameSessionMessage) {
        let renamed = self
            .rename_session(m.session_id.as_str(), &m.label, "")
            .await;
        let renamed = renamed.map_err(|err| err.to_string());
        self.answer_rename(
            &from.client,
            &m,
            renamed.as_ref().copied().map_err(String::as_str),
        );
    }

    fn answer_rename(
        &self,
        client: &Arc<WsClient>,
        m: &RenameSessionMessage,
        renamed: Result<(), &str>,
    ) {
        let answer = RenameResultMessage {
            cmd: "rename_session".into(),
            id: attn_protocol::SessionID::new(m.session_id.as_str().trim()),
            success: renamed.is_ok(),
            error: renamed.err().map(Into::into),
            ..RenameResultMessage::new()
        };
        self.send_to_client(client, &answer);
        self.answer_command(client, m.request_id.as_deref(), renamed);
    }

    async fn rename_session_socket(
        self: Arc<Self>,
        _: SocketCaller,
        m: RenameSessionMessage,
    ) -> Value {
        outcome(
            self.rename_session(m.session_id.as_str(), &m.label, "")
                .await,
        )
    }

    /// Names an open session, and the bot or the routine whose chat it is. `by` is the session that asks, or empty for the
    /// user.
    pub async fn rename_session(
        self: &Arc<Self>,
        session: &str,
        label: &str,
        by: &str,
    ) -> Result<(), HandlerError> {
        let (id, label) = (session.trim(), label.trim());
        if id.is_empty() {
            return Err("missing session_id".into());
        }
        let long = label.chars().count();
        if long > SESSION_NAME_RUNES {
            let label = quote(label);
            return Err(format!(
                "name {label} is {long} characters, over the {SESSION_NAME_RUNES}-character limit"
            )
            .into());
        }
        let Some(session) = self
            .store
            .across_profiles("load session being renamed")
            .session(id)
            .await
        else {
            return Err(format!("session not found: {id}").into());
        };
        if label.is_empty() && session.agent != AGENT_SHELL {
            return Err(
                "name cannot be empty for an agent; only shell terminals have automatic titles"
                    .into(),
            );
        }
        let ctx = CancelCtx::background();
        if let Some(renamed) = self.rename_bot_or_routine_of(&ctx, id, label, by).await {
            return renamed;
        }
        let renamed = vec![Event::new(SESSION_RENAMED, id)];
        self.store
            .for_profile(session.profile_id.as_str())
            .update_session_label(id, label, renamed)
            .await?;
        self.announce_committed().await;
        self.link_renamed(id, label).await;
        Ok(())
    }
}
