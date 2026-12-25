//! What the supervisor remembers of each session: its verdicts, the notices it waits on and the turns it opened.

use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_harness::Named;
use attn_harness::attention::{
    self, Checkpoint, DECIDER_NONE, Facts, Failure, Kind, LogEntry, LogKind,
};
use attn_harness::sessionstate::Reason;
use attn_protocol::go_values::{STATE_IDLE, STATE_WAITING_INPUT};
use attn_protocol::{SessionAttention, SessionID};
use attn_rt::clock::FuncTimer;
use attn_rt::golang;
use attn_session_monitor::{View, runs_in};
use parking_lot::Mutex;

use super::outposts::Outposts;

const WAKE_REGISTERED: &str = "rule:wake_registered";

#[derive(Default)]
pub struct Ledger {
    pub(super) kept: Mutex<Kept>,
    pub(super) judging: attn_rt::KeyedLocks<SessionID>,
    pub(super) log: tokio::sync::Mutex<()>,
}

#[derive(Default)]
pub(super) struct Kept {
    pub last_fact_at: Option<SystemTime>,
    pub started_at: Option<SystemTime>,
    pub loaded: bool,
    pub stops: HashMap<SessionID, Armed>,
    pub elapsed: HashMap<SessionID, ElapsedCheckpoint>,
    pub judged: HashMap<SessionID, Judged>,
    pub surfaced: HashMap<SessionID, SurfacedTurn>,
    pub follow_ups: HashMap<SessionID, Vec<FollowUp>>,
    pub deferred: HashMap<SessionID, Checkpoint>,
    pub waits: HashMap<SessionID, Wait>,
    pub dispatcher_asks: HashMap<SessionID, DispatcherNotice>,
    pub finished: HashMap<SessionID, FinishedAgent>,
    pub outposts: Outposts,
    last_id: u64,
}

/// Tells an entry from a later one of the same session, where Go compares pointers.
pub(super) type EntryId = u64;

pub(super) struct Armed {
    pub id: EntryId,
    #[expect(dead_code, reason = "dropping it stops the timer")]
    pub timer: FuncTimer,
}

pub(super) struct ElapsedCheckpoint {
    #[expect(dead_code, reason = "dropping it stops the timer")]
    pub timer: FuncTimer,
    pub due: SystemTime,
    pub silent: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub(super) struct Judged {
    pub key: String,
    pub stop: Option<SystemTime>,
    pub subjects: Vec<String>,
    pub failure: Option<Failure>,
    pub verdict: SessionAttention,
}

#[derive(Clone, Debug)]
pub(super) struct SurfacedTurn {
    pub opened_at: Option<SystemTime>,
    pub attention: SessionAttention,
}

pub(super) struct FollowUp {
    pub id: EntryId,
    pub verdict_at: Option<SystemTime>,
    pub checkpoint: Option<Checkpoint>,
    pub verdict: attention::Verdict,
    pub timer: FuncTimer,
}

/// A background wait that the supervisor asked its agent about.
#[derive(Default)]
pub(super) struct Wait {
    pub id: EntryId,
    pub since: Option<SystemTime>,
    pub notice: Option<Checkpoint>,
    pub noticed_at: Option<SystemTime>,
    pub silent: Option<SystemTime>,
    pub answered: bool,
    pub kept_waiting: bool,
    pub deadline: Option<FuncTimer>,
}

pub(super) struct DispatcherNotice {
    pub id: EntryId,
    pub notice: LogEntry,
    pub timer: Option<FuncTimer>,
}

#[derive(Default)]
pub(super) struct FinishedAgent {
    pub id: EntryId,
    pub verdict: LogEntry,
    pub noticed_at: Option<SystemTime>,
    pub silent: Option<SystemTime>,
    pub deadline: Option<FuncTimer>,
    /// A deadline was set once, so a restart of a link sets no other.
    pub asked: bool,
    pub mark: Option<SessionAttention>,
}

pub(super) fn rests(state: &str) -> bool {
    state == STATE_IDLE || state == STATE_WAITING_INPUT
}

fn parked(view: &View) -> bool {
    view.state.reason == Reason::BackgroundParked.as_str()
}

pub(super) fn waits_on_background(view: &View) -> bool {
    !view.background_tasks.is_empty() || parked(view)
}

pub(super) fn wait_rests(view: &View) -> bool {
    !runs_in(&view.state.state) || parked(view)
}

pub(super) fn last_heard_from(view: &View) -> Option<SystemTime> {
    view.last_model_request_at.max(view.last_step_at)
}

pub(super) fn silent_since(view: &View) -> Option<SystemTime> {
    last_heard_from(view).or(view.state.since)
}

pub(super) fn turn_owed(view: &View) -> bool {
    view.turn.opened_at > view.turn.settled_at
}

pub(super) fn view_changed(before: &View, after: &View) -> bool {
    let seen = |view: &View| {
        (
            view.state.sequence,
            view.run,
            view.last_model_request_at,
            view.last_step_at,
            wait_rests(view),
            waits_on_background(view),
        )
    };
    let turn = |view: &View| {
        let turn = &view.turn;
        (turn.opened_at, turn.settled_at, turn.snoozed_until)
    };
    before.state.state != after.state.state
        || seen(before) != seen(after)
        || turn(before) != turn(after)
}

pub(super) fn session_attention(entry: &LogEntry, at: Option<SystemTime>) -> SessionAttention {
    let fallback = entry.fallback.map(|failure| failure.to_string());
    SessionAttention {
        at: stamp(at),
        decider: entry.decider.clone(),
        fallback_reason: fallback.is_some().then(|| entry.fallback_reason.clone()),
        fallback,
        label: entry.label.map(|label| label.to_string()),
        reason: entry.reason.clone(),
        verdict: entry
            .verdict
            .map(|kind| kind.to_string())
            .unwrap_or_default(),
    }
}

pub(super) fn stamp(at: Option<SystemTime>) -> String {
    golang::rfc3339_nano(at.unwrap_or_else(golang::zero_time))
}

/// What a verdict was given on, so that the same facts are not judged twice.
pub(super) fn judged_key(facts: &Facts, view: &View) -> String {
    let mut key = [
        facts.fingerprint(),
        stamp(view.last_model_request_at),
        stamp(view.turn.settled_at),
    ]
    .join("|");
    if let Some(checkpoint) = facts.checkpoint.filter(|checkpoint| checkpoint.elapsed()) {
        key.push_str(&format!("|{checkpoint}|{}", stamp(silent_since(view))));
    }
    key
}

pub(super) fn subjects(facts: &Facts) -> Vec<String> {
    let mut subjects = Vec::new();
    subjects.extend(facts.stake.iter().map(|stake| stake.id.clone()));
    subjects.extend(facts.tended.iter().map(|seed| seed.id.clone()));
    let woken = facts.wakes.iter().map(|wake| &wake.seed);
    subjects.extend(woken.filter(|seed| !seed.is_empty()).cloned());
    for delegate in &facts.delegates {
        subjects.push(delegate.session.clone());
        if !delegate.stake.is_empty() {
            subjects.push(delegate.stake.clone());
        }
    }
    subjects
}

impl Judged {
    pub fn from_entry(entry: &LogEntry) -> Judged {
        Judged {
            key: entry.key.clone(),
            stop: entry.stop,
            subjects: entry.subjects.clone(),
            failure: entry.failure,
            verdict: session_attention(entry, entry.at),
        }
    }

    pub fn quiet(&self) -> bool {
        self.verdict.verdict == Kind::Quiet.to_string()
    }

    /// The supervisor was off, so no model was asked.
    pub fn undecided_while_off(&self) -> bool {
        self.verdict.decider == DECIDER_NONE && self.failure == Some(Failure::SupervisorOff)
    }

    pub fn suppresses(
        &self,
        checkpoint: Checkpoint,
        view: &View,
        facts: &Facts,
        key: &str,
        supervisor_on: bool,
    ) -> bool {
        if supervisor_on && self.undecided_while_off() {
            return false;
        }
        let same = self.key == key;
        if attention::has_open_ask(facts)
            && (!same || self.verdict.verdict != Kind::Open.to_string())
        {
            return false;
        }
        if self.verdict.decider == WAKE_REGISTERED
            && attention::rules(facts).decider != WAKE_REGISTERED
        {
            return false;
        }
        let judged_stop = checkpoint == Checkpoint::DaemonStart
            && self.stop.is_some()
            && self.stop == view.last_model_request_at;
        same || judged_stop
    }
}

/// What a new view means for a wait that the supervisor asked about.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum WaitMoved {
    No,
    Over(EntryId),
    KeptWaiting(EntryId),
}

impl Kept {
    pub fn next_id(&mut self) -> EntryId {
        self.last_id += 1;
        self.last_id
    }

    pub fn end_wait(&mut self, session: &str, id: EntryId) -> bool {
        let current = self.waits.get(session).is_some_and(|wait| wait.id == id);
        if current {
            self.waits.remove(session);
        }
        current
    }

    pub fn surface(&mut self, entry: &LogEntry) {
        let turn = SurfacedTurn {
            opened_at: entry.at,
            attention: session_attention(entry, entry.verdict_at),
        };
        self.surfaced.insert(entry.session.clone(), turn);
    }

    pub fn observe_wait(&mut self, session: &str, previous: &View, view: &View) -> WaitMoved {
        let Some(wait) = self.waits.get_mut(session) else {
            return WaitMoved::No;
        };
        let mut moved = false;
        if view.last_model_request_at != previous.last_model_request_at {
            if wait.answered {
                moved = true;
            } else {
                wait.answered = true;
                wait.deadline = None;
            }
        }
        let rests = wait_rests(view);
        if moved || rests && !waits_on_background(view) {
            return WaitMoved::Over(wait.id);
        }
        let stopped =
            rests && (!wait_rests(previous) || view.state.sequence != previous.state.sequence);
        let last_check = wait.notice == Some(Checkpoint::Elapsed4h);
        if !stopped || !wait.answered || !last_check || wait.kept_waiting {
            return WaitMoved::No;
        }
        wait.kept_waiting = true;
        WaitMoved::KeptWaiting(wait.id)
    }

    pub fn has_quiet_watcher(&self, except: &str) -> bool {
        self.judged.iter().any(|(watcher, judged)| {
            watcher != except && !self.stops.contains_key(watcher) && judged.quiet()
        })
    }

    pub fn quiet_watchers(
        &self,
        session: &str,
        subjects: &[String],
        skip: Option<&str>,
    ) -> Vec<SessionID> {
        let touched = self.judged.iter().filter(|(watcher, judged)| {
            *watcher != session
                && Some(watcher.as_str()) != skip
                && !self.stops.contains_key(*watcher)
                && judged.quiet()
                && subjects
                    .iter()
                    .any(|subject| judged.subjects.contains(subject))
        });
        touched.map(|(watcher, _)| watcher.clone()).collect()
    }

    pub fn judged_on(&self, subject: &str) -> Vec<SessionID> {
        let touched = self.judged.iter().filter(|(session, judged)| {
            judged.subjects.iter().any(|known| known == subject)
                && !self.stops.contains_key(*session)
        });
        touched.map(|(session, _)| session.clone()).collect()
    }

    /// Everything of a closed session but its follow-ups and its finished mark, which are written down as they end.
    pub fn forget(&mut self, session: &str) {
        self.waits.remove(session);
        self.dispatcher_asks.remove(session);
        self.stops.remove(session);
        self.elapsed.remove(session);
        self.deferred.remove(session);
        self.judged.remove(session);
        self.surfaced.remove(session);
        self.follow_ups.remove(session);
    }

    pub fn pause(&mut self) {
        *self = Kept {
            last_fact_at: self.last_fact_at,
            started_at: self.started_at,
            last_id: self.last_id,
            ..Kept::default()
        };
    }
}

/// What the decision log says once it is read to its end.
#[derive(Default)]
pub(super) struct Replayed {
    pub judged: HashMap<SessionID, Judged>,
    pub surfaced: HashMap<SessionID, LogEntry>,
    pub waits: HashMap<SessionID, Wait>,
    pub dispatcher_notices: HashMap<SessionID, LogEntry>,
    pub finished: HashMap<SessionID, FinishedAgent>,
    /// Verdicts whose follow-up the last daemon did not live to see.
    pub unfollowed: HashSet<(SessionID, Option<SystemTime>)>,
}

/// The verdict that a notice was sent for.
pub(super) fn noticed_verdict(notice: &LogEntry) -> LogEntry {
    LogEntry {
        kind: Some(LogKind::Verdict),
        to: SessionID::default(),
        silent_since: None,
        at: notice.verdict_at.or(notice.at),
        ..notice.clone()
    }
}

impl Replayed {
    pub fn of(entries: Vec<LogEntry>, open: impl Fn(&str) -> bool) -> Replayed {
        let mut replayed = Replayed::default();
        for entry in entries {
            replayed.read(entry, &open);
        }
        replayed
    }

    fn read(&mut self, entry: LogEntry, open: &impl Fn(&str) -> bool) {
        let session = entry.session.clone();
        match entry.kind {
            Some(LogKind::Verdict) => {
                self.unfollowed.insert((session.clone(), entry.at));
                self.judged.insert(session, Judged::from_entry(&entry));
            }
            Some(LogKind::Surfaced) if entry.verdict_at.is_some() && open(&session) => {
                self.surfaced.insert(session, entry);
            }
            Some(LogKind::Notice) if open(&session) => self.read_notice(session, entry),
            Some(LogKind::WaitEnded) => {
                self.waits.remove(&session);
            }
            Some(LogKind::NoticeDeadline) => {
                self.dispatcher_notices.remove(&session);
            }
            Some(LogKind::Marked) if entry.verdict_at.is_some() && open(&session) => {
                let agent = self.finished.entry(session).or_default();
                agent.silent = entry.silent_since;
                agent.mark = Some(session_attention(&entry, entry.verdict_at));
            }
            Some(LogKind::Unmarked) => {
                if let Some(agent) = self.finished.get_mut(&session) {
                    agent.mark = None;
                }
            }
            Some(LogKind::FinishedEnded) => {
                self.finished.remove(&session);
            }
            Some(LogKind::FollowUp) if entry.verdict_at.is_some() => {
                self.unfollowed.remove(&(session, entry.verdict_at));
            }
            _ => {}
        }
    }

    fn read_notice(&mut self, session: SessionID, entry: LogEntry) {
        if entry.to != session {
            self.dispatcher_notices.insert(session, entry);
        } else if entry.verdict == Some(Kind::Finished) && entry.verdict_at.is_some() {
            let agent = FinishedAgent {
                verdict: noticed_verdict(&entry),
                noticed_at: entry.at,
                silent: entry.silent_since,
                ..FinishedAgent::default()
            };
            self.finished.insert(session, agent);
        } else {
            let wait = Wait {
                since: entry.wait_since,
                notice: entry.checkpoint,
                noticed_at: entry.at,
                silent: entry.silent_since,
                ..Wait::default()
            };
            self.waits.insert(session, wait);
        }
    }
}
