use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_foundation::who::Party;
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use attn_store::{SessionClose, SessionExitScreen, SessionExitWrite};
use attn_terminals::pty::Observation;
use attn_terminals::ptybackend::{Error, ExitInfo, Hooks, SharedArtifactRejection};
use serde_json::json;

use super::Daemon;
use super::facts::*;
use crate::pausepoints;

// Go's own numbers: removePTYSession tries 4 more times from 250 ms, each call within 2 s.
const REMOVAL_TIMEOUT: Duration = Duration::from_secs(2);
const REMOVAL_BACKOFF: Duration = Duration::from_millis(250);
const REMOVAL_RETRIES: usize = 4;
const EXIT_SCREEN_SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(3);
const EXIT_SCREEN_MAX_BYTES: usize = 256 << 10;

fn clamp_exit_screen_text(text: String) -> String {
    let Some(over) = text.len().checked_sub(EXIT_SCREEN_MAX_BYTES + 1) else {
        return text;
    };
    let mut tail = &text.as_bytes()[over + 1..];
    if let Some(cut) = tail.iter().position(|byte| *byte == b'\n') {
        tail = &tail[cut + 1..];
    }
    format!(
        "[exit screen truncated: {} bytes rendered, attn keeps the last {EXIT_SCREEN_MAX_BYTES}]\n{}",
        text.len(),
        String::from_utf8_lossy(tail)
    )
}

pub struct TerminalHooks(pub Weak<Daemon>);

impl TerminalHooks {
    fn with(&self, work: impl FnOnce(Arc<Daemon>) -> BoxFuture<()>) -> BoxFuture<()> {
        self.0
            .upgrade()
            .map_or_else(|| Box::pin(async {}) as BoxFuture<()>, work)
    }
}

impl Hooks for TerminalHooks {
    fn on_exit(&self, info: ExitInfo) -> BoxFuture<()> {
        self.with(|d| Box::pin(async move { d.handle_pty_exit(info).await }))
    }

    fn on_state(&self, id: String, observation: Observation) -> BoxFuture<()> {
        self.with(|d| Box::pin(async move { d.handle_pty_state(&id, &observation).await }))
    }

    fn on_title(&self, id: String, title: String) -> BoxFuture<()> {
        self.with(|d| Box::pin(async move { d.terminals.set_title(&id, title) }))
    }

    fn on_terminal_build(&self, id: String) -> BoxFuture<()> {
        self.with(|d| {
            Box::pin(async move {
                if let Some(session) = d.terminals.showing(&id) {
                    d.publish_fact(SESSION_TERMINAL_BUILD_CHANGED, &session)
                        .await;
                }
            })
        })
    }

    fn on_shared_artifact_rejected(
        &self,
        rejection: SharedArtifactRejection,
    ) -> BoxFuture<Result<(), String>> {
        let daemon = self.0.upgrade();
        Box::pin(async move {
            match daemon {
                Some(d) => d.handle_shared_artifact_rejected(rejection).await,
                None => Ok(()),
            }
        })
    }
}

impl Daemon {
    pub async fn handle_pty_state(&self, terminal: &str, observation: &Observation) {
        if let Some(session) = self.terminals.showing(terminal)
            && let Some(monitor) = self.session_monitor(&session, terminal).await
        {
            monitor.record_pty(observation).await;
        }
    }

    /// Whether the store has the state. `explained` says that its reason changed, which the store does not keep.
    pub async fn publish_state(&self, session_id: &str, state: &str, explained: bool) -> bool {
        let _monitor = self.monitors.lock_state(session_id.to_string()).await;
        let Some(session) = self.store.session(session_id).await else {
            return false;
        };
        if !self.store.session_runtime_records(session_id).await.live {
            return false;
        }
        if session.state == state {
            if explained {
                self.publish_fact(SESSION_STATE_CHANGED, session_id).await;
            }
            return true;
        }
        match self
            .save_session_runtime(session_id, state, true, None)
            .await
        {
            Ok(_) => {
                self.announce_committed().await;
                true
            }
            Err(err) => {
                self.logf(&format!("state of session {session_id}: {err}"));
                false
            }
        }
    }

    pub async fn handle_pty_exit(self: &Arc<Self>, info: ExitInfo) {
        let Some(_held) = self.life.hold("handlePTYExit") else {
            return self.logf(&format!("pty exit of {} during daemon stop is not an outcome; the next daemon recovers the session", info.id));
        };
        self.settle_pty_exit(&info).await;
        pausepoint::at(pausepoints::PTY_EXIT_HANDLED).await;
    }

    fn exit_of_superseded_runtime(&self, info: &ExitInfo) -> bool {
        !info.lifecycle_id.is_empty()
            && self
                .backend
                .runtime_lifecycle(&info.id)
                .is_some_and(|current| !current.is_empty() && current != info.lifecycle_id)
    }

    async fn settle_pty_exit(self: &Arc<Self>, info: &ExitInfo) {
        if self.exit_of_superseded_runtime(info) {
            return self.logf(&format!(
                "ignoring exit of a replaced runtime in terminal {}",
                info.id
            ));
        }
        pausepoint::at(pausepoints::PTY_EXIT_ACCEPTED).await;
        let owner = self.terminals.take_exiting(&info.id);
        pausepoint::at(pausepoints::PTY_EXIT_OWNER_RESOLVED).await;
        let Some(owner) = owner else {
            self.logf(&format!(
                "pty exit of terminal {}, which no session shows; removing its runtime",
                info.id
            ));
            self.terminals.take_stop(&info.id);
            self.terminals.forget_title(&info.id);
            return self.remove_retrying(&info.id, &info.lifecycle_id).await;
        };
        let session_id = owner.session;
        if !owner.bound {
            let stopped = self.terminals.take_stop(&info.id);
            self.terminals.forget_title(&info.id);
            self.remove_retrying(&info.id, &info.lifecycle_id).await;
            if self.store.session(&session_id).await.is_some() {
                return;
            }
            self.announce_run_exit(&session_id, stopped, info).await;
            return;
        }
        let ends = self.terminals.lock_end(session_id.clone()).await;
        if self.exit_of_superseded_runtime(info) {
            return self.logf(&format!(
                "ignoring exit of a replaced runtime in terminal {}",
                info.id
            ));
        }
        let stopped = self.terminals.take_stop(&info.id);
        if self.others_run(&session_id, std::slice::from_ref(&info.id)) {
            self.drop_terminal(&info.id).await;
            drop(ends);
            return self.logf(&format!(
                "terminal {} exited; session {session_id} runs on in its other terminals",
                info.id
            ));
        }
        if info.runtime_lost() && !stopped && self.store.session(&session_id).await.is_some() {
            drop(ends);
            return self.bring_back_lost_runtime(&session_id, info).await;
        }
        let exit = self.exit_of(&session_id, info).await;
        if let Some(monitor) = self.monitors.of(&session_id) {
            monitor.record_process_exit().await;
        }
        {
            let _monitor = self.monitors.lock_state(session_id.clone()).await;
            if let Some(session) = self.store.session(&session_id).await {
                let state = if session.state == "launching" {
                    "launching"
                } else {
                    "idle"
                };
                match self
                    .save_session_runtime(&session_id, state, false, Some(exit))
                    .await
                {
                    Ok(_) => self.announce_committed().await,
                    Err(err) => self.logf(&format!(
                        "exit view not applied: session={session_id} terminal={}: {err}",
                        info.id
                    )),
                }
            }
        }
        self.remove_retrying(&info.id, &info.lifecycle_id).await;
        drop(ends);
        pausepoint::at(pausepoints::PTY_EXIT_RUNTIME_REMOVED).await;
        self.release_exited_crew_binding(&session_id).await;
        let command_terminal = self.announce_run_exit(&session_id, stopped, info).await;
        if !command_terminal && info.exit_code == 0 && info.signal.is_empty() && !stopped {
            let d = self.clone();
            self.life.go("closeNormallyExitedSession", async move {
                d.close_normally_exited_session(&session_id).await
            });
        }
    }

    async fn bring_back_lost_runtime(self: &Arc<Self>, session_id: &str, info: &ExitInfo) {
        self.logf(&format!(
            "terminal {} lost its runtime; bringing session {session_id} back",
            info.id
        ));
        self.remove_retrying(&info.id, &info.lifecycle_id).await;
        {
            let _monitor = self.monitors.lock_state(session_id.to_string()).await;
            self.recover_runtime(session_id, "recoverable", false).await;
        }
        let size = self.terminals.owned_size(&info.id);
        let (cols, rows) = size.map_or((80, 24), |size| (size.cols, size.rows));
        if let Err(err) = self.revive(&info.id, cols, rows).await {
            self.logf(&format!(
                "session {session_id} lost its runtime and could not come back: {err}"
            ));
            self.release_exited_crew_binding(session_id).await;
            self.announce_run_exit(session_id, false, info).await;
        }
    }

    /// Whether the session was a terminal that an outpost waits for.
    async fn announce_run_exit(&self, session_id: &str, stopped: bool, info: &ExitInfo) -> bool {
        let command_terminal = self
            .finish_command_terminal(session_id, stopped, info)
            .await;
        let exited =
            json!({"terminal": info.id, "exit_code": info.exit_code, "signal": info.signal});
        let facts = vec![
            Event::with_payload(SESSION_PTY_EXITED, session_id, &exited),
            Event::new(SESSION_STATE_CHANGED, session_id),
        ];
        self.publish_facts(facts).await;
        pausepoint::at(pausepoints::SESSION_EXIT_OBSERVED).await;
        command_terminal
    }

    async fn exit_of(&self, session_id: &str, info: &ExitInfo) -> SessionExitWrite {
        let (ctx, _done) = CancelCtx::background().with_timeout(EXIT_SCREEN_SNAPSHOT_TIMEOUT);
        let mut screen = SessionExitScreen {
            session_id: session_id.into(),
            exit_code: i64::from(info.exit_code),
            exit_signal: info.signal.clone(),
            ..SessionExitScreen::default()
        };
        match self.backend.screen_snapshot(&ctx, &info.id).await {
            Ok(snapshot) => {
                if let Some(shown) = snapshot.screen
                    && let Some(text) = shown.text.filter(|text| !text.is_empty())
                {
                    (screen.text, screen.cols, screen.rows) = (
                        clamp_exit_screen_text(text),
                        i64::from(shown.cols),
                        i64::from(shown.rows),
                    );
                }
            }
            Err(err) => self.logf(&format!(
                "exit screen unavailable: session={session_id} err={err}"
            )),
        }
        SessionExitWrite {
            screen,
            at: self.clock.wall(),
        }
    }

    async fn close_normally_exited_session(self: &Arc<Self>, session_id: &str) {
        if self.session_close_error(session_id).await.is_err() {
            return;
        }
        let closed = SessionClose {
            by: Some(Party::session(session_id).actor()),
            reason: "exited normally".into(),
            ..SessionClose::default()
        };
        match self.begin_session_close(session_id, closed, None).await {
            Ok(teardown) => self.finish_session_close(teardown).await,
            Err(err) => self.logf(&format!(
                "closing normally exited session {session_id}: {err}"
            )),
        }
    }

    async fn remove_once(&self, terminal: &str, lifecycle: &str) -> Result<(), Error> {
        let (ctx, _done) = CancelCtx::background().with_timeout(REMOVAL_TIMEOUT);
        let removed = if lifecycle.is_empty() {
            self.backend.remove(&ctx, terminal).await
        } else {
            self.backend.remove_runtime(&ctx, terminal, lifecycle).await
        };
        match removed {
            Err(err) if !err.gone() => Err(err),
            _ => Ok(()),
        }
    }

    pub async fn remove_retrying(self: &Arc<Self>, terminal: &str, lifecycle: &str) {
        let Err(first) = self.remove_once(terminal, lifecycle).await else {
            return;
        };
        self.logf(&format!(
            "pty backend remove on exit failed for {terminal}: {first}"
        ));
        let (d, terminal, lifecycle) = (self.clone(), terminal.to_string(), lifecycle.to_string());
        self.life.go("removePTYSession", async move {
            let mut backoff = REMOVAL_BACKOFF;
            for _ in 0..REMOVAL_RETRIES {
                let mut retry = d.clock.new_timer("pty-removal-retry", backoff);
                tokio::select! {
                    biased;
                    () = d.life.done().cancelled() => return,
                    _ = retry.fired() => {}
                }
                if d.remove_once(&terminal, &lifecycle).await.is_ok() {
                    return;
                }
                backoff *= 2;
            }
            d.logf(&format!(
                "pty backend remove still failing after retries for {terminal}: {first}"
            ));
        });
    }
}
