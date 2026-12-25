use std::sync::Arc;

use attn_protocol::Session;
use attn_store::{SessionLaunch, default_session_label};
use serde_json::{Map, Value, json};

use super::wire_launch;
use crate::daemon::facts::*;
use crate::daemon::{Daemon, Features};
use crate::repositories::session_pull_requests::SESSION_PULL_REQUEST_CHANGED;
use crate::terminals::TERMINAL_BINDINGS_UPDATED;

pub const SESSIONS_UPDATED: &str = "sessions_updated";

/// What the app is told of a session's facts.
pub fn register(f: &mut Features) {
    f.snapshot(SESSIONS_UPDATED, sessions_of);
    f.first_screen(sessions_of);
    let rules = &mut f.projections;
    rules.on([SESSION_REGISTERED], |d, event| async move {
        d.broadcast_session("session_registered", &event.subject)
            .await;
        d.project_garden_seeds().await;
        d.project_snapshot(TERMINAL_BINDINGS_UPDATED).await;
    });
    rules.on(
        [
            SESSION_LAUNCH_CHANGED,
            SESSION_RENAMED,
            SESSION_TITLE_CHANGED,
            SESSION_TERMINAL_BUILD_CHANGED,
            SESSION_STATE_CHANGED,
            SESSION_PULL_REQUEST_CHANGED,
        ],
        |d, event| async move {
            d.broadcast_session("session_state_changed", &event.subject)
                .await
        },
    );
    rules.on([SESSION_TERMINATED], |d, _| async move {
        d.project_snapshot(SESSIONS_UPDATED).await
    });
    rules.on([SESSION_CLOSED], |d, event| async move {
        if let Some(entry) = d.decode_fact::<Value>(&event) {
            d.publish_session_message(
                entry["profile_id"].as_str().unwrap_or_default(),
                &json!({"event": "session_closed", "session_ledger_entry": entry}),
            );
        }
        d.project_snapshot(TERMINAL_BINDINGS_UPDATED).await;
    });
    rules.on([SESSION_UNREGISTERED], |d, event| async move {
        if let Some(session) = d.decode_fact::<Value>(&event) {
            d.publish_session_message(
                session["profile_id"].as_str().unwrap_or_default(),
                &json!({"event": "session_unregistered", "session": session}),
            );
        }
        d.project_snapshot(TERMINAL_BINDINGS_UPDATED).await;
        d.project_garden_seeds().await;
    });
    rules.on(
        [
            SESSION_REGISTERED,
            SESSION_REREGISTERED,
            SESSION_UNREGISTERED,
        ],
        |d, event| async move {
            for delegate in d.delegates_below(&event.subject).await {
                d.broadcast_session("session_state_changed", &delegate)
                    .await;
            }
        },
    );
    rules.on([SESSION_PTY_EXITED], |d, event| async move {
        let Some(exit) = d.decode_fact::<Value>(&event) else {
            return;
        };
        let terminal = exit["terminal"].as_str().filter(|id| !id.is_empty());
        let mut exited = json!({"event": "session_exited", "id": terminal.unwrap_or(&event.subject), "session_id": event.subject, "exit_code": exit["exit_code"]});
        if exit["signal"].as_str().is_some_and(|signal| !signal.is_empty()) {
            exited["signal"] = exit["signal"].clone();
        }
        d.publish_to_session_owner(&event.subject, &exited).await;
    });
    rules.on([SESSION_RESPAWNED], |d, event| async move {
        let respawn: Value = d.decode_fact(&event).unwrap_or_default();
        let terminal = respawn["terminal"].as_str().filter(|id| !id.is_empty());
        let respawned =
            json!({"event": "runtime_respawned", "id": terminal.unwrap_or(&event.subject)});
        d.publish_to_session_owner(&event.subject, &respawned).await;
    });
    rules.on([SESSION_PTY_RESIZED], |d, event| async move {
        let Some(mut resized) = d.decode_fact::<Value>(&event) else {
            return;
        };
        resized["event"] = json!("pty_resized");
        resized["id"] = json!(event.subject);
        let Some(session) = d.terminals.showing(&event.subject) else {
            return;
        };
        d.publish_to_session_owner(&session, &resized).await;
    });
}

/// The field is left out when there is no session. An outpost shows those of every profile.
async fn sessions_of(d: Arc<Daemon>, profile: String) -> Result<Map<String, Value>, String> {
    let sessions = if d.enrollment_status().is_outpost() {
        d.store.sessions("").await
    } else {
        d.store.sessions_of_profile(&profile, "").await
    };
    let sessions = d.sessions_for_broadcast(sessions).await;
    let shown = (!sessions.is_empty()).then(|| ("sessions".into(), json!(sessions)));
    Ok(shown.into_iter().collect())
}

impl Daemon {
    pub async fn session_for_broadcast(&self, session: Session) -> Session {
        let launch = self.store.session_launch(&session.id).await;
        let mut shown = [self.decorated_session(session, launch).await];
        self.show_push_bells(&mut shown).await;
        self.show_dispatches(&mut shown).await;
        self.show_pull_requests(&mut shown).await;
        let [shown] = shown;
        shown
    }

    pub async fn sessions_for_broadcast(&self, sessions: Vec<Session>) -> Vec<Session> {
        let mut launches = self.store.session_launches().await;
        let mut shown = Vec::with_capacity(sessions.len());
        for session in sessions {
            let launch = launches.remove(&session.id);
            shown.push(self.decorated_session(session, launch).await);
        }
        self.show_push_bells(&mut shown).await;
        self.show_dispatches(&mut shown).await;
        self.show_pull_requests(&mut shown).await;
        shown
    }

    async fn decorated_session(
        &self,
        mut session: Session,
        launch: Option<SessionLaunch>,
    ) -> Session {
        session.launch = launch.map(wire_launch);
        session.terminal_exit = self.store.session_exit(&session.id).await;
        let reason = match session.terminal_exit {
            Some(_) => "process_exited".into(),
            None => self.monitors.reason(&session.id, &session.state),
        };
        session.state_reason = Some(reason).filter(|reason| !reason.is_empty());
        self.show_shell_title(&mut session);
        session
    }

    pub fn show_shell_title(&self, session: &mut Session) {
        if session.agent == "shell" && session.state != "launching" {
            session.title = Some(default_session_label(&session.directory, &session.id));
        }
    }

    async fn publish_to_session_owner(&self, session: &str, message: &Value) {
        match self.store.session_profile_id(session).await {
            Ok(owner) => self.publish_session_message(&owner, message),
            Err(err) => self.logf(&format!("the profile of session {session}: {err}")),
        }
    }

    pub async fn broadcast_session(&self, event: &str, id: &str) {
        if let Some(session) = self.store.session(id).await {
            let session = self.session_for_broadcast(session).await;
            self.publish_session_message(
                &session.profile_id,
                &json!({"event": event, "session": session}),
            );
        }
    }
}
