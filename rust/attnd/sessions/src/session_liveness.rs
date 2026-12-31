//! Whether a session runs.

use attn_protocol::{Session, SessionKind, SessionState};
use attn_session_monitor::session_lifecycle::SessionPhase;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::terminals::registry::ViewMark;

pub struct Liveness {
    /// It launches or closes.
    changing: bool,
    state: SessionState,
    chat: bool,
    host: String,
    /// What the session's monitor says, when there is a view of one.
    seen_live: Option<bool>,
    /// What was last kept of a session whose monitor has no view.
    kept_live: bool,
    has_live_pty: bool,
}

impl Liveness {
    fn elsewhere(&self) -> bool {
        !self.host.is_empty() || self.chat
    }

    fn live(&self) -> bool {
        if self.changing || self.state == SessionState::Recoverable {
            return false;
        }
        if !self.host.is_empty() {
            return self.seen_live.unwrap_or(self.kept_live);
        }
        if self.chat {
            return self.seen_live.unwrap_or(true);
        }
        self.has_live_pty
    }
}

#[methods]
impl Daemon {
    pub async fn latest_view_mark(&self, session: &str) -> ViewMark {
        let view = self.session_runtime_view(session).await;
        let view = view.unwrap_or_default();
        ViewMark {
            epoch: view.record.core.epoch,
            revision: view.record.core.revision,
        }
    }

    async fn liveness(&self, session: &Session) -> Liveness {
        let mut facts = Liveness {
            changing: self.session_teardown_in_flight(&session.id)
                || self.is_session_launching(&session.id).await,
            state: session.state.clone(),
            chat: session.kind == SessionKind::Chat,
            host: self.session_host(&session.id).await,
            seen_live: None,
            kept_live: false,
            has_live_pty: false,
        };
        if facts.changing {
            return facts;
        }
        if !facts.host.is_empty() {
            let latest = self.latest_view_mark(&session.id).await;
            if self.terminals.started_since(&session.id, &latest) {
                facts.seen_live = Some(true);
                facts.state = SessionState::default();
                return facts;
            }
        }
        let mut shown_state = SessionState::default();
        if let Some(view) = self.committed_session_view(&session.id) {
            facts.seen_live = Some(view.record.core.live);
            shown_state = view.record.core.state;
        } else if let Some(view) = self.session_runtime_view(&session.id).await {
            facts.kept_live = view.record.core.live;
            shown_state = view.record.core.state;
        }
        if !shown_state.is_empty() {
            facts.state = shown_state;
        }
        if !facts.elsewhere() {
            let live = self.live_terminals().await;
            let shown = self.terminals.of(&session.id);
            facts.has_live_pty = shown
                .iter()
                .any(|terminal| live.contains(terminal.as_str()));
        }
        facts
    }

    pub async fn session_live(&self, id: &str) -> bool {
        match self
            .store
            .across_profiles("check session liveness by id")
            .session(id)
            .await
        {
            Some(session) => self.liveness(&session).await.live(),
            None => false,
        }
    }

    pub async fn terminal_live(&self, terminal: &str) -> bool {
        if let Some(session) = self.terminals.showing(terminal)
            && !self.session_host(&session).await.is_empty()
        {
            return self.session_live(&session).await;
        }
        self.live_terminals().await.contains(terminal)
    }

    /// The session's phase, after a look at whether it runs.
    pub async fn session_phase(&self, id: &str) -> SessionPhase {
        let phase = self.session_lifecycle_phase(id).await;
        if matches!(
            phase,
            SessionPhase::Closing | SessionPhase::Launching | SessionPhase::Closed
        ) {
            return phase;
        }
        let Some(session) = self
            .store
            .across_profiles("observe runtime phase of session")
            .session(id)
            .await
        else {
            return SessionPhase::Closed;
        };
        let facts = self.liveness(&session).await;
        let live = facts.live();
        let observed = if facts.state == SessionState::Recoverable || (facts.elsewhere() && !live) {
            SessionPhase::Recoverable
        } else if self.hidden(id).await {
            SessionPhase::Hidden
        } else if live {
            SessionPhase::Live
        } else {
            SessionPhase::Recoverable
        };
        self.sessions
            .lifecycles()
            .observe_runtime_phase(id, observed)
    }
}
