//! What the end of a session's terminal means for the session.

use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_foundation::who::Party;
use attn_machine::jobs::{Failure, HandlerConfig};
use attn_protocol::TerminalExit;
use attn_rt::golang::rfc3339_nano;
use attn_rt::pausepoint;
use attn_session_monitor::Exit;
use attn_store::SessionClose;
use serde::Serialize;

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_PTY_EXITED;
use attnd_base::pausepoints;
use attnd_base::sessions::session_exit::{KIND, close_job, ended_normally};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const CRASH_EXIT_TOLD: &str = "session-exit-told";

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        max_concurrent: usize::MAX,
        ..HandlerConfig::default()
    };
    f.job(KIND, Runs::Everywhere, config, |d, _, job| async move {
        d.close_normally_exited_session(&job.unique_key).await?;
        Ok(String::new())
    });
}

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
            return self
                .store
                .across_profiles("read stored exit for session without monitor view")
                .session_exit(session)
                .await;
        };
        view.record.exit.map(|exit| TerminalExit {
            code: exit.code,
            at: exit.at.map(rfc3339_nano).unwrap_or_default(),
            signal: Some(exit.signal.clone()).filter(|signal| !signal.is_empty()),
        })
    }

    pub async fn react_session_exit(self: &Arc<Self>, session: &str, exit: Exit) {
        self.release_exited_crew_binding(session).await;
        let ran_command = self.announce_run_exit(session, &exit).await;
        if ran_command || !ended_normally(&exit) {
            return;
        }
        crashpoint::at(CRASH_EXIT_TOLD).await;
        let Some(runner) = self.jobs.runner() else {
            return self.logf(&format!(
                "session {session} exited, but no job can close it"
            ));
        };
        if let Err(err) = runner.enqueue(KIND, close_job(session).options).await {
            self.logf(&format!(
                "queue the close of exited session {session}: {err}"
            ));
        }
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

    /// Safe to run twice. A session that runs again shows no exit.
    async fn close_normally_exited_session(self: &Arc<Self>, session: &str) -> Result<(), Failure> {
        drop(self.lock_terminal_ends(session).await);
        if self
            .store
            .across_profiles("check whether exited session is still open")
            .session(session)
            .await
            .is_none()
            || self.copied_session(session).await
        {
            return Ok(());
        }
        let view = self.session_runtime_view(session).await;
        let Some(exit) = view.and_then(|view| view.record.exit) else {
            return Ok(());
        };
        if !ended_normally(&exit) || self.launch_decides_after(session, &exit).await {
            return Ok(());
        }
        if exit.held {
            return Err(Failure::not_now("the exit is not settled yet"));
        }
        let intent = self.store.launch_intent(session).await;
        if intent.is_some_and(|intent| intent.command.is_some()) {
            return Ok(());
        }
        self.release_exited_crew_binding(session).await;
        if self.session_close_error(session).await.is_err() {
            return Ok(());
        }
        let closed = SessionClose {
            by: Some(Party::session(session).actor()),
            reason: "exited normally".into(),
            delegation_knows_why: true,
            ..SessionClose::default()
        };
        match self.begin_session_close(session, closed, None).await {
            Ok(closing) => {
                drop(self.finish_session_close(closing).await);
                Ok(())
            }
            Err(err) if self.outpost_unreachable(&err) => Err(Failure::not_now(err.to_string())),
            Err(err) => Err(err.to_string().into()),
        }
    }

    /// Whether the launch of the session goes on without the program that ended: it was cut or failed, or still holds the
    /// exit back. Closing waits for a launch that is about to end.
    async fn launch_decides_after(&self, session: &str, exit: &Exit) -> bool {
        let ends_soon = self.sessions.lifecycles().launch_active(session) && !exit.held;
        !ends_soon && self.has_stored_launch(session).await
    }
}
