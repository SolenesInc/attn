//! What a session is doing, read from what its terminal, its harness and the classifier say.

use std::time::{Duration, SystemTime};

use attn_protocol::go_values::{
    STATE_IDLE, STATE_PENDING_APPROVAL, STATE_UNKNOWN, STATE_WAITING_INPUT, STATE_WORKING,
};

use crate::harness::Signals;
use crate::names::names;
use crate::runtime::{StandingVerdict, VerdictClaim};

/// A session that attn can bring back, which the protocol names and Go's daemon alone sets.
pub const STATE_RECOVERABLE: &str = "recoverable";

names! {
    pub enum Source {
        Heartbeat = "heartbeat",
        ProgramStatus = "program_status",
        AppServer = "app_server",
        Bracket = "hook_bracket",
        HarnessEvent = "harness_event",
        Classifier = "classifier",
        Process = "process",
    }
}

names! {
    pub enum Claim {
        Busy = "busy",
        Settled = "settled",
        ApprovalPending = "approval_pending",
        NeedsInput = "needs_input",
        FolderTrust = "folder_trust_question",
        Idle = "idle",
        Parked = "parked",
        Exited = "exited",
        StopFailed = "stop_failed",
        TurnAborted = "turn_aborted",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub source: Source,
    pub claim: Claim,
    pub detail: String,
    pub observed_at: SystemTime,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalEvidence {
    pub heartbeat: Option<Observation>,
    pub program_status: Option<Observation>,
    pub process: Option<Observation>,
    pub reviewer_in_loop: bool,
    pub last_busy_at: Option<SystemTime>,
    pub last_movement: Option<SystemTime>,
    /// When the newest program status was read, also one that cleared the status.
    pub last_program_status_at: Option<SystemTime>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConversationEvidence {
    pub last_harness_event: Option<Observation>,
    pub standing_verdict: Option<StandingVerdict>,
    pub link_parked_at: Option<SystemTime>,
    pub turn_open: bool,
    pub turn_ever_opened: bool,
    pub turn_since: Option<SystemTime>,
    pub tool_open: bool,
    pub background_work: bool,
    pub background_ended_at: Option<SystemTime>,
    pub pending_cron: bool,
    pub compacting: bool,
    pub idle_compaction: bool,
    pub busy_at_stop: Option<SystemTime>,
    pub initial_prompt_owed: bool,
    pub prompt_idle_at: Option<SystemTime>,
    pub classifying_since: Option<SystemTime>,
}

#[derive(Clone, Copy)]
struct Evidence<'a> {
    terminal: &'a TerminalEvidence,
    conversation: &'a ConversationEvidence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Policy {
    pub heartbeat_ttl: Duration,
    pub heartbeat_settle_after: Duration,
    pub stale_after: Duration,
    pub stuck_after: Duration,
    pub settle_grace: Duration,
    pub classifier_timeout: Duration,
    pub reviewer_dwell: Duration,
    pub parked_after: Duration,
}

const DEFAULT_HEARTBEAT_SETTLE_AFTER: Duration = Duration::from_secs(5);
const DEFAULT_STALE_AFTER: Duration = Duration::from_mins(1);
const DEFAULT_STUCK_AFTER: Duration = Duration::from_secs(90);
const DEFAULT_SETTLE_GRACE: Duration = Duration::from_secs(4);
const DEFAULT_CLASSIFIER_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_PARKED_AFTER: Duration = Duration::from_mins(30);

pub fn shell() -> Signals {
    Signals {
        heartbeat: Duration::from_millis(2500),
        reviewer_dwell: Duration::from_mins(1),
        ..Signals::default()
    }
}

pub fn unregistered() -> Signals {
    Signals {
        heartbeat: Duration::from_millis(500),
        reviewer_dwell: Duration::from_mins(1),
        ..Signals::default()
    }
}

pub fn policy_for(signals: &Signals) -> Policy {
    Policy {
        heartbeat_ttl: signals.heartbeat,
        heartbeat_settle_after: DEFAULT_HEARTBEAT_SETTLE_AFTER,
        stale_after: DEFAULT_STALE_AFTER,
        stuck_after: DEFAULT_STUCK_AFTER,
        settle_grace: DEFAULT_SETTLE_GRACE,
        classifier_timeout: DEFAULT_CLASSIFIER_TIMEOUT,
        reviewer_dwell: signals.reviewer_dwell,
        parked_after: DEFAULT_PARKED_AFTER,
    }
}

names! {
    pub enum Reason {
        ProcessExited = "process_exited",
        HeartbeatBusy = "heartbeat_busy",
        ProgramWorking = "program_working",
        ProgramBlocked = "program_blocked",
        ProgramError = "program_error",
        ProgramSettled = "program_settled",
        ApprovalOpen = "approval_open",
        QuestionOpen = "question_open",
        FolderTrust = "folder_trust_question",
        CronPending = "cron_pending",
        BracketOpen = "bracket_open",
        PromptIdle = "prompt_idle",
        BracketStale = "bracket_stale",
        HeartbeatSettled = "heartbeat_settled",
        SettleGrace = "settle_grace",
        AwaitingVerdict = "awaiting_verdict",
        BackgroundWork = "background_work",
        BackgroundParked = "background_parked",
        ParkedExpired = "parked_expired",
        Compacting = "compacting",
        StopFailed = "stop_failed",
        TurnAborted = "turn_aborted",
        ClassifierVerdict = "classifier_verdict",
        AtPrompt = "at_prompt",
        PromptOwed = "prompt_owed",
        Stuck = "stuck",
        NoEvidence = "no_evidence",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// None is Go's Hold: the session keeps the state it has.
    pub state: Option<&'static str>,
    pub reason: Reason,
    pub detail: String,
}

fn answer(state: &'static str, reason: Reason) -> Resolution {
    Resolution {
        state: Some(state),
        reason,
        detail: String::new(),
    }
}

fn answer_from(state: &'static str, reason: Reason, observed: &Observation) -> Resolution {
    Resolution {
        detail: observed.detail.clone(),
        ..answer(state, reason)
    }
}

fn hold(reason: Reason) -> Resolution {
    Resolution {
        state: None,
        reason,
        detail: String::new(),
    }
}

pub fn resolve(
    terminal: &TerminalEvidence,
    conversation: &ConversationEvidence,
    policy: &Policy,
    now: SystemTime,
) -> Resolution {
    Evidence {
        terminal,
        conversation,
    }
    .resolve(policy, now)
}

/// The first instant after now at which the resolution is another one, if nothing new is seen.
pub fn next_change(
    terminal: &TerminalEvidence,
    conversation: &ConversationEvidence,
    policy: &Policy,
    now: SystemTime,
) -> Option<SystemTime> {
    let evidence = Evidence {
        terminal,
        conversation,
    };
    let current = evidence.resolve(policy, now);
    let instants = evidence.expiry_instants(policy, now).into_iter();
    let mut changes = instants.filter(|at| evidence.resolve(policy, *at) != current);
    changes.next()
}

pub fn parked(
    terminal: &TerminalEvidence,
    conversation: &ConversationEvidence,
    policy: &Policy,
    now: SystemTime,
) -> bool {
    Evidence {
        terminal,
        conversation,
    }
    .parked_window_open(policy, now)
}

pub fn dwell_for(
    state: &str,
    terminal: &TerminalEvidence,
    conversation: &ConversationEvidence,
    policy: &Policy,
) -> Duration {
    let evidence = Evidence {
        terminal,
        conversation,
    };
    if state == STATE_PENDING_APPROVAL && terminal.reviewer_in_loop && !evidence.waits_on_user() {
        return policy.reviewer_dwell;
    }
    Duration::ZERO
}

pub fn classifier_verdict_pending(
    conversation: &ConversationEvidence,
    policy: &Policy,
    now: SystemTime,
) -> bool {
    let since = conversation.classifying_since;
    since.is_some_and(|since| passed(since, now) <= policy.classifier_timeout)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Standing<'a> {
    pub verdict: Option<&'a StandingVerdict>,
    pub harness_event: Option<&'a Observation>,
}

/// The verdict and the harness event that no later work has overtaken.
pub fn standing_observations<'a>(
    terminal: &'a TerminalEvidence,
    conversation: &'a ConversationEvidence,
) -> Standing<'a> {
    let evidence = Evidence {
        terminal,
        conversation,
    };
    Standing {
        verdict: conversation
            .standing_verdict
            .as_ref()
            .filter(|verdict| !evidence.superseded_by_busy_at(verdict.observed_at)),
        harness_event: conversation
            .last_harness_event
            .as_ref()
            .filter(|seen| !evidence.superseded_by_busy(seen)),
    }
}

pub fn clear_program_status(
    terminal: &mut TerminalEvidence,
    conversation: &mut ConversationEvidence,
) {
    let evidence = Evidence {
        terminal,
        conversation,
    };
    let event = conversation.last_harness_event.as_ref();
    if event.is_some_and(|event| evidence.superseded_by_program_status(event)) {
        conversation.last_harness_event = None;
    }
    terminal.program_status = None;
}

pub fn took_a_turn(conversation: &ConversationEvidence) -> bool {
    conversation.turn_open
        || conversation.tool_open
        || conversation.turn_ever_opened
        || conversation.standing_verdict.is_some()
        || conversation.link_parked_at.is_some()
        || conversation.classifying_since.is_some()
}

/// Zero for what is still to come.
fn passed(since: SystemTime, now: SystemTime) -> Duration {
    now.duration_since(since).unwrap_or_default()
}

/// Whether a program that says it works means what its ended turn left running. A turn that begins says no words.
pub fn tells_of_background_work(status: &Observation, conversation: &ConversationEvidence) -> bool {
    status.claim == Claim::Busy && !status.detail.is_empty() && conversation.background_work
}

fn program_status_edge(status: &Observation) -> Option<Resolution> {
    let (state, reason) = match status.claim {
        Claim::Busy => (STATE_WORKING, Reason::ProgramWorking),
        Claim::ApprovalPending | Claim::NeedsInput => {
            (STATE_PENDING_APPROVAL, Reason::ProgramBlocked)
        }
        Claim::StopFailed => (STATE_WAITING_INPUT, Reason::ProgramError),
        _ => return None,
    };
    Some(answer_from(state, reason, status))
}

impl<'a> Evidence<'a> {
    fn resolve(self, policy: &Policy, now: SystemTime) -> Resolution {
        let Evidence {
            terminal,
            conversation,
        } = self;
        if let Some(process) = &terminal.process
            && process.claim == Claim::Exited
        {
            return answer_from(STATE_IDLE, Reason::ProcessExited, process);
        }

        if let Some(status) = &terminal.program_status {
            let said = || match self.shows_background_work() {
                true => None,
                false => program_status_edge(status),
            };
            if let Some(resolved) = self.harness_edge(policy).or_else(said) {
                return resolved;
            }
        } else if self.heartbeat_busy(policy, now) {
            return self.running();
        }

        if let Some(resolved) = self.harness_edge(policy) {
            return resolved;
        }

        if let Some(event) = &conversation.last_harness_event
            && event.claim == Claim::TurnAborted
            && !self.superseded_by_busy(event)
        {
            return answer_from(STATE_IDLE, Reason::TurnAborted, event);
        }

        let stuck = self.stopped_moving(policy, now);
        if conversation.compacting {
            if stuck {
                return answer(STATE_UNKNOWN, Reason::Stuck);
            }
            return answer(STATE_WORKING, Reason::Compacting);
        }

        let background_ended = conversation.background_ended_at;
        if background_ended.is_some_and(|at| passed(at, now) <= policy.settle_grace) {
            return hold(Reason::SettleGrace);
        }

        if conversation.background_work {
            return self.background_work(policy, now, stuck);
        }

        if self.prompt_idle_confirmed() {
            return self.settled(Reason::PromptIdle, policy, now);
        }

        if conversation.turn_open || conversation.tool_open {
            return self.open_bracket(policy, now, stuck);
        }

        let signal = self.live_signal();
        let took_a_turn = took_a_turn(conversation);
        if let Some(signal) = signal
            && took_a_turn
        {
            let settle_after = policy.heartbeat_settle_after;
            if signal.claim == Claim::Busy && !self.silent_for(settle_after, now) {
                return self.running();
            }
            let fallback = match terminal.program_status {
                Some(_) => Reason::ProgramSettled,
                None => Reason::HeartbeatSettled,
            };
            return self.settled(fallback, policy, now);
        }

        if conversation.pending_cron {
            return self.settled(Reason::CronPending, policy, now);
        }

        if signal.is_some_and(|signal| signal.claim == Claim::Settled) && !took_a_turn {
            if conversation.initial_prompt_owed {
                return hold(Reason::PromptOwed);
            }
            return answer(STATE_IDLE, Reason::AtPrompt);
        }

        if let Some(verdict) = self.classifier_verdict() {
            return verdict;
        }

        if conversation.turn_ever_opened && stuck {
            return answer(STATE_UNKNOWN, Reason::Stuck);
        }

        answer(STATE_UNKNOWN, Reason::NoEvidence)
    }

    fn background_work(self, policy: &Policy, now: SystemTime, stuck: bool) -> Resolution {
        if let Some(verdict) = self.classifier_verdict() {
            return verdict;
        }
        if self.parked_at().is_some() {
            if self.parked_window_open(policy, now) {
                return answer(STATE_WORKING, Reason::BackgroundParked);
            }
            if self.prompt_idle_confirmed() || self.shows_background_work() {
                return self.settled(Reason::ParkedExpired, policy, now);
            }
        }
        if classifier_verdict_pending(self.conversation, policy, now) {
            return answer(STATE_WORKING, Reason::BackgroundWork);
        }
        if self.prompt_idle_confirmed() {
            return self.settled(Reason::PromptIdle, policy, now);
        }
        if stuck {
            return answer(STATE_UNKNOWN, Reason::Stuck);
        }
        answer(STATE_WORKING, Reason::BackgroundWork)
    }

    fn open_bracket(self, policy: &Policy, now: SystemTime, stuck: bool) -> Resolution {
        if stuck {
            return answer(STATE_UNKNOWN, Reason::Stuck);
        }
        if !self.silent_for(policy.stale_after, now) {
            return self.running();
        }
        if let Some(verdict) = self.classifier_verdict() {
            return verdict;
        }
        if !self.silent_for(policy.stale_after + policy.settle_grace, now) {
            return hold(Reason::SettleGrace);
        }
        self.settled(Reason::BracketStale, policy, now)
    }

    fn expiry_instants(self, policy: &Policy, now: SystemTime) -> Vec<SystemTime> {
        let Evidence {
            terminal,
            conversation,
        } = self;
        let seen_at = |seen: &Option<Observation>| seen.as_ref().map(|seen| seen.observed_at);
        let last_active = self.last_active_at();
        let lifetimes = [
            (seen_at(&terminal.heartbeat), policy.heartbeat_ttl),
            (last_active, policy.heartbeat_settle_after),
            (last_active, policy.stale_after),
            (last_active, policy.stale_after + policy.settle_grace),
            (terminal.last_movement, policy.stuck_after),
            (conversation.classifying_since, policy.classifier_timeout),
            (conversation.background_ended_at, policy.settle_grace),
            (self.parked_at(), policy.parked_after),
        ];
        let instants = lifetimes
            .into_iter()
            .filter_map(|(base, lifetime)| Some(base? + lifetime + Duration::from_nanos(1)));
        let mut instants: Vec<_> = instants.filter(|at| *at > now).collect();
        instants.sort();
        instants
    }

    fn running(self) -> Resolution {
        if self.conversation.turn_open || self.conversation.tool_open {
            return answer(STATE_WORKING, Reason::BracketOpen);
        }
        match self.live_signal() {
            Some(signal) => answer_from(STATE_WORKING, Reason::HeartbeatBusy, signal),
            None => answer(STATE_WORKING, Reason::HeartbeatBusy),
        }
    }

    fn live_signal(self) -> Option<&'a Observation> {
        let status = self.terminal.program_status.as_ref();
        status.or(self.terminal.heartbeat.as_ref())
    }

    fn settled(self, fallback: Reason, policy: &Policy, now: SystemTime) -> Resolution {
        if let Some(verdict) = self.classifier_verdict() {
            return verdict;
        }
        if classifier_verdict_pending(self.conversation, policy, now) {
            return hold(Reason::AwaitingVerdict);
        }
        answer(STATE_IDLE, fallback)
    }

    fn harness_edge(self, policy: &Policy) -> Option<Resolution> {
        let event = self.conversation.last_harness_event.as_ref()?;
        if self.superseded_by_busy(event) || self.superseded_by_program_status(event) {
            return None;
        }
        let (state, reason) = match event.claim {
            Claim::ApprovalPending if self.reviewed_approvals_show_on_the_terminal(policy) => {
                return None;
            }
            Claim::ApprovalPending => (STATE_PENDING_APPROVAL, Reason::ApprovalOpen),
            Claim::NeedsInput => (STATE_WAITING_INPUT, Reason::QuestionOpen),
            Claim::FolderTrust => return Some(answer(STATE_WAITING_INPUT, Reason::FolderTrust)),
            Claim::StopFailed => (STATE_WAITING_INPUT, Reason::StopFailed),
            _ => return None,
        };
        Some(answer_from(state, reason, event))
    }

    fn reviewed_approvals_show_on_the_terminal(self, policy: &Policy) -> bool {
        let status = self.terminal.program_status.as_ref();
        let reviewer_answers = self.terminal.reviewer_in_loop && !policy.reviewer_dwell.is_zero();
        reviewer_answers && status.is_some_and(|status| status.source == Source::ProgramStatus)
    }

    fn parked_at(self) -> Option<SystemTime> {
        let from_verdict = self
            .conversation
            .standing_verdict
            .as_ref()
            .filter(|verdict| verdict.claim == VerdictClaim::Parked)
            .map(|verdict| verdict.observed_at);
        let at = from_verdict.or(self.conversation.link_parked_at)?;
        (!self.superseded_by_busy_at(at)).then_some(at)
    }

    fn parked_window_open(self, policy: &Policy, now: SystemTime) -> bool {
        self.parked_at()
            .is_some_and(|at| passed(at, now) <= policy.parked_after)
    }

    fn classifier_verdict(self) -> Option<Resolution> {
        let verdict = self.conversation.standing_verdict.as_ref()?;
        if self.superseded_by_busy_at(verdict.observed_at) {
            return None;
        }
        let state = match verdict.claim {
            VerdictClaim::Waiting => STATE_WAITING_INPUT,
            VerdictClaim::Idle => STATE_IDLE,
            VerdictClaim::Parked => return None,
        };
        Some(answer(state, Reason::ClassifierVerdict))
    }

    fn shows_background_work(self) -> bool {
        let status = self.terminal.program_status.as_ref();
        status.is_some_and(|status| tells_of_background_work(status, self.conversation))
    }

    fn waits_on_user(self) -> bool {
        let status = self.terminal.program_status.as_ref();
        status.is_some_and(|status| match status.claim {
            Claim::NeedsInput => true,
            Claim::ApprovalPending => status.source == Source::ProgramStatus,
            _ => false,
        })
    }

    fn superseded_by_busy(self, seen: &Observation) -> bool {
        self.superseded_by_busy_at(seen.observed_at)
    }

    fn superseded_by_busy_at(self, observed_at: SystemTime) -> bool {
        let busy_at = self.terminal.last_busy_at;
        busy_at.is_some_and(|busy_at| busy_at > observed_at)
    }

    fn superseded_by_program_status(self, event: &Observation) -> bool {
        let status = self.terminal.program_status.as_ref();
        status.is_some_and(|status| {
            let only_settled = event.claim == Claim::StopFailed && status.claim == Claim::Settled;
            !only_settled && event.observed_at <= status.observed_at
        })
    }

    fn heartbeat_busy(self, policy: &Policy, now: SystemTime) -> bool {
        let Some(heartbeat) = &self.terminal.heartbeat else {
            return false;
        };
        let event = self.conversation.last_harness_event.as_ref();
        let read_before = event.is_some_and(|event| heartbeat.observed_at <= event.observed_at);
        heartbeat.claim == Claim::Busy
            && passed(heartbeat.observed_at, now) <= policy.heartbeat_ttl
            && !read_before
    }

    fn stopped_moving(self, policy: &Policy, now: SystemTime) -> bool {
        let moved = self.terminal.last_movement;
        moved.is_some_and(|moved| passed(moved, now) > policy.stuck_after)
    }

    fn prompt_idle_confirmed(self) -> bool {
        self.conversation.prompt_idle_at > self.terminal.last_busy_at
    }

    fn silent_for(self, limit: Duration, now: SystemTime) -> bool {
        let active = self.last_active_at();
        active.is_some_and(|active| passed(active, now) > limit)
    }

    fn last_active_at(self) -> Option<SystemTime> {
        let busy_at = self.terminal.last_busy_at?;
        let status = self.terminal.program_status.as_ref();
        Some(status.map_or(busy_at, |status| busy_at.max(status.observed_at)))
    }
}
