use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::statemarker;
use attn_harness::Error;
use attn_harness::moment;
use attn_machine::statetrace::{Observation, Outcome};
use attn_protocol::{SessionState, SupervisorNotice};
use attn_rt::files;
use attn_rt::golang::{duration_string, tolerant_text, zero_time};
use attn_transcript::sessioncost::{Checkpoint, Ledger, SourceTotals};
use attn_transcript::transcript::extract_last_assistant_message_between;
use serde::{Deserialize, Serialize};

use crate::lane::{INBOX_RING, RunState};
use crate::pausepoints;
use crate::registry::{Locked, Monitor};
use crate::state::Cause;

// 11% of 4,234 Claude turns on oma ran past 20 minutes, 2026-11-14 to 2026-12-06 (turn_duration in ~/.claude/projects).
pub const OVERTIME_AFTER: Duration = Duration::from_mins(20);

pub const OVERTIME_TIMER: &str = "run-overtime";

pub const OVERTIME_RAN_LONG: &str = "ran_long";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overtime {
    #[serde(with = "moment", skip_serializing_if = "Option::is_none")]
    pub since: Option<SystemTime>,
}

impl Overtime {
    pub fn began(&self) -> bool {
        self.since.is_some()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunStart {
    User,
    Ring,
    Supervisor,
    Launch,
    #[default]
    Agent,
}

impl RunStart {
    pub fn as_str(self) -> &'static str {
        match self {
            RunStart::User => "user",
            RunStart::Ring => "ring",
            RunStart::Supervisor => "supervisor",
            RunStart::Launch => "launch",
            RunStart::Agent => "agent",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunUsage {
    Known,
    #[default]
    Unavailable,
    Incomplete,
}

impl RunUsage {
    pub fn as_str(self) -> &'static str {
        match self {
            RunUsage::Known => "known",
            RunUsage::Unavailable => "unavailable",
            RunUsage::Incomplete => "incomplete",
        }
    }
}

/// How a run ended when its session closed. Any other run ends in the state that followed it.
pub const RUN_END_CLOSED: &str = "closed";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnAfterStop {
    Owed,
    Snoozed,
    #[default]
    None,
}

impl TurnAfterStop {
    pub fn as_str(self) -> &'static str {
        match self {
            TurnAfterStop::Owed => "owed",
            TurnAfterStop::Snoozed => "snoozed",
            TurnAfterStop::None => "none",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RunMessageUnavailable;

impl fmt::Display for RunMessageUnavailable {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("the harness reported no answer and the session has no transcript")
    }
}

impl std::error::Error for RunMessageUnavailable {}

#[derive(Clone, Debug, Default)]
pub struct Run {
    pub started_by: RunStart,
    pub notice: Option<SupervisorNotice>,
    pub started_at: Option<SystemTime>,
    pub ended_at: Option<SystemTime>,
    pub ended: String,
    pub opened_turn: bool,
    pub quiet_stop: bool,
    pub turn_requested: bool,
    pub turn_after_stop: TurnAfterStop,
    pub answer: Option<String>,
    pub user_input_at: Option<SystemTime>,
    pub approvals: i64,
    pub usage: RunUsage,
    pub tokens: Ledger,
}

type Totals = Arc<BTreeMap<String, SourceTotals>>;

pub(crate) struct TrackedRun {
    run: Run,
    number: u64,
    answers_capture: bool,
    start_known: bool,
    pub credited: bool,
    cost_at_start: Totals,
    awaits_baseline: bool,
}

pub(crate) struct RunStop {
    pub opened_turn: bool,
    pub quiet: bool,
}

#[derive(Default)]
pub(crate) struct RunRecorder {
    pub open: Option<TrackedRun>,
    ended: Vec<TrackedRun>,
    unread_stop: Option<SystemTime>,
    pub started: u64,
    capture_run: u64,
    pub capture_next_prompt: bool,
    pub user_stop: bool,
    pub overtime: Overtime,
    overtime_timer: Option<attn_rt::clock::FuncTimer>,
}

impl RunState {
    fn start(&self) -> RunStart {
        let ring = self.notification.source == INBOX_RING;
        if self.credited {
            RunStart::User
        } else if ring && self.notification.notice.is_some() {
            RunStart::Supervisor
        } else if ring {
            RunStart::Ring
        } else if self.launch {
            RunStart::Launch
        } else {
            RunStart::Agent
        }
    }
}

impl Run {
    fn started_by(&mut self, run: &RunState) {
        self.started_by = run.start();
        self.notice = match self.started_by {
            RunStart::Supervisor => run.notification.notice.clone(),
            _ => None,
        };
    }
}

impl TrackedRun {
    fn measured(self, cost_at_end: &Totals) -> Run {
        let usage =
            |totals: &Totals| Checkpoint::from_source_totals(true, (**totals).clone()).usage();
        let mut run = self.run;
        run.usage = RunUsage::Incomplete;
        if self.awaits_baseline {
            return run;
        }
        let end = usage(cost_at_end);
        if end.usage_unavailable {
            run.usage = RunUsage::Unavailable;
        } else if !end.measurement_incomplete
            && let Some(tokens) = end.ledger.since(&usage(&self.cost_at_start).ledger)
        {
            run.usage = RunUsage::Known;
            run.tokens = tokens;
        }
        run
    }
}

pub fn runs_in(state: &SessionState) -> bool {
    matches!(state, SessionState::Working | SessionState::PendingApproval)
}

impl Locked<'_> {
    /// Follows the runs through a change of state, and answers with the ended runs that no transcript will measure.
    pub(crate) fn observe_run(
        &mut self,
        previous: &SessionState,
        cause: &Cause,
        stop: RunStop,
        now: SystemTime,
    ) -> Vec<Run> {
        let phase = self.state.state.clone();
        if runs_in(previous) && !runs_in(&phase) {
            self.runs.unread_stop = Some(now);
        }
        self.follow_state_for_overtime();
        if phase == SessionState::Working {
            if self.runs.open.is_none() {
                self.open_run(previous, cause, now);
            }
            return Vec::new();
        }
        if phase == SessionState::PendingApproval {
            if let Some(open) = &mut self.runs.open
                && *previous != SessionState::PendingApproval
            {
                open.run.approvals += 1;
            }
            return Vec::new();
        }
        let Some(mut open) = self.runs.open.take() else {
            return Vec::new();
        };
        open.run.ended_at = Some(now);
        open.run.ended = phase.as_str().to_owned();
        open.run.opened_turn = stop.opened_turn;
        open.run.quiet_stop = stop.quiet;
        open.run.turn_after_stop = self.turn_after_stop();
        self.runs.user_stop = open.run.started_by == RunStart::User || open.credited;
        if open.answers_capture {
            self.mark_capture_reply();
        }
        self.runs.ended.push(open);
        let watched = self.transcript_watch.as_ref();
        match watched.is_some_and(|watcher| !watcher.stopped()) {
            true => Vec::new(),
            false => self.take_ended_runs(None, true),
        }
    }

    fn open_run(&mut self, previous: &SessionState, cause: &Cause, now: SystemTime) {
        self.runs.user_stop = false;
        let recovered = *cause == Cause::StartupRecovery;
        let in_flight = self.run_start_in_flight();
        let state = &mut **self;
        let Some(lane_run) = &state.input.run else {
            return;
        };
        if recovered || runs_in(previous) {
            return;
        }
        state.runs.started += 1;
        let mut run = Run {
            started_at: Some(now),
            ..Run::default()
        };
        run.started_by(lane_run);
        state.runs.open = Some(TrackedRun {
            run,
            number: state.runs.started,
            answers_capture: state.runs.started == state.runs.capture_run,
            start_known: lane_run.prompted || !in_flight,
            credited: false,
            cost_at_start: state.cost_totals.clone(),
            awaits_baseline: state.runs.unread_stop.is_some(),
        });
    }

    pub(crate) fn follow_state_for_overtime(&mut self) {
        if !runs_in(&self.state.state) {
            self.end_overtime();
        } else if self.runs.overtime_timer.is_none() && !self.runs.overtime.began() {
            let monitor = self.monitor.clone();
            let host = self.host();
            let timer =
                host.life()
                    .after_func(host.clock(), OVERTIME_TIMER, OVERTIME_AFTER, move || {
                        Box::pin(async move { monitor.enter_overtime().await })
                    });
            self.runs.overtime_timer = Some(timer);
        }
    }

    pub(crate) fn end_overtime(&mut self) {
        self.runs.overtime_timer = None;
        self.runs.overtime = Overtime::default();
    }

    fn run_start_in_flight(&self) -> bool {
        self.input.user_submit || self.input.placing || self.evidence.initial_prompt_owed
    }

    pub(crate) fn held_capture_answered_by_next_prompt(&mut self) {
        if std::mem::take(&mut self.runs.capture_next_prompt) {
            let next = u64::from(self.runs.open.is_none());
            self.capture_answered_by(self.runs.started + next);
        }
    }

    pub(crate) fn capture_answered_by(&mut self, run: u64) {
        let runs = &mut self.runs;
        match &mut runs.open {
            Some(open) if open.number == run => open.answers_capture = true,
            _ if runs.started < run => runs.capture_run = run,
            _ if runs.started == run => self.mark_capture_reply(),
            _ => {}
        }
    }

    pub(crate) fn run_steered(&mut self) {
        if let Some(open) = &mut self.runs.open {
            open.start_known = true;
        }
    }

    pub(crate) fn run_started_during_placement(&mut self) {
        let state = &mut **self;
        if let (Some(open), Some(lane_run)) = (&mut state.runs.open, &state.input.run) {
            open.run.started_by(lane_run);
            open.start_known = true;
        }
    }

    pub(crate) fn run_heard_user(&mut self, now: SystemTime) {
        if let Some(open) = &mut self.runs.open {
            open.run.user_input_at.get_or_insert(now);
        }
    }

    fn turn_after_stop(&self) -> TurnAfterStop {
        if self.turn_owed() {
            TurnAfterStop::Owed
        } else if self.snoozed() {
            TurnAfterStop::Snoozed
        } else {
            TurnAfterStop::None
        }
    }

    pub(crate) fn run_asked_for_turn(&mut self, asked: bool) {
        if let Some(open) = &mut self.runs.open {
            open.run.turn_requested = asked;
        }
    }

    pub(crate) fn run_prompted(&mut self) {
        let state = &mut **self;
        if let (Some(open), Some(lane_run)) = (&mut state.runs.open, &state.input.run)
            && !open.start_known
        {
            open.start_known = true;
            open.run.started_by(lane_run);
        }
    }

    pub(crate) fn take_ended_runs(
        &mut self,
        measured_from: Option<SystemTime>,
        unmeasured: bool,
    ) -> Vec<Run> {
        let cost = self.cost_totals.clone();
        let runs = &mut self.runs;
        let mut taken = Vec::new();
        for run in std::mem::take(&mut runs.ended) {
            if run.run.ended_at < measured_from {
                taken.push(run.measured(&cost));
            } else if unmeasured {
                taken.push(Run {
                    usage: RunUsage::Unavailable,
                    ..run.run
                });
            } else {
                runs.ended.push(run);
            }
        }
        if unmeasured || runs.unread_stop >= measured_from {
            return taken;
        }
        runs.unread_stop = None;
        if let Some(open) = &mut runs.open
            && open.awaits_baseline
        {
            open.cost_at_start = cost;
            open.awaits_baseline = false;
        }
        taken
    }
}

impl Monitor {
    async fn enter_overtime(self: &Arc<Self>) {
        let view = {
            let mut locked = self.lock();
            if locked.stopped || !runs_in(&locked.state.state) || locked.runs.overtime.began() {
                return;
            }
            locked.runs.overtime = Overtime {
                since: Some(locked.now()),
            };
            locked.view()
        };
        self.trace(Observation {
            source: "run".into(),
            claim: "overtime".into(),
            cause: OVERTIME_RAN_LONG.into(),
            detail: format!("the run passed {}", duration_string(OVERTIME_AFTER)),
            outcome: Outcome::Observed,
            ..Observation::default()
        });
        self.publish(view).await;
    }

    pub fn record_run_answer(self: &Arc<Self>, answer: &str) {
        if let Some(open) = &mut self.lock().runs.open {
            open.run.answer = Some(answer.into());
        }
    }

    pub fn agent(self: &Arc<Self>) -> String {
        self.lock().agent.clone()
    }

    pub async fn switched(self: &Arc<Self>, agent: &str) {
        let waits = pausepoints::CHAT_SWITCH_AWAITS_INPUT;
        self.await_placement(waits).await.agent = agent.into();
    }

    pub async fn run_last_message(
        self: &Arc<Self>,
        run: &Run,
        max_chars: usize,
    ) -> Result<String, Error> {
        if let Some(answer) = &run.answer {
            let message = statemarker::strip(answer);
            let cut = message.len().saturating_sub(max_chars);
            return Ok(tolerant_text(&message.as_bytes()[cut..]).into_owned());
        }
        let path = self.transcript_path_for("").await;
        if path.is_empty() {
            return Err(RunMessageUnavailable.into());
        }
        let from = run.started_at.unwrap_or_else(zero_time);
        let to = run.ended_at.unwrap_or_else(zero_time);
        let message = files::outside(move |fs| {
            extract_last_assistant_message_between(fs, &path, max_chars, from, to)
        });
        Ok(statemarker::strip(&message.await?))
    }

    pub async fn end_runs_at_close(self: &Arc<Self>) {
        let run = {
            let mut locked = self.lock();
            let Some(mut open) = locked.runs.open.take() else {
                return;
            };
            open.run.ended_at = Some(locked.wall());
            open.run.ended = RUN_END_CLOSED.into();
            open.run.turn_after_stop = TurnAfterStop::None;
            open.measured(&locked.cost_totals)
        };
        self.report_runs(vec![run]).await;
    }

    pub(crate) async fn hand_over_ended_runs(
        self: &Arc<Self>,
        measured_from: Option<SystemTime>,
        unmeasured: bool,
    ) {
        let runs = self.lock().take_ended_runs(measured_from, unmeasured);
        self.report_runs(runs).await;
    }

    pub(crate) async fn report_runs(self: &Arc<Self>, runs: Vec<Run>) {
        for run in runs {
            self.registry.host.run_ended(self, run).await;
        }
    }
}
