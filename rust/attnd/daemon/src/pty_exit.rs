use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use attn_foundation::crashpoint;
use attn_foundation::protocol::AGENT_SHELL;
use attn_harness::harness::{Exited, Kind, RunEnd, RunEndReason, TerminalEvent, TurnStarts};
use attn_protocol::go_values::STATE_LAUNCHING;
use attn_rt::{BoxFuture, CancelCtx, golang, pausepoint};
use attn_session_monitor::{Cause, Change, Exit, Origin};
use attn_terminals::pty::{
    Observation, PROGRAM_DONE, PROGRAM_IDLE, PROGRAM_WORKING, SOURCE_PROGRAM_STATUS,
    claims_protocol_state,
};
use attn_terminals::ptybackend::{ExitInfo, Hooks, SharedArtifactRejection};

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_TERMINAL_BUILD_CHANGED;
use attnd_base::pausepoints;
use attnd_base::terminals::registry::Exiting;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const EXIT_SCREEN_SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(3);

const EXIT_SCREEN_MAX_BYTES: usize = 256 << 10;

const CRASH_EXIT_HELD: &str = "session-exit-held";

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
    pub fn with(&self, work: impl FnOnce(Arc<Daemon>) -> BoxFuture<()>) -> BoxFuture<()> {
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
        self.with(|d| Box::pin(async move { d.handle_pty_title(&id, title).await }))
    }

    fn on_terminal_build(&self, id: String) -> BoxFuture<()> {
        self.with(|d| {
            Box::pin(async move {
                if let Some(session) = d.terminals.showing(&id)
                    && d.terminals_ready()
                {
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "it tells of a terminal host, not of a store write"
                    )]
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

#[methods]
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
        let agent = match self.agent_that_pty_moves(&session).await {
            Ok(agent) => agent,
            Err(reason) => return self.trace_state_veto(&session, origin, claim, reason),
        };
        self.logf(&format!(
            "pty state update: session={session} agent={agent} state={claim} source={} detail={} observed_at={}",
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

    /// The harness of the session whose state its terminal tells, or why the terminal does not.
    async fn agent_that_pty_moves(&self, id: &str) -> Result<String, &'static str> {
        let session = self
            .store
            .across_profiles("pty state observation looks up the session by id")
            .session(id)
            .await
            .ok_or("session_not_found")?;
        if self.harness_owns_state(id).await {
            return Err("link_owns_state");
        }
        if session.state != STATE_LAUNCHING {
            let run = self.store.agent_driver_run(id).await.run_id;
            return Err(match run.is_empty() {
                true => "resolver_owned",
                false => "plugin_driver_not_registered",
            });
        }
        let kind = Kind::read(&session.kind).unwrap_or(Kind::Terminal);
        match self.signals_of(&session.agent, kind).turn_starts {
            TurnStarts::Reported => Err("harness_reports_its_own_start"),
            _ => Ok(session.agent),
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
        let current = self.backend.runtime_lifecycle(&info.id);
        let superseded = self.terminals.is_replaced(&info.id, &info.lifecycle_id)
            || current.is_some_and(|current| current != info.lifecycle_id);
        if superseded {
            self.logf(&format!(
                "ignoring exit of a replaced runtime in terminal {}",
                info.id
            ));
        }
        superseded
    }

    async fn settle_pty_exit(self: &Arc<Self>, info: &ExitInfo) {
        if self.exit_of_superseded_runtime(info) {
            return;
        }
        pausepoint::at(pausepoints::PTY_EXIT_ACCEPTED).await;
        let adapter_owned = self.adapter_terminal(&info.id).await;
        let exited = Exited {
            code: info.exit_code,
            signal: info.signal.clone(),
            lifecycle: info.lifecycle_id.clone(),
        };
        self.terminal_event(&info.id, TerminalEvent::Exited(exited))
            .await;
        if adapter_owned {
            return self.terminals.forget_title(&info.id);
        }
        self.bind_monitor_terminals().await;
        let owner = self.terminals.take_exiting(&info.id);
        pausepoint::at(pausepoints::PTY_EXIT_OWNER_RESOLVED).await;
        if !owner.as_ref().is_some_and(|owner| owner.bound) {
            self.terminals.forget_title(&info.id);
        }
        let Some(owner) = owner else {
            self.terminals.take_stop(&info.id);
            self.logf(&format!(
                "pty exit of terminal {}, which no session shows; removing its runtime",
                info.id
            ));
            return self.remove_exited_pty_session(info).await;
        };
        let session = &*owner.session;
        if self.queue_exit_during_launch(session, info).await
            || self.exit_of_another_run(session, info).await
        {
            return;
        }
        match owner.bound {
            true => self.settle_shown_exit(&owner, info).await,
            false => self.end_run_of_closed_session(&owner, info).await,
        }
    }

    /// Keeps the exit of a run whose launch goes on, for the launch to hand back when it is over.
    async fn queue_exit_during_launch(self: &Arc<Self>, session: &str, info: &ExitInfo) -> bool {
        let Some(monitor) = self.session_monitor(session) else {
            return false;
        };
        let mut watch = None;
        let queued = monitor.queue_exit_during_launch(info.clone(), || {
            self.logf(&format!(
                "deferring plugin PTY exit until launch completes: session={session} run={}",
                info.lifecycle_id
            ));
            watch = self.sessions.launch_watches().claim(session);
        });
        if queued {
            let stopped = self.terminals.stop_asked(&info.id);
            let exit = self.hold_exit(session, info, stopped).await;
            if let Some(watch) = watch {
                watch.settle(self.launch_exit(session, &exit).await);
            }
        }
        queued
    }

    async fn exit_of_another_run(self: &Arc<Self>, session: &str, info: &ExitInfo) -> bool {
        let active = async || self.store.agent_driver_run(session).await.run_id;
        let monitor = self.session_monitor(session);
        if monitor.is_some_and(|monitor| monitor.superseded_exit_during_launch(info)) {
            if active().await == info.lifecycle_id {
                self.end_run(
                    session,
                    RunEndReason::Exited,
                    Some(info.exit_code),
                    &info.signal,
                )
                .await;
            }
            return true;
        }
        if info.lifecycle_id.is_empty() {
            return false;
        }
        let active = active().await;
        let other = !active.is_empty() && active != info.lifecycle_id;
        if other {
            self.logf(&format!(
                "ignoring stale plugin PTY exit: session={session} exited_run={} active_run={active}",
                info.lifecycle_id
            ));
        }
        other
    }

    async fn end_run_of_closed_session(self: &Arc<Self>, owner: &Exiting, info: &ExitInfo) {
        let session = &*owner.session;
        let mut exit = self.exit_of(session, info).await;
        exit.stopped = self.terminals.take_stop(&info.id);
        self.remove_exited_pty_session(info).await;
        let reopened = self
            .store
            .across_profiles("pty exit checks whether the session reopened")
            .session(session)
            .await
            .is_some();
        if !reopened && !owner.copied && !self.copied_session(session).await {
            self.announce_run_exit(session, &exit).await;
        }
    }

    async fn settle_shown_exit(self: &Arc<Self>, owner: &Exiting, info: &ExitInfo) {
        let session = &*owner.session;
        let ends = self.lock_terminal_ends(session).await;
        if self.exit_of_superseded_runtime(info) {
            return;
        }
        let stopped = self.terminals.take_stop(&info.id);
        if !ends.end_terminal(&info.id).await {
            drop(ends);
            return self.logf(&format!(
                "terminal {} exited; session {session} runs on in its other terminals",
                info.id
            ));
        }
        if info.runtime_lost() && !stopped && self.lost_runtime_can_come_back(session).await {
            drop(ends);
            return self.bring_back_lost_runtime(session, info).await;
        }
        let monitor = self.session_monitor(session);
        let held = monitor
            .as_ref()
            .and_then(|monitor| monitor.held_exit(&info.lifecycle_id));
        let mut exit = match held {
            Some(exit) => exit,
            None => self.hold_exit(session, info, stopped).await,
        };
        if let Some(monitor) = &monitor {
            monitor.fence_input().await;
            monitor.stop_transcript_watchers();
        }
        let reason = match stopped {
            true => RunEndReason::Killed,
            false => RunEndReason::Exited,
        };
        self.end_run(session, reason, Some(info.exit_code), &info.signal)
            .await;
        self.note_launch_exited(session, &exit).await;
        self.remove_exited_pty_session(info).await;
        drop(ends);
        pausepoint::at(pausepoints::PTY_EXIT_RUNTIME_REMOVED).await;
        crashpoint::at(CRASH_EXIT_HELD).await;
        (exit.held, exit.stopped) = (false, stopped);
        if monitor.is_some()
            && self
                .store
                .across_profiles("pty exit checks whether the session is still open")
                .session(session)
                .await
                .is_some()
        {
            let terminal = exit.terminal.clone();
            let settled = match self.session_monitor(session) {
                Some(monitor) => monitor.settle_held_exit(exit).await,
                None => false,
            };
            if !settled {
                self.logf(&format!(
                    "exit view not settled: session={session} terminal={terminal}"
                ));
            }
            return;
        }
        if !owner.copied && !self.copied_session(session).await {
            self.react_session_exit(session, exit).await;
        }
    }

    async fn lost_runtime_can_come_back(self: &Arc<Self>, id: &str) -> bool {
        let Some(session) = self
            .store
            .across_profiles("pty recovery checks whether the session can revive")
            .session(id)
            .await
        else {
            return false;
        };
        if self.copied_session(id).await || !self.can_revive_session(&session).await {
            return false;
        }
        if session.agent != AGENT_SHELL && !self.knows_harness(&session.agent) {
            return false;
        }
        let intent = self.store.launch_intent(id).await;
        intent.is_none_or(|intent| intent.command.is_none())
    }

    /// Ends the session's run and tells its harness.
    pub async fn end_run(
        self: &Arc<Self>,
        id: &str,
        reason: RunEndReason,
        exit_code: Option<i32>,
        signal: &str,
    ) {
        let Some(session) = self
            .store
            .across_profiles("ending a session run looks up the session by id")
            .session(id)
            .await
        else {
            return self.logf(&format!(
                "run end skipped: session={id} reason={reason} no longer in store"
            ));
        };
        let run = self.end_agent_driver_run(id).await;
        if run.run_id.is_empty() {
            return self.logf(&format!(
                "run end skipped: session={id} reason={reason} has no active run"
            ));
        }
        if let Some(monitor) = self.session_monitor(id) {
            monitor.resolve_soon();
        }
        let kind = Kind::read(&session.kind).unwrap_or(Kind::Terminal);
        let adapter = self.harnesses().adapter_of(&session.agent, kind);
        let end = RunEnd {
            session: id.into(),
            terminal: self.primary_terminal(id).await,
            owner: run.plugin_name,
            run: run.run_id,
            reason,
            exit_code,
            signal: signal.into(),
        };
        self.run_ended(&*adapter, end).await;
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

    async fn hold_exit(self: &Arc<Self>, session_id: &str, info: &ExitInfo, stopped: bool) -> Exit {
        let exit = Exit {
            held: true,
            stopped,
            ..self.exit_of(session_id, info).await
        };
        if self.session_monitor(session_id).is_some()
            && self
                .store
                .across_profiles("pty exit checks whether the session is still open")
                .session(session_id)
                .await
                .is_some()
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
        self.end_run(
            session_id,
            RunEndReason::Exited,
            Some(info.exit_code),
            &info.signal,
        )
        .await;
        self.remove_exited_pty_session(info).await;
        if !self.server_owns(session_id).await {
            self.lose_runtime(session_id, Cause::RuntimeLost).await;
        }
        self.logf(&format!(
            "terminal {} lost its runtime; bringing session {session_id} back",
            info.id
        ));
        let size = self.terminals.owned_size(&info.id);
        let (cols, rows) = size.map_or((80, 24), |size| (size.cols, size.rows));
        if let Err(err) = self
            .revive_session(session_id, cols.into(), rows.into())
            .await
        {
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
