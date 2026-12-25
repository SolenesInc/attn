use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use attn_foundation::who::Party;
use attn_harness::harness::{Kind, StateAuthority, TerminalEvent, TurnStarts};
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_protocol::go_values::STATE_LAUNCHING;
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, CancelCtx, golang, pausepoint};
use attn_session_monitor::{Cause, Change, Exit, Origin};
use attn_store::SessionClose;
use attn_terminals::pty::{
    Observation, PROGRAM_DONE, PROGRAM_IDLE, PROGRAM_WORKING, SOURCE_PROGRAM_STATUS,
    claims_protocol_state,
};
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
        _: SharedArtifactRejection,
    ) -> BoxFuture<Result<(), String>> {
        Box::pin(async { Err("this daemon shows no notifications yet".into()) })
    }
}

impl Daemon {
    pub async fn handle_pty_state(self: &Arc<Self>, terminal: &str, observation: &Observation) {
        let Some(session) = self.terminals.showing(terminal) else {
            return;
        };
        let monitor = self.monitor_in_terminal(terminal, &session).await;
        let changed = match monitor {
            Some(monitor) => monitor.record_pty(observation).await,
            None => false,
        };
        let status = observation.source == SOURCE_PROGRAM_STATUS;
        if status && observation.claim == PROGRAM_WORKING {
            let working = TerminalEvent::Working {
                session: session.clone(),
            };
            self.terminal_event(terminal, working).await;
        }
        if status && [PROGRAM_DONE, PROGRAM_IDLE].contains(&&*observation.claim) {
            pausepoint::at(pausepoints::PROGRAM_SETTLED_RECORDED).await;
        }
        let claim = &observation.claim;
        let origin = Origin {
            source: observation.source.clone(),
            detail: observation.detail.clone(),
            observed_at: Some(observation.at),
        };
        if !claims_protocol_state(&observation.source) {
            if changed {
                self.trace_state_evidence(&session, origin, claim);
            }
            return;
        }
        if let Some(reason) = self.pty_claim_refused(&session).await {
            return self.trace_state_veto(&session, origin, claim, reason);
        }
        self.logf(&format!(
            "pty state update: session={session} state={claim} source={} detail={} observed_at={}",
            origin.source,
            golang::quote(&origin.detail),
            golang::rfc3339_nano(observation.at),
        ));
        let change = Change {
            origin,
            ..Change::new(claim, Cause::LiveSignal)
        };
        self.apply_state(&session, change).await;
    }

    async fn pty_claim_refused(&self, id: &str) -> Option<&'static str> {
        let Some(session) = self.store.session(id).await else {
            return Some("session_not_found");
        };
        if self.harness_owns_state(id).await {
            return Some("link_owns_state");
        }
        if session.state != STATE_LAUNCHING {
            let run = self.store.agent_driver_run(id).await.run_id;
            return Some(match run.is_empty() {
                true => "resolver_owned",
                false => "plugin_driver_not_registered",
            });
        }
        let kind = Kind::read(&session.kind).unwrap_or(Kind::Terminal);
        let signals = self.signals_of(&session.agent, kind);
        (signals.turn_starts == TurnStarts::Reported).then_some("harness_reports_its_own_start")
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
            return self.remove_exited_pty_session(&info).await;
        };
        let session_id = owner.session;
        if !owner.bound {
            self.terminals.take_stop(&info.id);
            self.terminals.forget_title(&info.id);
            self.remove_exited_pty_session(&info).await;
            if self.store.session(&session_id).await.is_some() {
                return;
            }
            let exit = self.exit_of(&session_id, info).await;
            self.announce_run_exit(&session_id, &exit).await;
            return;
        }
        let ends = self.lock_terminal_ends(&session_id).await;
        if self.exit_of_superseded_runtime(info) {
            return self.logf(&format!(
                "ignoring exit of a replaced runtime in terminal {}",
                info.id
            ));
        }
        let stopped = self.terminals.take_stop(&info.id);
        if !ends.end_terminal(&info.id).await {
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
        let monitor = self.session_monitor(&session_id);
        let held = monitor
            .as_ref()
            .and_then(|monitor| monitor.held_exit(&info.lifecycle_id));
        let mut exit = match held {
            Some(exit) => exit,
            None => self.hold_exit(&session_id, info).await,
        };
        if let Some(monitor) = &monitor {
            monitor.fence_input().await;
            monitor.stop_transcript_watchers();
        }
        self.remove_exited_pty_session(&info).await;
        drop(ends);
        pausepoint::at(pausepoints::PTY_EXIT_RUNTIME_REMOVED).await;
        (exit.held, exit.stopped) = (false, stopped);
        if monitor.is_none() || self.store.session(&session_id).await.is_none() {
            return self.react_session_exit(&session_id, exit).await;
        }
        self.report_exit(&session_id, exit).await;
    }

    pub async fn clear_exit_screen_before(&self, session_id: &str, before: SystemTime) {
        if let Some(monitor) = self.session_monitor(session_id)
            && monitor.clear_exit_before(before).await != (true, true)
        {
            return;
        }
        let deleted = self
            .store
            .delete_session_exit_screen_before(session_id, before)
            .await;
        if let Err(err) = deleted {
            self.logf(&format!(
                "exit screen of the previous process not cleared: session={session_id} err={err}"
            ));
        }
    }

    async fn hold_exit(self: &Arc<Self>, session_id: &str, info: &ExitInfo) -> Exit {
        let exit = Exit {
            held: true,
            ..self.exit_of(session_id, info).await
        };
        if self.session_monitor(session_id).is_some()
            && self.store.session(session_id).await.is_some()
        {
            self.report_exit(session_id, exit.clone()).await;
        }
        exit
    }

    async fn report_exit(&self, session_id: &str, exit: Exit) {
        let terminal = exit.terminal.clone();
        let applied = match self.session_monitor(session_id) {
            Some(monitor) => monitor.report_exit(exit).await,
            None => false,
        };
        if !applied {
            self.logf(&format!(
                "exit view not applied: session={session_id} terminal={terminal}"
            ));
        }
    }

    async fn bring_back_lost_runtime(self: &Arc<Self>, session_id: &str, info: &ExitInfo) {
        let monitor = self.session_monitor(session_id);
        if let Some(monitor) = &monitor {
            monitor.reset_input().await;
            monitor.stop_transcript_watchers();
        }
        self.remove_exited_pty_session(info).await;
        let lost = Change::new(STATE_RECOVERABLE, Cause::RuntimeLost);
        self.apply_state(session_id, lost).await;
        self.logf(&format!(
            "terminal {} lost its runtime; bringing session {session_id} back",
            info.id
        ));
        let size = self.terminals.owned_size(&info.id);
        let (cols, rows) = size.map_or((80, 24), |size| (size.cols, size.rows));
        if let Err(err) = self.revive(&info.id, cols, rows).await {
            self.logf(&format!(
                "session {session_id} lost its runtime and could not come back: {err}"
            ));
            if let Some(monitor) = &monitor {
                monitor.fence_input().await;
            }
            let exit = self.exit_of(session_id, info).await;
            self.report_exit(session_id, exit).await;
        }
    }

    async fn exit_of(&self, session_id: &str, info: &ExitInfo) -> Exit {
        let (ctx, _done) = CancelCtx::background().with_timeout(EXIT_SCREEN_SNAPSHOT_TIMEOUT);
        let mut exit = Exit {
            lifecycle_id: info.lifecycle_id.clone(),
            terminal: info.id.clone(),
            code: i64::from(info.exit_code),
            signal: info.signal.clone(),
            ..Exit::default()
        };
        match self.backend.screen_snapshot(&ctx, &info.id).await {
            Ok(snapshot) => {
                if let Some(shown) = snapshot.screen
                    && let Some(text) = shown.text.filter(|text| !text.is_empty())
                {
                    exit.text = clamp_exit_screen_text(text);
                    (exit.cols, exit.rows) = (i64::from(shown.cols), i64::from(shown.rows));
                }
            }
            Err(err) => self.logf(&format!(
                "exit screen unavailable: session={session_id} err={err}"
            )),
        }
        exit.at = Some(self.clock.wall());
        exit
    }
}
