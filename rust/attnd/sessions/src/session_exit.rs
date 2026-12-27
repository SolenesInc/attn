//! What the end of a session's terminal means for the session.

use std::sync::Arc;

use attn_foundation::who::Party;
use attn_protocol::TerminalExit;
use attn_rt::golang::rfc3339_nano;
use attn_rt::pausepoint;
use attn_session_monitor::Exit;
use attn_store::SessionClose;
use serde::Serialize;

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_PTY_EXITED;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[derive(Serialize)]
struct PtyExit<'a> {
    #[serde(skip_serializing_if = "str::is_empty")]
    terminal: &'a str,
    exit_code: i64,
    #[serde(skip_serializing_if = "str::is_empty")]
    signal: &'a str,
}

#[methods]
impl Daemon {
    /// The exit that the session's monitor holds. What the store has counts only for a session without a view.
    pub async fn shown_exit(&self, session: &str) -> Option<TerminalExit> {
        let Some(view) = self.session_runtime_view(session).await else {
            return self.store.session_exit(session).await;
        };
        view.exit.map(|exit| TerminalExit {
            code: exit.code,
            at: exit.at.map(rfc3339_nano).unwrap_or_default(),
            signal: Some(exit.signal.clone()).filter(|signal| !signal.is_empty()),
        })
    }

    pub async fn react_session_exit(self: &Arc<Self>, session: &str, exit: Exit) {
        self.release_exited_crew_binding(session).await;
        let ran_command = self.announce_run_exit(session, &exit).await;
        if ran_command || exit.code != 0 || !exit.signal.is_empty() || exit.stopped {
            return;
        }
        let (d, session) = (self.clone(), session.to_string());
        self.life.go("closeNormallyExitedSession", async move {
            d.close_normally_exited_session(&session).await;
        });
    }

    /// True for a terminal that ran a command for a connection to a machine.
    pub async fn announce_run_exit(self: &Arc<Self>, session: &str, exit: &Exit) -> bool {
        self.note_launch_exited(session, exit).await;
        let ran_command = self.finish_command_terminal(session, exit).await;
        let exited = PtyExit {
            terminal: &exit.terminal,
            exit_code: exit.code,
            signal: &exit.signal,
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "it tells of a program that exited, not of a store write"
        )]
        self.publish_fact_with(SESSION_PTY_EXITED, session, &exited)
            .await;
        if let Some(monitor) = self.session_monitor(session) {
            monitor.record_exit_published(exit).await;
        }
        pausepoint::at(pausepoints::SESSION_EXIT_OBSERVED).await;
        self.broadcast_session_state_changed(session).await;
        ran_command
    }

    pub async fn close_normally_exited_session(self: &Arc<Self>, session: &str) {
        if self.session_close_error(session).await.is_err() {
            return;
        }
        let closed = SessionClose {
            by: Some(Party::session(session).actor()),
            reason: "exited normally".into(),
            delegation_knows_why: true,
            ..SessionClose::default()
        };
        match self.begin_session_close(session, closed, None).await {
            Ok(closing) => drop(self.finish_session_close(closing).await),
            Err(err) => self.logf(&format!("closing normally exited session {session}: {err}")),
        }
    }
}
