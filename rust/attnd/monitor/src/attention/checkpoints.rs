//! When the supervisor looks at a session: a while after it stopped, while it waits long, when what it was judged on
//! changes, and at the daemon's start.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_harness::attention::{Checkpoint, Facts, Kind, LogEntry, LogKind, Verdict, age_of};
use attn_harness::harness::Signals;
use attn_harness::{RawJson, attention};
use attn_protocol::{Session, SessionID};
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, CancelCtx, golang};
use attn_session_monitor::{TurnStamps, View};

use crate::attention::ledger::{
    judged_key, rests, silent_since, subjects, turn_owed, view_changed, waits_on_background,
};
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::attention::ledger::{
    Armed, ElapsedCheckpoint, FollowUp, Judged, ReadRest,
};

const STOP_TIMER: &str = "attention_stop";

const READ_REST_TIMER: &str = "attention_read_rest";

const ELAPSED_TIMER: &str = "attention_elapsed";

const FOLLOW_UP_TIMER: &str = "attention_follow_up";

// Rings start 606 of 708 runs after a quiet stop, at a median of 2 to 10 min; a 15 min wait cuts verdicts
// from 146 to 65 a day on ai-sandbox (quiet-stop-report.md on s-95qsxv).
const STOP_WAIT: Duration = Duration::from_mins(15);

// D8 on s-4kr3bn sets the window.
const FOLLOW_UP_WINDOW: Duration = Duration::from_mins(30);

// Of 1,923 background waits, 149 were notified after 20 min or more, 39 after 60 min and 8 after 4 h
// (stuck_working.md on s-45t02j).
pub(super) const ELAPSED_STEPS: [(Duration, Checkpoint); 3] = [
    (Duration::from_mins(20), Checkpoint::Elapsed20m),
    (Duration::from_hours(1), Checkpoint::Elapsed60m),
    (Duration::from_hours(4), Checkpoint::Elapsed4h),
];

pub(super) const TYPED: &str = "typed";

pub(super) const SETTLED: &str = "settled";

pub(super) const CLOSED: &str = "closed";

const NOTHING: &str = "nothing";

pub(super) const UNKNOWN: &str = "unknown";

const WAKE_REGISTERED: &str = "rule:wake_registered";

fn user_settled(before: &TurnStamps, after: &TurnStamps) -> bool {
    before.opened_at > before.settled_at
        && after.opened_at <= after.settled_at
        && after.agent_at != after.settled_at
        && after.snoozed_until.is_none()
}

fn elapsed_applies(view: &View, signals: &Signals) -> bool {
    waits_on_background(view)
        || signals.reports_steps && view.record.core.state == attn_protocol::SessionState::Working
}

fn user_ran(previous: &View, view: &View) -> bool {
    let (prev, now) = (&previous.record.core, &view.record.core);
    now.user_run && !prev.user_run || now.last_user_run_at > prev.last_user_run_at
}

#[methods]
impl Daemon {
    pub(super) async fn attention_watches(self: &Arc<Self>, session: Option<&Session>) -> bool {
        let Some(session) = session.filter(|session| session.agent != "shell") else {
            return false;
        };
        if self.monitors.copied(session.id.as_str()) || !self.role.active() {
            return false;
        }
        let monitor = self.session_monitor(session.id.as_str());
        let policy = monitor.map(|monitor| monitor.policy()).unwrap_or_default();
        !policy.crew_bound && !policy.bot && !policy.routine
    }

    pub(super) fn stopped_with_no_turn(&self, view: &View) -> bool {
        rests(&view.record.core.state)
            && !turn_owed(view)
            && !self.snoozing(view.record.core.turn.snoozed_until)
    }

    /// What it answers runs once the session's view is applied.
    pub(crate) async fn observe_attention(
        self: &Arc<Self>,
        session: &str,
        previous: &View,
        view: &View,
    ) -> Option<BoxFuture<()>> {
        let record = self
            .store
            .across_profiles("attention supervisor observes state changes across all sessions")
            .session(session)
            .await;
        let (core, before) = (&view.record.core, &previous.record.core);
        let moved = core.state_sequence != before.state_sequence;
        if !self.attention_watches(record.as_ref()).await {
            if let Some(record) = record.filter(|_| moved && self.role.active()) {
                self.observe_unwatched(&record, view).await;
            }
            return None;
        }
        let record = record?;
        let user_ran = user_ran(previous, view);
        let started = moved
            && core.state == attn_protocol::SessionState::Working
            && before.state != attn_protocol::SessionState::Working;
        if (started || user_ran) && !view.notification_run {
            self.end_finished(session).await;
        }
        let turn_closed =
            turn_owed(previous) && !turn_owed(view) && !self.snoozing(core.turn.snoozed_until);
        if moved {
            self.clear_deferred_stop(session);
            self.arm_stop(session, view, STOP_WAIT, false);
        } else if turn_closed {
            if self.has_unanswered_asks(session).await {
                self.clear_deferred_stop(session);
                self.arm_stop(session, view, STOP_WAIT, true);
            } else if rests(&core.state) {
                self.recheck_watchers_of_session(session).await;
            }
        }
        if user_ran {
            self.resolve_follow_ups(session, TYPED).await;
        }
        if user_settled(&before.turn, &core.turn) {
            self.resolve_follow_ups(session, SETTLED).await;
        }
        let after_wait = self.observe_wait(session, previous, view).await;
        if core.last_model_request_at != before.last_model_request_at {
            self.unmark_after_model_request(session, view).await;
        }
        self.arm_elapsed(session, &record.agent, view).await;
        after_wait
    }

    fn arm_stop(self: &Arc<Self>, session: &str, view: &View, wait: Duration, needs_ask: bool) {
        let mut kept = self.monitors.attention.kept.lock();
        kept.stops.remove(session);
        if !self.stopped_with_no_turn(view) {
            return;
        }
        let (id, stopped) = (kept.next_id(), view.record.core.state_sequence);
        let (d, stopping) = (self.clone(), session.to_string());
        let timer = self
            .life
            .after_func(&self.clock, STOP_TIMER, wait, move || {
                Box::pin(async move {
                    d.take_stop(&stopping, id);
                    let current = d.runtime_view(&stopping).await;
                    if current.record.core.state_sequence == stopped
                        && d.stopped_with_no_turn(&current)
                        && (!needs_ask || d.has_unanswered_asks(&stopping).await)
                    {
                        d.attention_checkpoint(&stopping, Checkpoint::Stop).await;
                    }
                })
            });
        kept.stops
            .insert(SessionID::new(session), Armed { id, timer });
    }

    /// A newer timer of the session stays, where Go forgets it and lets it run.
    fn take_stop(&self, session: &str, id: u64) {
        let mut kept = self.monitors.attention.kept.lock();
        if kept.stops.get(session).is_some_and(|armed| armed.id == id) {
            kept.stops.remove(session);
        }
    }

    pub(super) async fn arm_elapsed(self: &Arc<Self>, session: &str, agent: &str, view: &View) {
        if !self.role.active() {
            return;
        }
        let kind = self.kind_of(session).await;
        let signals = self.signals_of(agent, kind);
        let silent = silent_since(view);
        let now = self.clock.wall();
        let mut kept = self.monitors.attention.kept.lock();
        let since = kept.waits.get(session).map_or(silent, |wait| wait.since);
        let hold = kept.started_at.map(|at| at + super::NOTICE_HOLD_AT_START);
        let passed = match hold > Some(now) {
            true => kept.started_at,
            false => Some(now),
        };
        let mut steps = ELAPSED_STEPS.into_iter();
        let step = since.and_then(|since| {
            let step = steps.find(|(after, _)| Some(since + *after) > passed)?;
            Some((hold.unwrap_or(since).max(since + step.0), step.1))
        });
        let applies = elapsed_applies(view, &signals);
        if let Some(armed) = kept.elapsed.get(session) {
            let same_due = armed.due <= now || step.is_some_and(|(due, _)| due == armed.due);
            if same_due && armed.silent == silent && applies {
                return;
            }
        }
        kept.elapsed.remove(session);
        let Some((due, checkpoint)) = step.filter(|_| applies) else {
            return;
        };
        let (d, session_id, agent) = (self.clone(), SessionID::new(session), agent.to_string());
        let timer = self
            .life
            .after_func_at(&self.clock, ELAPSED_TIMER, due, move || {
                d.elapsed_due(session_id, agent, signals, due, silent, checkpoint)
            });
        let armed = ElapsedCheckpoint { timer, due, silent };
        kept.elapsed.insert(SessionID::new(session), armed);
    }

    fn elapsed_due(
        self: Arc<Self>,
        session: SessionID,
        agent: String,
        signals: Signals,
        due: SystemTime,
        silent: Option<SystemTime>,
        checkpoint: Checkpoint,
    ) -> BoxFuture<()> {
        Box::pin(async move {
            {
                let mut kept = self.monitors.attention.kept.lock();
                let armed = kept.elapsed.get(&session);
                if armed.is_some_and(|armed| armed.due == due && armed.silent == silent) {
                    kept.elapsed.remove(&session);
                }
            }
            if !self.role.active() {
                return;
            }
            let mut current = self.runtime_view(session.as_str()).await;
            while elapsed_applies(&current, &signals) && silent_since(&current) == silent {
                let overtaken = self
                    .attention_checkpoint(session.as_str(), checkpoint)
                    .await;
                current = self.runtime_view(session.as_str()).await;
                if !overtaken {
                    break;
                }
            }
            self.arm_elapsed(session.as_str(), &agent, &current).await;
        })
    }

    /// Looks again at the sessions that were judged on what the fact changed.
    pub(super) async fn attention_fact_changed(self: &Arc<Self>, event: &Event) {
        if !self.role.active() {
            return;
        }
        if event.name == attnd_base::daemon::facts::SESSION_CLOSED {
            self.forget_attention(&event.subject).await;
        }
        let touched = self
            .monitors
            .attention
            .kept
            .lock()
            .judged_on(&event.subject);
        self.look_again("attentionFactChange", touched);
    }

    fn look_again(self: &Arc<Self>, name: &'static str, sessions: Vec<SessionID>) {
        if sessions.is_empty() {
            return;
        }
        let d = self.clone();
        self.spawn_held(name, move |home: CancelCtx| async move {
            for session in sessions {
                if home.err().is_some() {
                    return;
                }
                let view = d.runtime_view(session.as_str()).await;
                if d.stopped_with_no_turn(&view) {
                    d.attention_checkpoint(session.as_str(), Checkpoint::FactChange)
                        .await;
                }
            }
        });
    }

    async fn forget_attention(self: &Arc<Self>, session: &str) {
        self.resolve_follow_ups(session, CLOSED).await;
        self.forget_finished(session).await;
        self.monitors.attention.kept.lock().forget(session);
    }

    pub(crate) fn pause_attention(&self) {
        self.monitors.attention.kept.lock().pause();
    }

    pub(crate) async fn attention_supervisor_setting_changed(self: &Arc<Self>, enabled: bool) {
        if !self.role.active() {
            return;
        }
        let (marked, skipped) = {
            let kept = self.monitors.attention.kept.lock();
            let finished = kept.finished.iter();
            let marked = finished.filter(|(_, agent)| agent.mark.is_some());
            let marked: Vec<SessionID> = marked.map(|(session, _)| session.clone()).collect();
            let judged = kept.judged.iter();
            let skipped = judged.filter(|(_, judged)| enabled && judged.undecided_while_off());
            let skipped: Vec<SessionID> = skipped.map(|(session, _)| session.clone()).collect();
            (marked, skipped)
        };
        self.announce_sessions(marked).await;
        for session in skipped {
            let record = self
                .store
                .across_profiles("attention supervisor re-evaluates skipped sessions on enable")
                .session(session.as_str())
                .await;
            if !self.attention_watches(record.as_ref()).await {
                continue;
            }
            let view = self.runtime_view(session.as_str()).await;
            if !self.stopped_with_no_turn(&view) {
                continue;
            }
            self.monitors.attention.kept.lock().judged.remove(&session);
            let d = self.clone();
            self.spawn_held("attentionSupervisorEnabled", move |_| async move {
                d.attention_checkpoint(session.as_str(), Checkpoint::Stop)
                    .await;
            });
        }
    }

    pub(super) async fn announce_sessions(&self, sessions: Vec<SessionID>) {
        let mut facts = Vec::with_capacity(sessions.len());
        for session in &sessions {
            facts.push(self.session_state_changed_event(session.as_str()).await);
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the payload is read from each session after the write"
        )]
        self.publish_facts(facts).await;
    }

    pub(super) async fn defer_attention(&self, session: &str, checkpoint: Checkpoint) {
        let open = self
            .store
            .across_profiles("attention supervisor checks whether a deferred session is open")
            .session(session)
            .await
            .is_some();
        let mut kept = self.monitors.attention.kept.lock();
        if kept.loaded && open {
            kept.deferred.insert(SessionID::new(session), checkpoint);
        }
    }

    fn clear_deferred(&self, session: &str, checkpoint: Checkpoint) {
        let mut kept = self.monitors.attention.kept.lock();
        let covered = kept.deferred.get(session).is_some_and(|deferred| {
            *deferred == checkpoint || !checkpoint.elapsed() && !deferred.elapsed()
        });
        if covered {
            kept.deferred.remove(session);
        }
    }

    fn clear_deferred_stop(&self, session: &str) {
        let mut kept = self.monitors.attention.kept.lock();
        if kept
            .deferred
            .get(session)
            .is_some_and(|deferred| !deferred.elapsed())
        {
            kept.deferred.remove(session);
        }
    }

    pub(super) async fn take_deferred(&self, host: &str) -> Vec<(SessionID, Checkpoint)> {
        let deferred: Vec<SessionID> = {
            let kept = self.monitors.attention.kept.lock();
            kept.deferred.keys().cloned().collect()
        };
        let mut due = Vec::new();
        for session in deferred {
            let record = self
                .store
                .across_profiles("attention supervisor resolves host of deferred sessions")
                .session(session.as_str())
                .await;
            let of_host = record
                .as_ref()
                .map(|record| record.host.as_deref().unwrap_or_default());
            if of_host.is_some_and(|of| of != host) {
                continue;
            }
            let taken = self
                .monitors
                .attention
                .kept
                .lock()
                .deferred
                .remove(&session);
            let taken = taken.filter(|_| record.is_some());
            due.extend(taken.map(|checkpoint| (session, checkpoint)));
        }
        due
    }

    /// Takes up what waited when the last daemon or the link to the session's machine ended.
    pub(super) async fn resume_attention(self: &Arc<Self>, session: &Session, now: SystemTime) {
        if !self.attention_watches(Some(session)).await {
            return;
        }
        let id = session.id.as_str();
        let view = self.runtime_view(id).await;
        self.resume_wait(id, &view).await;
        self.resume_dispatcher_notice(id);
        self.resume_finished(id, &view).await;
        self.arm_elapsed(id, &session.agent, &view).await;
        if !self.stopped_with_no_turn(&view) {
            return;
        }
        let (since, settled) = (
            view.record.core.state_since,
            view.record.core.turn.settled_at,
        );
        let reopens = self.has_unanswered_asks(id).await && settled > since;
        let since = if reopens { settled } else { since };
        let waited = since.map_or(Duration::MAX, |since| {
            now.duration_since(since).unwrap_or_default()
        });
        match STOP_WAIT.checked_sub(waited).filter(|left| !left.is_zero()) {
            Some(left) => self.arm_stop(id, &view, left, reopens),
            None => {
                self.attention_checkpoint(id, Checkpoint::DaemonStart).await;
            }
        }
    }

    /// Whether the session moved on while it was judged, so that the verdict was thrown away.
    pub(super) fn attention_checkpoint<'a>(
        self: &'a Arc<Self>,
        session: &'a str,
        checkpoint: Checkpoint,
    ) -> futures_util::future::BoxFuture<'a, bool> {
        Box::pin(async move {
            let Some(home) = self.role.context() else {
                return false;
            };
            let record = self
                .store
                .across_profiles("attention checkpoint checks whether the session is watched")
                .session(session)
                .await;
            if !self.attention_watches(record.as_ref()).await {
                return false;
            }
            let judging = self
                .monitors
                .attention
                .judging
                .lock(SessionID::new(session));
            let Ok(_judging) = home.wait(judging).await else {
                return false;
            };
            self.judge(&home, session, checkpoint).await
        })
    }

    async fn judge(
        self: &Arc<Self>,
        home: &CancelCtx,
        session: &str,
        checkpoint: Checkpoint,
    ) -> bool {
        let Some(record) = self.watched_session(session).await else {
            return false;
        };
        let now = self.clock.wall();
        let known = self.session_runtime_view(session).await;
        let view = known.clone().unwrap_or_default();
        if !checkpoint.elapsed() && !self.stopped_with_no_turn(&view) {
            return false;
        }
        if !self.attention_host_ready(&record).await {
            self.defer_attention(session, checkpoint).await;
            return false;
        }
        let (mut facts, unread) = self
            .attention_facts(home, &record, known.as_ref(), now)
            .await;
        let host = record.host.as_deref().unwrap_or_default();
        if unread.is_some_and(|err| self.host_unavailable(host, &err)) {
            self.defer_attention(session, checkpoint).await;
            return false;
        }
        facts.checkpoint = Some(checkpoint);
        let key = judged_key(&facts, &view);
        let (last_fact_at, started_at, judged) = {
            let kept = self.monitors.attention.kept.lock();
            let judged = kept.judged.get(session).cloned();
            (kept.last_fact_at, kept.started_at, judged)
        };
        if checkpoint == Checkpoint::DaemonStart {
            let down_until = started_at.unwrap_or(now);
            facts.daemon_down_for = last_fact_at.map(|at| age_of(at, down_until));
        }
        if judged.is_some_and(|judged| judged.suppresses(checkpoint, &view, &facts, &key)) {
            self.arm_read_rest(&facts, now);
            self.clear_deferred(session, checkpoint);
            return false;
        }
        let supervisor = self.attention_supervisor(session, &record.agent).await;
        let verdict = supervisor.judge(home, &facts).await;
        if home.err().is_some() {
            return false;
        }
        let Some(record) = self.watched_session(session).await else {
            return false;
        };
        let current = self.runtime_view(session).await;
        if view_changed(&view, &current) {
            return true;
        }
        if !self.attention_host_ready(&record).await {
            self.defer_attention(session, checkpoint).await;
            return false;
        }
        let stop = view
            .record
            .core
            .last_model_request_at
            .filter(|_| !checkpoint.elapsed());
        let entry = verdict_entry(session, now, &facts, key, stop, &verdict);
        let (acted, notified) = self.act_on_verdict(&entry, &facts, &verdict).await;
        if !acted {
            self.defer_attention(session, checkpoint).await;
            return false;
        }
        self.arm_read_rest(&facts, now);
        self.clear_deferred(session, checkpoint);
        if rests(&current.record.core.state)
            && !attention::closes_agent(&entry.decider)
            && entry.decider != WAKE_REGISTERED
        {
            self.recheck_watchers(session, &facts, notified.as_ref().map(SessionID::as_str));
        }
        false
    }

    async fn watched_session(self: &Arc<Self>, session: &str) -> Option<Session> {
        let record = self
            .store
            .across_profiles("attention supervisor reads the watched session by id")
            .session(session)
            .await;
        let watched = self.attention_watches(record.as_ref()).await;
        record.filter(|_| watched)
    }

    /// A session that is not judged itself can still end what a quiet one waits for.
    async fn observe_unwatched(self: &Arc<Self>, record: &Session, view: &View) {
        let session = &record.id;
        let watched = {
            let mut kept = self.monitors.attention.kept.lock();
            kept.stops.remove(session);
            kept.has_quiet_watcher(session.as_str())
        };
        if !watched || !rests(&view.record.core.state) {
            return;
        }
        let subjects = self.session_subjects(record).await;
        let mut kept = self.monitors.attention.kept.lock();
        if kept
            .quiet_watchers(session.as_str(), &subjects, None)
            .is_empty()
        {
            return;
        }
        let (id, stopped) = (kept.next_id(), view.record.core.state_sequence);
        let (d, stopping) = (self.clone(), session.clone());
        let timer = self
            .life
            .after_func(&self.clock, STOP_TIMER, STOP_WAIT, move || {
                Box::pin(async move {
                    d.take_stop(stopping.as_str(), id);
                    let current = d.runtime_view(stopping.as_str()).await;
                    if current.record.core.state_sequence == stopped
                        && rests(&current.record.core.state)
                    {
                        d.recheck_watchers_of_session(stopping.as_str()).await;
                    }
                })
            });
        kept.stops.insert(session.clone(), Armed { id, timer });
    }

    /// One timer serves all the workers that the same agent read of.
    fn arm_read_rest(self: &Arc<Self>, facts: &Facts, now: SystemTime) {
        let reader = facts.done_worker.as_ref();
        let reader = reader.and_then(|worker| worker.reader.clone());
        let (Some(reader), Some(left)) = (reader, attention::read_rest_left(facts)) else {
            return;
        };
        let due = now + left;
        let mut kept = self.monitors.attention.kept.lock();
        let armed = kept.read_rests.get(&reader);
        if armed.is_some_and(|armed| armed.due <= due) {
            return;
        }
        let (d, read_by) = (self.clone(), reader.clone());
        let rested = move || -> BoxFuture<()> {
            Box::pin(async move {
                d.monitors.attention.kept.lock().read_rests.remove(&read_by);
                d.recheck_workers_read_by(read_by.as_str());
            })
        };
        let timer = self
            .life
            .after_func_at(&self.clock, READ_REST_TIMER, due, rested);
        kept.read_rests.insert(reader, ReadRest { timer, due });
    }

    /// Looks again at the finished workers that stayed open until the session read its mail.
    pub fn recheck_workers_read_by(self: &Arc<Self>, session: &str) {
        if !self.role.active() {
            return;
        }
        let kept = self.monitors.attention.kept.lock();
        let waiting = kept.workers_waiting_for_reader(session);
        drop(kept);
        self.look_again("attentionMailRead", waiting);
    }

    async fn session_subjects(self: &Arc<Self>, record: &Session) -> Vec<String> {
        let mut subjects = vec![record.id.as_str().into()];
        let tended = self.attention_tended_seeds(record).await;
        subjects.extend(tended.into_iter().filter(|seed| !seed.is_empty()));
        subjects
    }

    async fn recheck_watchers_of_session(self: &Arc<Self>, session: &str) {
        if !self.role.active() {
            return;
        }
        let Some(record) = self
            .store
            .across_profiles("attention supervisor reads the session to recheck its watchers")
            .session(session)
            .await
        else {
            return;
        };
        if !self
            .monitors
            .attention
            .kept
            .lock()
            .has_quiet_watcher(session)
        {
            return;
        }
        let subjects = self.session_subjects(&record).await;
        let kept = self.monitors.attention.kept.lock();
        let touched = kept.quiet_watchers(session, &subjects, None);
        drop(kept);
        self.look_again("attentionWatchers", touched);
    }

    fn recheck_watchers(self: &Arc<Self>, session: &str, facts: &Facts, skip: Option<&str>) {
        if !self.role.active() {
            return;
        }
        let seeds = facts.stake.iter().chain(&facts.tended);
        let seeds = seeds
            .map(|seed| seed.id.clone())
            .filter(|seed| !seed.is_empty());
        let subjects: Vec<String> = std::iter::once(session.to_string()).chain(seeds).collect();
        let kept = self.monitors.attention.kept.lock();
        let touched = kept.quiet_watchers(session, &subjects, skip);
        drop(kept);
        self.look_again("attentionWatchers", touched);
    }

    pub(super) async fn record_verdict(self: &Arc<Self>, entry: &LogEntry, verdict: &Verdict) {
        let judged = Judged::from_entry(entry);
        let session = entry.session.clone();
        self.monitors
            .attention
            .kept
            .lock()
            .judged
            .insert(session, judged);
        self.write_down_verdict(entry, verdict.clone()).await;
    }

    /// A verdict that follows from an earlier one, on the same facts.
    pub(super) async fn record_escalation(self: &Arc<Self>, entry: &LogEntry) {
        let entry = {
            let mut kept = self.monitors.attention.kept.lock();
            let previous = kept.judged.get(&entry.session);
            let entry = LogEntry {
                kind: Some(LogKind::Verdict),
                key: previous
                    .map(|judged| judged.key.clone())
                    .unwrap_or_default(),
                stop: previous.and_then(|judged| judged.stop),
                subjects: previous
                    .map(|judged| judged.subjects.clone())
                    .unwrap_or_default(),
                ..entry.clone()
            };
            let judged = Judged::from_entry(&entry);
            kept.judged.insert(entry.session.clone(), judged);
            entry
        };
        let kind = entry.verdict.unwrap_or(Kind::Unsure);
        let verdict = Verdict {
            label: entry.label,
            ..Verdict::new(kind, entry.decider.clone(), entry.reason.clone())
        };
        self.write_down_verdict(&entry, verdict).await;
    }

    async fn write_down_verdict(self: &Arc<Self>, entry: &LogEntry, verdict: Verdict) {
        self.append_attention_log(entry).await;
        self.log_verdict(entry, &verdict);
        self.start_follow_up(entry, verdict);
    }

    pub(super) fn log_verdict(&self, entry: &LogEntry, verdict: &Verdict) {
        let checkpoint = entry.checkpoint.map(|checkpoint| checkpoint.to_string());
        let checkpoint = checkpoint.unwrap_or_default();
        self.logf(&format!(
            "attention: session={} checkpoint={checkpoint} {verdict}",
            entry.session
        ));
    }

    fn start_follow_up(self: &Arc<Self>, entry: &LogEntry, verdict: Verdict) {
        let session = entry.session.clone();
        let mut kept = self.monitors.attention.kept.lock();
        let id = kept.next_id();
        let (d, judged) = (self.clone(), session.clone());
        let work = move || -> BoxFuture<()> {
            Box::pin(async move { d.resolve_follow_up(judged.as_str(), id, NOTHING).await })
        };
        let life = &self.life;
        let timer = life.after_func(&self.clock, FOLLOW_UP_TIMER, FOLLOW_UP_WINDOW, work);
        let follow_up = FollowUp {
            id,
            verdict_at: entry.at,
            checkpoint: entry.checkpoint,
            verdict,
            timer,
        };
        kept.follow_ups.entry(session).or_default().push(follow_up);
    }

    pub(super) async fn resolve_follow_ups(&self, session: &str, outcome: &str) {
        let pending: Vec<u64> = {
            let kept = self.monitors.attention.kept.lock();
            let pending = kept.follow_ups.get(session).into_iter().flatten();
            pending.map(|follow_up| follow_up.id).collect()
        };
        for id in pending {
            self.resolve_follow_up(session, id, outcome).await;
        }
    }

    async fn resolve_follow_up(&self, session: &str, id: u64, outcome: &str) {
        let resolved = {
            let mut kept = self.monitors.attention.kept.lock();
            let pending = kept.follow_ups.get_mut(session);
            pending.and_then(|pending| {
                let at = pending.iter().position(|follow_up| follow_up.id == id)?;
                Some(pending.remove(at))
            })
        };
        let Some(resolved) = resolved else { return };
        let FollowUp {
            verdict_at,
            checkpoint,
            verdict,
            timer,
            ..
        } = resolved;
        timer.stop();
        self.record_follow_up(session, verdict_at, checkpoint, &verdict, outcome)
            .await;
    }
}

fn verdict_entry(
    session: &str,
    at: SystemTime,
    facts: &Facts,
    key: String,
    stop: Option<SystemTime>,
    verdict: &Verdict,
) -> LogEntry {
    LogEntry {
        kind: Some(LogKind::Verdict),
        at: Some(at),
        session: SessionID::new(session),
        checkpoint: facts.checkpoint,
        key,
        stop,
        subjects: subjects(facts),
        verdict: Some(verdict.kind),
        decider: verdict.decider.clone(),
        label: verdict.label,
        reason: verdict.reason.clone(),
        failure: verdict.failure,
        fallback: verdict.fallback,
        fallback_reason: verdict.fallback_reason.clone(),
        probabilities: verdict.probabilities.clone(),
        latency_ms: i64::try_from(verdict.latency.as_millis()).unwrap_or(i64::MAX),
        facts: RawJson::new(golang::json(facts).unwrap_or_default()),
        ..LogEntry::default()
    }
}
