//! What the end of a session's terminal means for the session.

use std::sync::Arc;

use attn_foundation::who::Party;
use attn_rt::pausepoint;
use attn_session_monitor::Exit;
use attn_store::SessionClose;
use serde::Serialize;

use crate::daemon::Daemon;
use crate::daemon::facts::SESSION_PTY_EXITED;
use crate::pausepoints;

#[derive(Serialize)]
struct PtyExit<'a> {
    terminal: &'a str,
    exit_code: i64,
    signal: &'a str,
}

impl Daemon {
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
        self.publish_fact_with(SESSION_PTY_EXITED, session, &exited)
            .await;
        if let Some(monitor) = self.session_monitor(session) {
            monitor.record_exit_published(exit).await;
        }
        pausepoint::at(pausepoints::SESSION_EXIT_OBSERVED).await;
        self.broadcast_session_state_changed(session).await;
        ran_command
    }

    async fn finish_command_terminal(&self, session: &str, exit: &Exit) -> bool {
        let intent = self.store.launch_intent(session).await;
        let Some(command) = intent.and_then(|intent| intent.command) else {
            return false;
        };
        let stopped = exit.stopped || !exit.signal.is_empty();
        let code = if stopped { -1 } else { exit.code };
        self.release_outpost_command(session, &command.outpost_id, code)
            .await;
        true
    }

    pub async fn close_normally_exited_session(self: &Arc<Self>, session: &str) {
        if self.session_close_error(session).await.is_err() {
            return;
        }
        let closed = SessionClose {
            by: Some(Party::session(session).actor()),
            reason: "exited normally".into(),
            ..SessionClose::default()
        };
        match self.begin_session_close(session, closed, None).await {
            Ok(closing) => drop(self.finish_session_close(closing).await),
            Err(err) => self.logf(&format!("closing normally exited session {session}: {err}")),
        }
    }
}
