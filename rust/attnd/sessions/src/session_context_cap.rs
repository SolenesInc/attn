use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_harness::harness::{Kind, Request};
use attn_protocol::{SessionContextWindowCapResultMessage, SetSessionContextWindowCapMessage};
use attn_rt::bus::Event;
use attn_rt::receive::{From, Holds, Recovery, Refusal, Rules, SocketCaller, within_profile};
use serde_json::Value;

use crate::prelude::*;
use crate::turn::outcome;
use attnd_base::daemon::facts::SESSION_CAP_CHANGED;
use attnd_base::daemon::settings_registry::CONTEXT_WINDOW_CAPS;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::set_session_context_window_cap_app,
        Holds,
        within_profile(
            |d: &Daemon, profile, m: &SetSessionContextWindowCapMessage| {
                Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
            },
        ),
        Recovery::Served,
        Rules {
            refuses: Some(
                |d: &Daemon,
                 client: &Arc<WsClient>,
                 m: &SetSessionContextWindowCapMessage,
                 why: &Refusal| {
                    d.answer_context_window_cap(client, m, Err(why.reason().into()));
                },
            ),
            ..Rules::default()
        },
    );
    f.commands.socket(
        Daemon::set_session_context_window_cap_socket,
        within_profile(
            |d: &Daemon, profile, m: &SetSessionContextWindowCapMessage| {
                Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
            },
        ),
        Recovery::Served,
    );
}

#[methods]
impl Daemon {
    async fn set_session_context_window_cap_app(
        self: Arc<Self>,
        from: From<Self>,
        m: SetSessionContextWindowCapMessage,
    ) {
        let set = self.set_session_context_window_cap(m.session_id.as_str(), m.cap);
        let set = set.await.map_err(|err| err.to_string());
        self.answer_context_window_cap(&from.client, &m, set);
    }

    fn answer_context_window_cap(
        &self,
        client: &Arc<WsClient>,
        m: &SetSessionContextWindowCapMessage,
        set: Result<(), String>,
    ) {
        let answer = SessionContextWindowCapResultMessage {
            session_id: m.session_id.clone(),
            cap: m.cap,
            success: set.is_ok(),
            error: set.err(),
            ..SessionContextWindowCapResultMessage::new()
        };
        self.send_to_client(client, &answer);
    }

    async fn set_session_context_window_cap_socket(
        self: Arc<Self>,
        _: SocketCaller,
        m: SetSessionContextWindowCapMessage,
    ) -> Value {
        outcome(
            self.set_session_context_window_cap(m.session_id.as_str(), m.cap)
                .await,
        )
    }

    async fn set_session_context_window_cap(
        self: &Arc<Self>,
        session: &str,
        cap: i64,
    ) -> Result<(), HandlerError> {
        let id = session.trim();
        if id.is_empty() {
            return Err("missing session_id".into());
        }
        let Some(session) = self
            .store
            .across_profiles("load session after profile guard to set context cap")
            .session(id)
            .await
        else {
            return Err("session not found".into());
        };
        let (least, most) = CONTEXT_WINDOW_CAPS;
        if cap != 0 && !(least..=most).contains(&cap) {
            return Err(format!(
                "context window cap must be 0 (no cap) or between {least} and {most} tokens; got {cap}"
            )
            .into());
        }
        let harness = self.harnesses().find(&session.agent)?;
        let kind = Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal);
        let capped = Request {
            context_cap: true,
            ..Request::default()
        };
        harness.accept(&self.facts_or_none(&harness.id, kind), &capped)?;
        if session.context_window_cap.unwrap_or_default() == cap {
            return Ok(());
        }
        let store = self.store.for_profile(session.profile_id.as_str());
        let facts = vec![Event::new(SESSION_CAP_CHANGED, id)];
        if !store.set_session_context_window_cap(id, cap, facts).await {
            return Err("persist context-window cap failed".into());
        }
        self.announce_committed().await;
        if self.session_live(id).await {
            let (d, id) = (self.clone(), id.to_string());
            self.life.go("reloadSessionAgent", async move {
                d.reload_session_agent(&id).await;
            });
        }
        Ok(())
    }
}
