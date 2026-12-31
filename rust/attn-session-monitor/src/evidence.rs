use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::Named;
use attn_harness::harness::{StateAuthority, TurnStarts};
use attn_harness::runtime::{Exit, StandingVerdict, VerdictClaim};
use attn_harness::sessionstate::{
    self, Claim, ConversationEvidence, Observation, Reason, Resolution, Source,
};
use attn_machine::statetrace;
use attn_protocol::go_values::{
    STATE_IDLE, STATE_LAUNCHING, STATE_PENDING_APPROVAL, STATE_SCHEDULED, STATE_UNKNOWN,
    STATE_WAITING_INPUT, STATE_WORKING,
};
use attn_rt::clock::FuncTimer;
use attn_rt::pausepoint;
use attn_terminals::pty;
use attn_transcript::classifier::VERDICT_PARKED;

use crate::home::Launch;
use crate::pausepoints;
use crate::registry::{Evidence, Locked, Monitor};
use crate::state::{Cause, Change, Ended, Origin};
use crate::trace::STATE_SOURCE_RESOLVER;
use crate::view::{StateView, View};

const COMPACTION_TRIGGER_AUTO: &str = "auto";

pub const RESOLVER_TIMER: &str = "session-resolver";
pub const REVIEWER_DWELL_TIMER: &str = "reviewer-dwell";

pub(crate) struct DeadlineTimer {
    id: u64,
    at: SystemTime,
    name: &'static str,
    _timer: FuncTimer,
}

#[derive(Default)]
pub(crate) struct Recomputed {
    pub view: Option<View>,
    pub defer_working: bool,
    pub force_view: bool,
    pub passed_through: Vec<statetrace::Observation>,
    pub skipped: Option<(Resolution, &'static str)>,
    pub ended: Ended,
}

impl Recomputed {
    pub(crate) fn view(view: View) -> Recomputed {
        Recomputed {
            view: Some(view),
            ..Recomputed::default()
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StopBackground {
    pub running: bool,
    pub pending_cron: bool,
}

pub const RESOLVER_OWNED_STATES: [&str; 7] = [
    STATE_LAUNCHING,
    STATE_WORKING,
    STATE_PENDING_APPROVAL,
    STATE_WAITING_INPUT,
    STATE_IDLE,
    STATE_SCHEDULED,
    STATE_UNKNOWN,
];

fn harness_event(claim: Claim, detail: &str, at: SystemTime) -> Option<Observation> {
    observed(Source::HarnessEvent, claim, detail, at)
}

fn observed(source: Source, claim: Claim, detail: &str, at: SystemTime) -> Option<Observation> {
    Some(Observation {
        source,
        claim,
        detail: detail.into(),
        observed_at: at,
    })
}

impl Monitor {
    pub fn evidence(self: &Arc<Self>) -> Evidence {
        let locked = self.lock();
        let terminal = locked.watch.terminal.lock().clone();
        Evidence {
            terminal,
            conversation: locked.evidence.clone(),
        }
    }

    pub async fn record_evidence(
        self: &Arc<Self>,
        at: SystemTime,
        mutate: impl FnOnce(&mut Evidence),
    ) -> bool {
        self.move_evidence(at, |e, _| mutate(e)).await
    }

    async fn move_evidence(
        self: &Arc<Self>,
        at: SystemTime,
        mutate: impl FnOnce(&mut Evidence, &mut Locked<'_>),
    ) -> bool {
        self.change_evidence(
            |_, _| false,
            |e, locked| {
                mutate(e, locked);
                e.terminal.last_movement = e.terminal.last_movement.max(Some(at));
            },
        )
        .await
    }

    pub async fn update_evidence(
        self: &Arc<Self>,
        unchanged: impl FnOnce(&Evidence) -> bool,
        mutate: impl FnOnce(&mut Evidence),
    ) -> bool {
        self.change_evidence(|e, _| unchanged(e), |e, _| mutate(e))
            .await
    }

    pub async fn recompute(self: &Arc<Self>) {
        let recomputed = {
            let mut locked = self.lock();
            if locked.stopped {
                return;
            }
            let now = locked.wall();
            locked.recompute(now, false)
        };
        self.finish_recompute(recomputed).await;
    }

    /// Both run under the monitor's lock and the terminal's, so they take neither.
    pub(crate) async fn change_evidence(
        self: &Arc<Self>,
        unchanged: impl FnOnce(&Evidence, &mut Locked<'_>) -> bool,
        mutate: impl FnOnce(&mut Evidence, &mut Locked<'_>),
    ) -> bool {
        let recomputed = {
            let mut locked = self.lock();
            let watch = locked.watch.clone();
            let mut terminal = watch.terminal.lock();
            let mut evidence = Evidence {
                terminal: terminal.clone(),
                conversation: locked.evidence.clone(),
            };
            if unchanged(&evidence, &mut locked) {
                return false;
            }
            let owed = evidence.conversation.initial_prompt_owed;
            let awaiting = locked.awaiting_harness;
            let bg_reported = locked.background_reported;
            mutate(&mut evidence, &mut locked);
            terminal.clone_from(&evidence.terminal);
            drop(terminal);
            locked.evidence = evidence.conversation;
            let force = (owed && !locked.evidence.initial_prompt_owed)
                || (awaiting && !locked.awaiting_harness)
                || (!bg_reported && locked.background_reported);
            let now = locked.wall();
            locked.recompute(now, force)
        };
        self.finish_recompute(recomputed).await;
        true
    }

    pub async fn record_pty(self: &Arc<Self>, obs: &pty::Observation) -> bool {
        let Some(mutate) = pty_evidence(obs) else {
            return false;
        };
        let started = shows_harness_started(obs);
        let at = obs.at;
        self.change_evidence(
            |e, locked| !(started && locked.awaiting_harness) && holds_pty_evidence(e, obs),
            |e, locked| {
                if started && locked.awaiting_harness {
                    locked.awaiting_harness = false;
                    locked.folder_trust_read = None;
                    e.conversation
                        .last_harness_event
                        .take_if(|event| event.claim == Claim::FolderTrust);
                }
                mutate(e);
                let settled = |status: &Observation| status.claim == Claim::Settled;
                if e.conversation.compacting
                    && e.terminal.program_status.as_ref().is_some_and(settled)
                {
                    locked.end_compaction(e, at);
                }
                e.terminal.last_movement = Some(at);
            },
        )
        .await
    }

    pub async fn record_server_status(
        self: &Arc<Self>,
        status: &str,
        at: SystemTime,
        classifies: bool,
    ) -> bool {
        let obs = pty::Observation {
            source: pty::SOURCE_PROGRAM_STATUS.into(),
            claim: status.into(),
            detail: String::new(),
            at,
        };
        self.update_evidence(
            |e| !classifies && holds_program_status(e, &obs, Source::AppServer),
            |e| {
                record_program_status(e, &obs, Source::AppServer);
                if classifies {
                    e.conversation.classifying_since =
                        e.conversation.classifying_since.max(Some(at));
                }
                e.terminal.last_movement = Some(at);
            },
        )
        .await
    }

    pub async fn restart(self: &Arc<Self>, launch: Launch, mut fresh: Evidence) {
        self.begin_with(launch, |e, _| {
            if fresh.conversation.standing_verdict.is_none() {
                fresh.conversation.standing_verdict = e.conversation.standing_verdict.take();
            }
            *e = fresh;
        })
        .await;
    }

    pub async fn begin_with_reviewer(self: &Arc<Self>, launch: Launch, in_loop: bool) {
        self.begin_with(launch, |e, now| {
            e.terminal.reviewer_in_loop = in_loop;
            e.terminal.last_movement = e.terminal.last_movement.max(Some(now));
        })
        .await;
    }

    async fn begin_with(
        self: &Arc<Self>,
        launch: Launch,
        mutate: impl FnOnce(&mut Evidence, SystemTime),
    ) {
        let recomputed = {
            let mut locked = self.lock();
            locked.apply_launch(launch);
            let now = locked.wall();
            locked.edit_evidence(|e| mutate(e, now));
            locked.recompute(now, true)
        };
        self.finish_recompute(recomputed).await;
    }

    pub async fn recover_live(
        self: &Arc<Self>,
        next: Option<&str>,
        at: Option<SystemTime>,
        mutate: impl FnOnce(&mut Evidence),
    ) {
        let recomputed = {
            let mut locked = self.lock();
            let mut ended = Ended::default();
            let passed = next
                .filter(|next| {
                    locked.apply_state(&Change::new(*next, Cause::StartupRecovery), &mut ended)
                })
                .map(|_| locked.state.clone());
            locked.edit_evidence(|e| {
                mutate(e);
                if let Some(at) = at {
                    e.terminal.last_movement = e.terminal.last_movement.max(Some(at));
                }
            });
            let force = passed.is_some();
            locked.recompute_after_apply(passed, ended, force)
        };
        self.finish_recompute(recomputed).await;
    }

    pub async fn harness_starting(self: &Arc<Self>, agent: &str) {
        let view = {
            let mut locked = self.lock();
            locked.background_tasks = Arc::default();
            locked.launches.clear();
            locked.background_reported = false;
            if locked.policy.signals.turn_starts == TurnStarts::Reported {
                locked.awaiting_harness = true;
                locked.watch_folder_trust_question(agent);
            }
            locked.view()
        };
        self.publish(view).await;
    }

    pub async fn record_bracket(self: &Arc<Self>, state: &str) {
        let at = self.registry.host.clock().wall();
        self.move_evidence(at, |e, locked| match state {
            STATE_WORKING => locked.open_bracket(&mut e.conversation, at),
            STATE_IDLE => record_agent_stopped(e),
            STATE_WAITING_INPUT => {
                record_agent_stopped(e);
                e.conversation.last_harness_event = harness_event(Claim::NeedsInput, "", at);
            }
            STATE_PENDING_APPROVAL => {
                e.conversation.last_harness_event = harness_event(Claim::ApprovalPending, "", at);
            }
            _ => {}
        })
        .await;
    }

    pub async fn record_turn_aborted(
        self: &Arc<Self>,
        detail: &str,
        aborted_at: Option<SystemTime>,
        observed_at: Option<SystemTime>,
    ) {
        let observed_at = observed_at.unwrap_or_else(|| self.registry.host.clock().wall());
        let at = aborted_at.unwrap_or(observed_at);
        self.change_evidence(
            |e, _| Some(at) < e.conversation.turn_since,
            |e, locked| {
                locked.input.user_submit = false;
                locked.judged_through = locked.judged_through.max(Some(at));
                record_agent_stopped(e);
                e.conversation.last_harness_event = harness_event(Claim::TurnAborted, detail, at);
                e.terminal.last_movement = Some(observed_at);
            },
        )
        .await;
    }

    pub async fn record_stop(
        self: &Arc<Self>,
        background: Option<StopBackground>,
        ended: bool,
        classifies: bool,
    ) {
        let at = self.registry.host.clock().wall();
        self.move_evidence(at, |e, locked| {
            if let Some(background) = background {
                locked.background_reported = true;
                record_stop(e);
                e.conversation.background_work = background.running;
                e.conversation.pending_cron = background.pending_cron;
            }
            if ended {
                locked.input.user_submit = false;
                record_agent_stopped(e);
                match classifies {
                    true => e.conversation.classifying_since = Some(at),
                    false => locked.judged_through = locked.judged_through.max(Some(at)),
                }
            }
        })
        .await;
    }

    pub async fn record_reviewer(self: &Arc<Self>, in_loop: bool) {
        let at = self.registry.host.clock().wall();
        self.record_evidence(at, |e| e.terminal.reviewer_in_loop = in_loop)
            .await;
    }

    pub async fn record_approval(self: &Arc<Self>, detail: &str) {
        let at = self.registry.host.clock().wall();
        self.record_evidence(at, |e| {
            e.conversation.last_harness_event = harness_event(Claim::ApprovalPending, detail, at);
        })
        .await;
    }

    pub async fn record_prompt_idle(self: &Arc<Self>) {
        let at = self.registry.host.clock().wall();
        self.record_evidence(at, |e| e.conversation.prompt_idle_at = Some(at))
            .await;
    }

    pub async fn record_stop_failure(self: &Arc<Self>, error_type: &str, message: &str) {
        let at = self.registry.host.clock().wall();
        let (kind, message) = (error_type.trim(), message.trim());
        let detail = match message.is_empty() {
            true => kind.to_string(),
            false => format!("{kind}: {message}"),
        };
        self.move_evidence(at, |e, locked| {
            locked.judged_through = locked.judged_through.max(Some(at));
            e.conversation.last_harness_event = harness_event(Claim::StopFailed, &detail, at);
        })
        .await;
    }

    pub async fn record_compaction(self: &Arc<Self>, active: bool, trigger: &str) {
        if self.lock().harness_reports_state() {
            return self.record_link_compaction(active).await;
        }
        let now = self.registry.host.clock().wall();
        self.move_evidence(now, |e, locked| {
            if !active {
                return locked.end_compaction(e, now);
            }
            e.conversation.compacting = true;
            e.conversation.idle_compaction =
                trigger == COMPACTION_TRIGGER_AUTO && stopped_at_its_prompt(e);
        })
        .await;
    }

    /// Shows a session whose harness owns its state working, for the reason compacting, while it compacts. A compaction
    /// during a run leaves the state to the run. One while no run is open opens no run and no turn, and puts the session
    /// back as it was once it ends, unless a run took the session over meanwhile.
    async fn record_link_compaction(self: &Arc<Self>, active: bool) {
        let compaction = |state: &str| Change::new(state, Cause::LinkCompaction);
        let (change, recomputed) = {
            let mut locked = self.lock();
            let working = locked.state.state == STATE_WORKING;
            locked.link_rests &= locked.evidence.background_work || working;
            let from = match active {
                true => String::new(),
                false => std::mem::take(&mut locked.compacted_from),
            };
            let compacts = locked.state.cause == Cause::LinkCompaction.name();
            if active && !working {
                locked.compacted_from = locked.state.state.clone();
                (Some(compaction(STATE_WORKING)), None)
            } else if !from.is_empty() && working && compacts {
                (Some(compaction(&from)), None)
            } else {
                locked.reason = compaction_reason(active);
                locked.state.reason = locked.reason.clone();
                let recomputed = match !active && locked.link_rests {
                    true => {
                        let now = locked.wall();
                        locked.recompute(now, true)
                    }
                    false => Recomputed::view(locked.view()),
                };
                (None, Some(recomputed))
            }
        };
        if let Some(change) = change {
            self.apply_state(change).await;
        }
        if let Some(recomputed) = recomputed {
            self.finish_recompute(recomputed).await;
        }
    }

    pub async fn record_process_exit(self: &Arc<Self>) {
        let at = self.registry.host.clock().wall();
        self.record_evidence(at, |e| {
            e.terminal.process = observed(Source::Process, Claim::Exited, "", at);
        })
        .await;
    }

    pub async fn record_exit_published(self: &Arc<Self>, exit: &Exit) {
        let at = self.registry.host.clock().wall();
        self.change_evidence(
            |_, locked| locked.exit.as_deref() != Some(exit),
            |e, _| {
                e.terminal.process = observed(Source::Process, Claim::Exited, "", at);
                e.terminal.last_movement = Some(at);
            },
        )
        .await;
    }

    pub(crate) async fn record_classifier_started(self: &Arc<Self>, at: SystemTime) {
        let recorded = self
            .change_evidence(
                |e, _| e.conversation.turn_since.is_some_and(|since| since > at),
                |e, _| {
                    e.conversation.classifying_since =
                        e.conversation.classifying_since.max(Some(at));
                    e.terminal.last_movement = e.terminal.last_movement.max(Some(at));
                },
            )
            .await;
        if recorded && self.current() {
            self.cancel_auto_settle("classification started").await;
        }
    }

    pub(crate) async fn conclude_classification(
        self: &Arc<Self>,
        started: SystemTime,
        verdict: Option<StandingVerdict>,
        judged_through: Option<SystemTime>,
    ) {
        if self.current() {
            self.sync_auto_settle().await;
        }
        let at = self.registry.host.clock().wall();
        self.move_evidence(at, |e, locked| {
            let conversation = &mut e.conversation;
            let later = |at: Option<SystemTime>| at.is_some_and(|at| at > started);
            let standing = conversation.standing_verdict.as_ref();
            if verdict.is_some()
                && !later(standing.map(|standing| standing.observed_at))
                && !later(conversation.turn_since)
            {
                conversation.standing_verdict = verdict;
            }
            locked.judged_through = locked.judged_through.max(judged_through);
            if !later(conversation.classifying_since) {
                conversation.classifying_since = None;
            }
        })
        .await;
    }

    pub(crate) async fn finish_recompute(self: &Arc<Self>, recomputed: Recomputed) -> bool {
        for observed in recomputed.passed_through {
            self.log(observed.log_line(&self.label()));
        }
        if let Some((resolution, reason)) = recomputed.skipped {
            self.trace(statetrace::Observation {
                source: STATE_SOURCE_RESOLVER.into(),
                claim: resolution.state.unwrap_or_default().into(),
                detail: resolution.detail,
                outcome: statetrace::Outcome::Skipped,
                reason: reason.into(),
                ..statetrace::Observation::default()
            });
        }
        self.report_runs(recomputed.ended.runs).await;
        if recomputed.defer_working {
            return self.flush_pending_working(recomputed.force_view).await;
        }
        let Some(view) = recomputed.view else {
            return true;
        };
        self.publish_and_log_snooze(view, recomputed.ended.snooze, None)
            .await
    }

    async fn flush_pending_working(self: &Arc<Self>, force_view: bool) -> bool {
        pausepoint::at(pausepoints::MONITOR_WORKING_PUBLISHING).await;
        let gate = self.commit_gate.lock().await;
        let (view, ended) = {
            let mut locked = self.lock();
            locked.fast_run_flushing = false;
            if locked.stopped {
                (None, Ended::default())
            } else {
                let now = locked.wall();
                let terminal = locked.watch.terminal.lock().clone();
                let policy = sessionstate::policy_for(&locked.policy.signals);
                let resolution = sessionstate::resolve(&terminal, &locked.evidence, &policy, now);
                if resolution.state == Some(STATE_WORKING)
                    && locked.fast_run_pending.take().is_some()
                {
                    let mut ended = Ended::default();
                    let applied = locked.apply_state(&resolver_change(&resolution), &mut ended);
                    let next = sessionstate::next_change(&terminal, &locked.evidence, &policy, now);
                    locked.arm_deadline(now, next.map(|at| (at, RESOLVER_TIMER)));
                    (applied.then(|| locked.view()), ended)
                } else {
                    (force_view.then(|| locked.view()), Ended::default())
                }
            }
        };
        let Some(view) = view else {
            drop(gate);
            return true;
        };
        let applied = self
            .publish_and_log_snooze(view, ended.snooze, Some(gate))
            .await;
        self.report_runs(ended.runs).await;
        applied
    }

    async fn publish_and_log_snooze(
        self: &Arc<Self>,
        view: View,
        snooze: Option<SystemTime>,
        gate: Option<tokio::sync::MutexGuard<'_, ()>>,
    ) -> bool {
        let state = view.record.core.state.clone();
        let reason = view.record.core.state_reason.clone();
        let applied = match gate {
            Some(gate) => self.publish_in_gate(gate, view).await.0,
            None => self.publish(view).await,
        };
        if applied
            && let Some(deadline) = snooze
            && self.registry.host.debug()
        {
            let cause = match deadline > self.registry.host.clock().now() {
                true => "broken",
                false => "expired",
            };
            self.log(format!(
                "snooze {cause}: session={} state={state} reason={reason}",
                self.label()
            ));
        }
        applied
    }
}

impl Locked<'_> {
    fn edit_evidence(&mut self, mutate: impl FnOnce(&mut Evidence)) {
        let watch = self.watch.clone();
        let mut terminal = watch.terminal.lock();
        let mut evidence = Evidence {
            terminal: terminal.clone(),
            conversation: self.evidence.clone(),
        };
        mutate(&mut evidence);
        terminal.clone_from(&evidence.terminal);
        self.evidence = evidence.conversation;
    }

    fn apply_launch(&mut self, launch: Launch) {
        let run_record = launch.record.run_record();
        let record = launch.record;
        let core = record.core;
        self.directory = launch.directory;
        self.branch = core.branch;
        self.started_at = launch.started_at;
        self.state = StateView {
            quiet: true,
            sequence: self.state.sequence + 1,
            state: core.state,
            since: core.state_since,
            updated: core.state_updated,
            ..StateView::default()
        };
        self.follow_state_for_overtime();
        self.fast_run_pending = None;
        self.fast_run_flushing = false;
        self.link_rests = false;
        if core.last_model_request_at.is_some() {
            self.last_model_request_at = core.last_model_request_at;
        }
        if !run_record.id.is_empty() {
            self.run_record = run_record;
        }
        if core.last_seen.is_some() {
            self.touched_at = core.last_seen;
        }
        if launch.cost.initialized {
            self.load_cost(launch.cost);
        }
        self.evidence.standing_verdict = record.standing_verdict;
        self.evidence.link_parked_at = None;
        self.first_report_at = None;
        self.reason.clear();
        self.dwell = None;
    }

    pub(crate) fn recompute_after_apply(
        &mut self,
        passed: Option<StateView>,
        mut prior: Ended,
        force: bool,
    ) -> Recomputed {
        let now = self.wall();
        let mut recomputed = self.recompute(now, force);
        if let Some(passed) = passed
            && self.state.sequence != passed.sequence
            && let Some(obs) = self.applied_observation(
                passed.sequence,
                passed.quiet,
                &passed.state,
                &passed.origin,
                passed.cause,
            )
        {
            recomputed.passed_through.insert(0, obs);
        }
        prior.runs.append(&mut recomputed.ended.runs);
        recomputed.ended.runs = prior.runs;
        recomputed.ended.snooze = recomputed.ended.snooze.or(prior.snooze);
        recomputed
    }

    pub(crate) fn recompute(&mut self, now: SystemTime, force_view: bool) -> Recomputed {
        let mut out = Recomputed {
            force_view,
            ..Recomputed::default()
        };
        if self.stopped {
            self.deadline_timer = None;
            return out;
        }
        if self.monitor.registry.recompute_held() {
            self.recompute_pending = true;
            out.view = force_view.then(|| self.view());
            return out;
        }
        let terminal = self.watch.terminal.lock().clone();
        let policy = sessionstate::policy_for(&self.policy.signals);
        let current = self.state.state.clone();
        let link_owns = self.harness_reports_state() && !self.link_rests;
        let owned = RESOLVER_OWNED_STATES.contains(&current.as_str());
        let resolver_owns = owned && !link_owns;
        let resolution = sessionstate::resolve(&terminal, &self.evidence, &policy, now);
        let next = resolver_owns
            .then(|| sessionstate::next_change(&terminal, &self.evidence, &policy, now))
            .flatten()
            .map(|at| (at, RESOLVER_TIMER));
        let dirty = |locked: &Locked<'_>| {
            force_view
                || locked.saved.view.record.standing_verdict.as_ref()
                    != locked.standing_verdict_at(terminal.last_busy_at)
                || locked.saved.view.record.judged_through != locked.judged_through
        };
        let Some(state) = resolution
            .state
            .filter(|_| !link_owns && resolution.reason != Reason::NoEvidence)
        else {
            self.dwell = None;
            if link_owns {
                self.fast_run_pending = None;
            }
            self.arm_deadline(now, (!link_owns).then_some(next).flatten());
            if link_owns || resolution.state.is_none() {
                let reason = if link_owns {
                    "link_owns_state"
                } else {
                    resolution.reason.as_str()
                };
                out.skipped = Some((resolution, reason));
            }
            let publish = if link_owns { force_view } else { dirty(self) };
            out.view = publish.then(|| self.view());
            return out;
        };
        let replays = resolver_owns
            && self
                .fast_run_pending
                .as_ref()
                .is_some_and(|run| run.state == Some(STATE_WORKING))
            && current != STATE_WORKING
            && state != STATE_WORKING;
        if !replays && (!owned || state == current) {
            self.fast_run_pending = None;
            self.dwell = None;
            let reasoned = self.reason != resolution.reason.as_str() && owned;
            self.reason = resolution.reason.as_str().into();
            let since = self.state.since;
            if owned
                && resolution.reason == Reason::ClassifierVerdict
                && let Some(verdict) = self.evidence.standing_verdict.as_mut()
                && !verdict.turn_applied
            {
                verdict.record_applied(since, false);
            }
            self.arm_deadline(now, next);
            out.view = (reasoned || dirty(self)).then(|| self.view());
            return out;
        }
        let dwell = sessionstate::dwell_for(state, &terminal, &self.evidence, &policy);
        if !dwell.is_zero() {
            let until = match self.dwell {
                Some((pending, until)) if pending == state => until,
                _ => {
                    let until = now + dwell;
                    self.dwell = Some((state, until));
                    until
                }
            };
            if now < until {
                let target = next
                    .filter(|(at, _)| *at < until)
                    .or(Some((until, REVIEWER_DWELL_TIMER)));
                self.arm_deadline(now, target);
                out.skipped = Some((resolution, "dwell"));
                out.view = dirty(self).then(|| self.view());
                return out;
            }
        }
        self.dwell = None;
        if state == STATE_WORKING && resolution.reason != Reason::HeartbeatBusy {
            let flush = !self.fast_run_flushing;
            self.fast_run_flushing = true;
            self.fast_run_pending = Some(resolution);
            self.arm_deadline(now, next);
            out.defer_working = flush;
            return out;
        }
        let mut accepted = false;
        if let Some(run) = self.fast_run_pending.take().filter(|_| replays)
            && self.apply_state(&resolver_change(&run), &mut out.ended)
        {
            accepted = true;
            let st = self.state.clone();
            out.passed_through.extend(self.applied_observation(
                st.sequence,
                st.quiet,
                &st.state,
                &st.origin,
                st.cause,
            ));
        }
        accepted |= self.apply_state(&resolver_change(&resolution), &mut out.ended);
        self.arm_deadline(now, next);
        out.view = (accepted || force_view).then(|| self.view());
        out
    }

    fn arm_deadline(&mut self, now: SystemTime, target: Option<(SystemTime, &'static str)>) {
        let Some((at, name)) = target.filter(|_| !self.stopped && !self.host().life().ended())
        else {
            self.deadline_timer = None;
            return;
        };
        if self
            .deadline_timer
            .as_ref()
            .is_some_and(|t| t.at == at && t.name == name)
        {
            return;
        }
        self.timers += 1;
        let (monitor, id, host) = (self.monitor.clone(), self.timers, self.host());
        let after = at.duration_since(now).unwrap_or_default();
        let _timer = host.life().after_func(host.clock(), name, after, move || {
            Box::pin(async move {
                if monitor
                    .lock()
                    .deadline_timer
                    .take_if(|t| t.id == id)
                    .is_some()
                {
                    monitor.recompute().await;
                }
            })
        });
        self.deadline_timer = Some(DeadlineTimer {
            id,
            at,
            name,
            _timer,
        });
    }

    fn open_bracket(&mut self, e: &mut ConversationEvidence, at: SystemTime) {
        if !e.turn_open {
            e.turn_since = Some(at);
        }
        e.turn_open = true;
        e.turn_ever_opened = true;
        let owed = std::mem::take(&mut e.initial_prompt_owed);
        self.initial_prompt_taken(owed);
        e.standing_verdict = None;
        e.link_parked_at = None;
        e.last_harness_event.take_if(|event| {
            let ended = [
                Claim::ApprovalPending,
                Claim::NeedsInput,
                Claim::FolderTrust,
                Claim::StopFailed,
                Claim::TurnAborted,
            ];
            ended.contains(&event.claim)
        });
        e.compacting = false;
        e.idle_compaction = false;
        e.background_work = false;
        e.pending_cron = false;
    }

    /// Puts back the stop that left work running in the background, with the verdict that the session's state shows for it.
    /// A request made after the judged reply means that another turn has begun.
    pub(crate) fn restore_background_stop(&mut self) {
        let judged = self.judged_through;
        let runs = judged <= self.last_model_request_at;
        if runs || self.background_tasks.is_empty() || self.policy.chief_of_staff {
            return;
        }
        if self.evidence.standing_verdict.is_some() {
            self.evidence.background_work = true;
            return;
        }
        let verdict = match self.state.state.as_str() {
            STATE_WORKING => VERDICT_PARKED,
            settled => settled,
        };
        self.evidence.standing_verdict = judged.and_then(|at| {
            standing_verdict(verdict, at, Some(at)).map(|mut v| {
                v.turn_applied = true;
                v.applied_at = self.state.since;
                v
            })
        });
        self.evidence.background_work = self.evidence.standing_verdict.is_some();
    }

    /// The harness has read the prompt that the session was launched with, if it was owed one.
    pub(crate) fn initial_prompt_taken(&mut self, owed: bool) {
        if owed {
            self.launch_prompt_taken();
        }
        self.owed_initial_prompt.clear();
    }

    pub(crate) fn compaction_state(&mut self, change: &Change) -> bool {
        self.reason = compaction_reason(change.state == STATE_WORKING);
        let now = self.wall();
        if !self.change_state(&change.state, &change.cause, change.request_started_at, now) {
            return false;
        }
        self.state.origin = change.origin.clone();
        self.state.cause = change.cause.name();
        true
    }

    fn end_compaction(&self, e: &mut Evidence, now: SystemTime) {
        e.conversation.compacting = false;
        if e.conversation.idle_compaction {
            e.terminal.last_busy_at = e.conversation.busy_at_stop;
            let policy = sessionstate::policy_for(&self.policy.signals);
            let parked = sessionstate::parked(&e.terminal, &e.conversation, &policy, now);
            e.conversation.idle_compaction = !parked;
        }
    }

    fn harness_reports_state(&self) -> bool {
        !self.run_record.id.is_empty()
            && self.policy.signals.state_authority == StateAuthority::ByHarness
    }
}

fn compaction_reason(active: bool) -> String {
    match active {
        true => Reason::Compacting.as_str().into(),
        false => String::new(),
    }
}

/// What the terminal's observation changes, or nothing for one that says nothing of the session.
pub fn pty_evidence(obs: &pty::Observation) -> Option<impl FnOnce(&mut Evidence) + use<>> {
    let sources = [pty::SOURCE_HEARTBEAT, pty::SOURCE_PROGRAM_STATUS];
    let obs = sources
        .contains(&obs.source.as_str())
        .then(|| obs.clone())?;
    Some(move |e: &mut Evidence| {
        if holds_pty_evidence(e, &obs) {
            return;
        }
        if reported_by_server(e) {
            e.clear_program_status();
        }
        match obs.source == pty::SOURCE_PROGRAM_STATUS {
            true => record_program_status(e, &obs, Source::ProgramStatus),
            false => record_heartbeat(e, &obs),
        }
    })
}

/// Whether a newer report than this one is recorded. A host reads a state and then sends it, so an older one can arrive
/// last. It sends a heartbeat after a program status that it read later, so the two have no common order.
fn overtaken(e: &Evidence, obs: &pty::Observation) -> bool {
    let newest = match obs.source == pty::SOURCE_PROGRAM_STATUS || reported_by_server(e) {
        true => e.terminal.last_program_status_at,
        false => e.terminal.heartbeat.as_ref().map(|last| last.observed_at),
    };
    Some(obs.at) < newest
}

fn holds_pty_evidence(e: &Evidence, obs: &pty::Observation) -> bool {
    if overtaken(e, obs) {
        return true;
    }
    if reported_by_server(e) {
        return false;
    }
    if obs.source == pty::SOURCE_PROGRAM_STATUS {
        return holds_program_status(e, obs, Source::ProgramStatus);
    }
    e.terminal.program_status.is_some() || holds_settled_heartbeat(e, obs)
}

fn read_before_verdict(e: &Evidence, at: SystemTime) -> bool {
    let verdict = e.conversation.standing_verdict.as_ref();
    verdict.is_some_and(|verdict| at <= verdict.observed_at)
}

fn reported_by_server(e: &Evidence) -> bool {
    let status = e.terminal.program_status.as_ref();
    status.is_some_and(|status| status.source == Source::AppServer)
}

/// None for a status that clears what the program last said.
pub fn program_status_claim(claim: &str) -> Option<Claim> {
    Some(match claim {
        pty::PROGRAM_WORKING => Claim::Busy,
        pty::PROGRAM_BLOCKED_PERMISSION => Claim::ApprovalPending,
        pty::PROGRAM_BLOCKED | pty::PROGRAM_BLOCKED_QUESTION | pty::PROGRAM_BLOCKED_AUTH => {
            Claim::NeedsInput
        }
        pty::PROGRAM_ERROR => Claim::StopFailed,
        pty::PROGRAM_DONE | pty::PROGRAM_IDLE => Claim::Settled,
        _ => return None,
    })
}

fn holds_program_status(e: &Evidence, obs: &pty::Observation, source: Source) -> bool {
    let (Some(claim), Some(status)) =
        (program_status_claim(&obs.claim), &e.terminal.program_status)
    else {
        let reported = program_status_claim(&obs.claim).is_some();
        return !reported && e.terminal.program_status.is_none();
    };
    let same = status.source == source && status.claim == claim && status.detail == obs.detail;
    let event = e.conversation.last_harness_event.as_ref();
    same && event.is_none_or(|event| event.observed_at <= status.observed_at)
}

fn record_program_status(e: &mut Evidence, obs: &pty::Observation, source: Source) {
    e.terminal.last_program_status_at = Some(obs.at);
    let claim = program_status_claim(&obs.claim);
    let status = claim.and_then(|claim| observed(source, claim, &obs.detail, obs.at));
    let of_a_turn = |status: &Observation| {
        status.claim == Claim::Busy
            && !sessionstate::tells_of_background_work(status, &e.conversation)
    };
    if status.as_ref().is_some_and(of_a_turn) {
        e.terminal.last_busy_at = Some(obs.at);
        if read_before_verdict(e, obs.at) {
            return;
        }
    }
    e.terminal.heartbeat = None;
    match status {
        Some(status) => e.terminal.program_status = Some(status),
        None => e.clear_program_status(),
    }
}

fn holds_settled_heartbeat(e: &Evidence, obs: &pty::Observation) -> bool {
    let heartbeat = e.terminal.heartbeat.as_ref();
    !["approval", "unclassified", "busy"].contains(&obs.claim.as_str())
        && heartbeat.is_some_and(|last| last.claim == Claim::Settled && last.detail == obs.detail)
}

fn record_heartbeat(e: &mut Evidence, obs: &pty::Observation) {
    let (at, detail) = (obs.at, &obs.detail);
    let claim = match obs.claim.as_str() {
        "unclassified" => return,
        "busy" => Claim::Busy,
        _ => Claim::Settled,
    };
    if obs.claim == "approval" {
        e.conversation.last_harness_event = harness_event(Claim::ApprovalPending, detail, at);
    }
    if claim == Claim::Busy {
        e.terminal.last_busy_at = Some(at);
        drop_approval_shown_earlier_in_the_same_read(e, at);
        if read_before_verdict(e, at) {
            return;
        }
    }
    e.terminal.heartbeat = observed(Source::Heartbeat, claim, detail, at);
}

fn drop_approval_shown_earlier_in_the_same_read(e: &mut Evidence, read: SystemTime) {
    e.conversation
        .last_harness_event
        .take_if(|event| event.claim == Claim::ApprovalPending && event.observed_at == read);
}

fn shows_harness_started(obs: &pty::Observation) -> bool {
    match obs.source.as_str() {
        pty::SOURCE_HEARTBEAT => obs.claim != "unclassified",
        pty::SOURCE_PROGRAM_STATUS => program_status_claim(&obs.claim).is_some(),
        _ => false,
    }
}

pub(crate) fn record_agent_stopped(e: &mut Evidence) {
    e.conversation.turn_open = false;
    e.conversation.tool_open = false;
    record_stop(e);
}

fn record_stop(e: &mut Evidence) {
    e.conversation.idle_compaction = false;
    e.conversation.busy_at_stop = e.terminal.last_busy_at;
}

fn stopped_at_its_prompt(e: &Evidence) -> bool {
    let conversation = &e.conversation;
    !conversation.turn_open && !conversation.tool_open
        || conversation.background_work
        || conversation.pending_cron
}

pub(crate) fn standing_verdict(
    state: &str,
    started: SystemTime,
    reply_at: Option<SystemTime>,
) -> Option<StandingVerdict> {
    let claim = VerdictClaim::from_state(state)?;
    Some(StandingVerdict {
        claim,
        observed_at: started,
        reply_at,
        turn_applied: false,
        applied_at: None,
    })
}

fn resolver_change(resolution: &Resolution) -> Change {
    let reason = resolution.reason.as_str();
    let detail = match resolution.detail.is_empty() {
        true => reason.into(),
        false => format!("{reason}: {}", resolution.detail),
    };
    Change {
        state: resolution.state.unwrap_or_default().into(),
        cause: Cause::ResolverObservation(resolution.reason),
        request_started_at: None,
        origin: Origin {
            source: STATE_SOURCE_RESOLVER.into(),
            detail,
            observed_at: None,
        },
    }
}
