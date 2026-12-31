//! Putting a turn off until an instant.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_protocol::go_values::REFUSAL_NOT_FOUND;
use attn_protocol::{SnoozeTurnMessage, WakeTurnMessage};
use attn_rt::golang::{quote, timeparse};
use attn_rt::receive::{
    Denied, From, Holds, Recovery, Refusal, Rules, SocketCaller, within_profile,
};
use serde_json::Value;

use crate::prelude::*;
use crate::turn::{outcome, serve_turn};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

macro_rules! checks {
    ($message:ident, $on_app:ident, $on_socket:ident) => {
        async fn $on_app(d: &Daemon, profile: &str, m: &$message) -> Result<(), Denied> {
            let caller = m
                .caller_session_id
                .as_ref()
                .map_or("", attn_protocol::SessionID::as_str);
            d.require_session_in_profile(profile, caller).await?;
            d.require_session_in_profile(profile, m.session_id.as_str())
                .await
        }

        async fn $on_socket(d: &Daemon, profile: &str, m: &$message) -> Result<(), Denied> {
            let caller = m
                .caller_session_id
                .as_ref()
                .map_or("", attn_protocol::SessionID::as_str);
            d.require_session_in_profile(profile, caller).await?;
            let own = d
                .require_session_in_profile(profile, m.session_id.as_str())
                .await;
            own.map_err(|_| Denied {
                reason: format!("unknown live session {}", m.session_id.as_str().trim()),
                refusal: Some(REFUSAL_NOT_FOUND),
            })
        }
    };
}

checks!(SnoozeTurnMessage, snooze_on_app, snooze_on_socket);

checks!(WakeTurnMessage, wake_on_app, wake_on_socket);

pub fn register(f: &mut Features) {
    serve_turn!(f, SnoozeTurnMessage, snooze_turn_app, snooze_on_app);
    serve_turn!(f, WakeTurnMessage, wake_turn_app, wake_on_app);
    f.commands.socket(
        Daemon::snooze_turn_socket,
        within_profile(|d: &Daemon, profile, m: &SnoozeTurnMessage| {
            Box::pin(snooze_on_socket(d, profile, m))
        })
        .caller_in(|m| {
            m.caller_session_id
                .as_ref()
                .map(attn_protocol::SessionID::as_str)
        }),
        Recovery::Served,
    );
    f.commands.socket(
        Daemon::wake_turn_socket,
        within_profile(|d: &Daemon, profile, m: &WakeTurnMessage| {
            Box::pin(wake_on_socket(d, profile, m))
        })
        .caller_in(|m| {
            m.caller_session_id
                .as_ref()
                .map(attn_protocol::SessionID::as_str)
        }),
        Recovery::Served,
    );
}

#[methods]
impl Daemon {
    async fn snooze_turn_app(self: Arc<Self>, from: From<Self>, m: SnoozeTurnMessage) {
        let snoozed = self.snooze_turn(m.session_id.as_str(), &m.until).await;
        let (named, request) = ((m.cmd.as_str(), "snooze"), m.request_id.as_deref());
        self.answer_turn_command(&from.client, named, m.session_id.as_str(), request, snoozed)
            .await;
    }

    async fn wake_turn_app(self: Arc<Self>, from: From<Self>, m: WakeTurnMessage) {
        let woken = self.wake_turn(m.session_id.as_str()).await;
        let (named, request) = ((m.cmd.as_str(), "unsnooze"), m.request_id.as_deref());
        self.answer_turn_command(&from.client, named, m.session_id.as_str(), request, woken)
            .await;
    }

    async fn snooze_turn_socket(self: Arc<Self>, _: SocketCaller, m: SnoozeTurnMessage) -> Value {
        let caller = m
            .caller_session_id
            .as_ref()
            .map_or("", attn_protocol::SessionID::as_str);
        let snoozed = async {
            self.authorize_snooze(caller, m.session_id.as_str(), "snooze")
                .await?;
            self.snooze_turn(m.session_id.as_str(), &m.until).await
        };
        outcome(snoozed.await)
    }

    async fn wake_turn_socket(self: Arc<Self>, _: SocketCaller, m: WakeTurnMessage) -> Value {
        let caller = m
            .caller_session_id
            .as_ref()
            .map_or("", attn_protocol::SessionID::as_str);
        let woken = async {
            self.authorize_snooze(caller, m.session_id.as_str(), "unsnooze")
                .await?;
            self.wake_turn(m.session_id.as_str()).await
        };
        outcome(woken.await)
    }

    pub async fn authorize_snooze(
        &self,
        caller: &str,
        session: &str,
        action: &str,
    ) -> Result<(), HandlerError> {
        let id = session.trim();
        let Some(session) = self
            .store
            .across_profiles("load session to authorize snooze")
            .session(id)
            .await
        else {
            return Err(unknown(id));
        };
        self.require_act_on_session(caller.trim(), &session, action)
            .await
    }

    pub async fn snooze_turn(
        self: &Arc<Self>,
        session: &str,
        until: &str,
    ) -> Result<(), HandlerError> {
        let id = session.trim();
        if self
            .store
            .across_profiles("verify session is open before snoozing turn")
            .session(id)
            .await
            .is_none()
        {
            return Err(unknown(id));
        }
        let Ok(at) = timeparse::rfc3339(until.trim().as_bytes()) else {
            let until = quote(until);
            return Err(format!("session {id}: until {until} is not an RFC3339 instant").into());
        };
        if !self.snoozing(Some(at)) {
            return Err(format!(
                "session {id}: until {until} is in the past; choose a future instant"
            )
            .into());
        }
        let saved = self.monitor_command(id, "snooze", Some(at), "").await?;
        match saved.applied {
            true => Ok(()),
            false => Err(format!("session {id}: could not save snooze").into()),
        }
    }

    pub async fn wake_turn(self: &Arc<Self>, session: &str) -> Result<(), HandlerError> {
        let id = session.trim();
        if self
            .store
            .across_profiles("verify session is open before waking turn")
            .session(id)
            .await
            .is_none()
        {
            return Err(unknown(id));
        }
        let saved = self.monitor_command(id, "wake", None, "").await?;
        match saved.applied {
            true => Ok(()),
            false => Err(format!("session {id}: could not save unsnooze").into()),
        }
    }
}

fn unknown(id: &str) -> HandlerError {
    format!("unknown live session {id}").into()
}
