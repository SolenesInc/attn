use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use attn_harness::chatlog::Failure;
use attn_harness::harness::{GoOnFrom, Input, Outcome, STOP_HOLD, TurnStarts, TurnUse, Voice};
use attn_harness::sessionstate::Reason;
use attn_protocol::{
    ChatFrom, InboxRingRecord, PeerTurn, SessionPlacePicture, SessionState, SupervisorNotice,
};
use attn_rt::golang::{duration_string, round};
use attn_rt::{CancelCtx, pausepoint};
use tokio::sync::Notify;

use crate::evidence::Recomputed;
use crate::lane_wire::peer_turn;
use crate::pausepoints;
use crate::registry::{Locked, Monitor};
use crate::state::settled_state;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Deferred,
    Placed,
    Failed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    #[default]
    WhenPromptReady,
    WhenWorkingOrPromptReady,
    AtTurnBoundary,
}

pub const INBOX_RING: &str = "inbox-ring";
pub const COMPACTING_CLOSE: &str = "compacting-close";
pub const ROUTINE_RUN: &str = "routine-run";
pub const ROUTINE_RESULT: &str = "routine-result";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct InputOrigin {
    /// The user wrote it in the conversation. All other input is attn's maintenance.
    pub user: bool,
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AttemptID {
    domain: String,
    key: String,
}

impl AttemptID {
    pub fn new(domain: &str, key: &str) -> AttemptID {
        AttemptID {
            domain: domain.trim().into(),
            key: key.trim().into(),
        }
    }

    pub(crate) fn key(&self) -> &str {
        &self.key
    }
}

/// Empty for an id that lacks a part.
impl fmt::Display for AttemptID {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.domain.is_empty() || self.key.is_empty() {
            return Ok(());
        }
        write!(to, "{}/{}", self.domain, self.key)
    }
}

#[derive(Clone, Debug, Default)]
pub struct Delivery {
    pub(crate) voice: Voice,
    pub turn: TurnUse,
    pub expected_driver_run: String,
    pub expected_conversation: String,
    pub id: AttemptID,
    pub text: String,
    pub pictures: Vec<SessionPlacePicture>,
    pub(crate) origin: InputOrigin,
    pub placement: Placement,
    pub allow_user_composer: bool,
    pub bypass_initial_gate: bool,
    pub compact: bool,
    pub after_turn: bool,
    /// The place that the text follows, in a chat with branches.
    pub place: Option<i64>,
    /// The files go back too then.
    pub restore_files: bool,
    pub send_anyway: bool,
    /// What the agent is told about the turns that leave then.
    pub note: String,
    pub ring: Option<InboxRingRecord>,
    /// Where attn's own input came from.
    pub from: Option<ChatFrom>,
    /// The version of its bot's instructions up to which the text tells what others changed in them.
    pub bot_instructions: Option<i64>,
    pub ask: String,
    /// What the chat shows of the user's text, when the agent reads more than they wrote.
    pub shown: String,
    /// The person wrote it, and gets it back when no agent of the chat reads it.
    pub comes_back: bool,
}

impl Delivery {
    pub fn maintenance(domain: &str, key: &str, text: &str, placement: Placement) -> Delivery {
        Delivery {
            id: AttemptID::new(domain, key),
            text: text.into(),
            voice: Voice::Attn,
            origin: InputOrigin {
                user: false,
                source: domain.into(),
            },
            placement,
            ..Delivery::default()
        }
    }

    pub fn inbox_ring(key: &str, text: &str, placement: Placement, voice: Voice) -> Delivery {
        Delivery {
            voice,
            ..Delivery::maintenance(INBOX_RING, key, text, placement)
        }
    }

    pub fn compacting(key: &str) -> Delivery {
        Delivery {
            compact: true,
            ..Delivery::maintenance(COMPACTING_CLOSE, key, "", Placement::AtTurnBoundary)
        }
    }

    pub fn chat_compact(key: &str) -> Delivery {
        Delivery {
            id: AttemptID::new("chat-compact", key),
            compact: true,
            ..Delivery::user_conversation(key, "", Placement::AtTurnBoundary)
        }
    }

    pub fn user_conversation(key: &str, text: &str, placement: Placement) -> Delivery {
        Delivery {
            id: AttemptID::new("user-conversation", key),
            text: text.into(),
            voice: Voice::User,
            origin: InputOrigin {
                user: true,
                source: String::new(),
            },
            placement,
            ..Delivery::default()
        }
    }

    pub fn composed(key: &str, text: &str) -> Delivery {
        Delivery {
            allow_user_composer: true,
            ..Delivery::user_conversation(key, text, Placement::AtTurnBoundary)
        }
    }

    pub fn returned_user_input(key: &str, text: &str, joins_turn: bool) -> Delivery {
        let placement = match joins_turn {
            true => Placement::WhenWorkingOrPromptReady,
            false => Placement::WhenPromptReady,
        };
        Delivery {
            id: AttemptID::new("returned-input", key),
            allow_user_composer: true,
            ..Delivery::user_conversation(key, text, placement)
        }
    }

    fn user_awaits_reply(&self) -> bool {
        self.origin.user || self.carries_capture()
    }

    fn carries_capture(&self) -> bool {
        let captures = self.ring.as_ref().and_then(|ring| ring.captures.as_ref());
        captures.is_some_and(|captures| !captures.is_empty())
    }

    fn notification(&self) -> Notification {
        let ring = self.ring.as_ref();
        Notification {
            source: self.origin.source.clone(),
            notice: ring.and_then(|ring| ring.notice.clone()),
            keep_turn: ring.and_then(|ring| ring.keep_turn).unwrap_or_default(),
        }
    }

    pub fn client_request_id(&self) -> Option<&str> {
        let is_client = (self.comes_back || self.compact)
            && self.origin.user
            && self.ring.is_none()
            && self.from.is_none()
            && matches!(
                self.id.domain.as_str(),
                "user-conversation" | "chat-compact"
            );
        is_client.then(|| self.id.key())
    }

    fn input(&self, pending_approval: bool, asked_in_turn: bool) -> Input {
        let request_id = self.client_request_id().unwrap_or_default().into();
        Input {
            id: self.id.to_string(),
            request_id,
            text: self.text.clone(),
            pictures: self.pictures.clone(),
            voice: self.voice,
            from: self.from.clone(),
            bot_instructions: self.bot_instructions,
            ask: self.ask.clone(),
            shown: self.shown.clone(),
            comes_back: self.comes_back,
            ring: self.ring.clone(),
            turn: self.turn,
            after_turn: self.after_turn,
            go_on_from: self.place.map(|place| GoOnFrom {
                place,
                request_id: self.id.key().into(),
                note: self.note.clone(),
                restore_files: self.restore_files,
            }),
            send_anyway: self.send_anyway,
            pending_approval,
            asked_in_turn,
        }
    }
}

/// Names a run by the lane's count of runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RunRef(u64);

#[derive(Clone, Debug, Default)]
pub struct Attempt {
    pub uncertain: bool,
    pub stage: Stage,
    pub at: Option<SystemTime>,
    pub err: Option<InputError>,
    pub held: bool,
    pub taken_as: Option<PeerTurn>,
    pub(crate) steered: bool,
    pub(crate) harness_refused_turn_use: bool,
}

impl Attempt {
    pub fn deferred(err: InputError) -> Attempt {
        Attempt {
            err: Some(err),
            ..Attempt::default()
        }
    }

    pub(crate) fn failed(err: InputError) -> Attempt {
        Attempt {
            stage: Stage::Failed,
            err: Some(err),
            ..Attempt::default()
        }
    }
}

pub(crate) struct RunState {
    pub reference: RunRef,
    pub credited: bool,
    pub notification: Notification,
    pub launch: bool,
    pub prompted: bool,
    pub started_at: SystemTime,
}

#[derive(Clone, Default)]
pub(crate) struct Notification {
    /// Empty for a run that no notification started.
    pub source: String,
    pub notice: Option<SupervisorNotice>,
    pub keep_turn: bool,
}

impl RunState {
    fn new(epoch: u64, started_at: SystemTime) -> RunState {
        RunState {
            reference: RunRef(epoch),
            credited: false,
            notification: Notification::default(),
            launch: false,
            prompted: false,
            started_at,
        }
    }

    fn started_by_notification(&self) -> bool {
        !self.notification.source.is_empty() && !self.credited
    }
}

#[derive(Default)]
pub(crate) struct Lane {
    id: u64,
    pub run: Option<RunState>,
    question_in_turn: bool,
    /// A placement is under way, from its first wait to what it records at its end.
    pub placing: bool,
    /// attn's text is in the terminal and its Enter is not, so the user's keys wait.
    pub submitting: bool,
    changed: Arc<Notify>,
    placed: HashMap<String, Attempt>,
    credit_next_run: bool,
    notify_next_run: Notification,
    launch_next_run: bool,
    pub stopped_after_notification: bool,
    pub epoch: u64,
    pub last_user_run_at: Option<SystemTime>,
    pub user_submit: bool,
    pub phase: SessionState,
    pub stopped: bool,
    pub closing: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InputError {
    BlockedByApproval,
    TargetWorking,
    TurnUseNotTyped,
    /// With how long the terminal must stay quiet yet, when that is known.
    UserTyping(Option<Duration>),
    LaneClosed,
    /// With how long attn's input waits at most, when that is known.
    SessionStopped(Option<Duration>),
    SessionClosing,
    ClosingRefusesUserInput,
    InitialPrompt,
    HarnessStarting,
    /// The call to the machine that runs the session failed.
    CallFailed(String),
    /// A chat did not take the input, with the words that its reason has here.
    Refused(String, Failure),
    Other(String),
}

impl InputError {
    pub(crate) fn other(text: impl Into<String>) -> InputError {
        InputError::Other(text.into())
    }

    pub fn retry_delay(&self) -> Option<Duration> {
        match self {
            InputError::UserTyping(after) | InputError::SessionStopped(after) => *after,
            _ => None,
        }
    }

    pub fn failure(&self) -> Option<&Failure> {
        match self {
            InputError::Refused(_, failure) => Some(failure),
            _ => None,
        }
    }

    fn of_chat(reason: String, failure: Option<Failure>) -> InputError {
        match failure {
            Some(failure) => InputError::Refused(reason, failure),
            None => InputError::Other(reason),
        }
    }

    pub fn is_deferred(&self) -> bool {
        matches!(
            self,
            InputError::BlockedByApproval
                | InputError::UserTyping(_)
                | InputError::InitialPrompt
                | InputError::HarnessStarting
                | InputError::SessionStopped(_)
                | InputError::SessionClosing
        )
    }

    /// By its text too, which is all that another daemon's answer carries.
    pub fn is_target_working(&self) -> bool {
        self.to_string() == InputError::TargetWorking.to_string()
    }

    pub fn is_target_running_turn(&self) -> bool {
        self.is_target_working() || *self == InputError::BlockedByApproval
    }
}

impl fmt::Display for InputError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(match self {
            InputError::BlockedByApproval => "session input blocked by pending approval",
            InputError::TargetWorking => {
                "session input requires a prompt-ready session, got working"
            }
            InputError::TurnUseNotTyped => {
                "the target takes input only through its terminal, and attn never types a steer or an interrupt, since typed text reads as the user"
            }
            InputError::UserTyping(_) => {
                "session input waits because the user typed in the session moments ago"
            }
            InputError::LaneClosed => "the session's input lane is closed",
            InputError::SessionStopped(_) => {
                "the user stopped the session; attn's input waits for the user's next prompt"
            }
            InputError::SessionClosing => {
                "the session is compacting before it closes; attn's input waits until it has closed"
            }
            InputError::ClosingRefusesUserInput => {
                "not sent: the session is compacting and closes when that finishes"
            }
            InputError::InitialPrompt => {
                "session input blocked while the initial prompt is pending"
            }
            InputError::HarnessStarting => "session input waits for the harness to start",
            InputError::CallFailed(text)
            | InputError::Refused(text, _)
            | InputError::Other(text) => text,
        })?;
        match self {
            InputError::UserTyping(Some(after)) => {
                write!(to, " (retry in {})", duration_string(*after))
            }
            InputError::SessionStopped(Some(after)) => {
                let after = round(*after, Duration::from_secs(1));
                write!(to, ", or {} at most", duration_string(after))
            }
            _ => Ok(()),
        }
    }
}

impl std::error::Error for InputError {}

pub const QUIET_WINDOW: Duration = Duration::from_secs(30);

// Over 14x the 4,390 user records in the busiest sampled transcript across 23 days (2026-10-29).
pub const MAX_PLACED_DELIVERIES: usize = 65_536;

pub(crate) const TARGET_CHANGED: &str = "the input target changed before terminal delivery";

struct Begun {
    placing: Placing,
    standing: Standing,
}

/// How the session stood when it let a delivery through.
struct Standing {
    during_question: bool,
    steering: bool,
    epoch: u64,
    runs_started: u64,
    run_open: bool,
}

/// Ends the placement when it is dropped, unless it has ended or a placement on the same lane carries it on.
struct Placing {
    monitor: Option<Arc<Monitor>>,
    lane: u64,
}

impl Placing {
    fn end(&mut self, locked: &mut Locked<'_>) {
        self.monitor = None;
        locked.end_placing(self.lane);
    }
}

impl Drop for Placing {
    fn drop(&mut self) {
        if let Some(monitor) = self.monitor.take() {
            monitor.lock().end_placing(self.lane);
        }
    }
}

impl Monitor {
    pub async fn fence_input(self: &Arc<Self>) {
        self.await_submit(false).await.input.stopped = true;
    }

    pub async fn reset_input(self: &Arc<Self>) {
        let mut locked = self.await_submit(false).await;
        let fresh = locked.fresh_lane();
        let mut replaced = std::mem::replace(&mut locked.input, fresh);
        replaced.stopped = true;
        if replaced.placing {
            locked.replaced_inputs.push(replaced);
        }
    }

    /// The monitor's lock, once no text of attn's waits in the terminal for its Enter.
    pub(crate) async fn await_submit(self: &Arc<Self>, contended: bool) -> Locked<'_> {
        self.lane_when(
            |locked| locked.submitting_lane().map(|lane| lane.changed.clone()),
            contended.then_some(pausepoints::SESSION_INPUT_LANE_CONTENDED),
        )
        .await
    }

    /// The monitor's lock, once no placement is under way, on a replaced lane neither. The pause point
    /// is where a caller that must wait stops first.
    pub(crate) async fn await_placement(self: &Arc<Self>, waits: &'static str) -> Locked<'_> {
        let placing = |locked: &Locked<'_>| {
            let own = locked.input.placing.then_some(&locked.input);
            let lane = own.or_else(|| locked.replaced_inputs.first());
            lane.map(|lane| lane.changed.clone())
        };
        self.lane_when(placing, Some(waits)).await
    }

    async fn lane_when(
        self: &Arc<Self>,
        busy: impl Fn(&Locked<'_>) -> Option<Arc<Notify>>,
        mut waits: Option<&'static str>,
    ) -> Locked<'_> {
        loop {
            let changed = {
                let locked = self.lock();
                match busy(&locked) {
                    Some(changed) => changed,
                    None => return locked,
                }
            };
            if let Some(point) = waits.take() {
                pausepoint::at(point).await;
            }
            let mut notified = std::pin::pin!(changed.notified());
            notified.as_mut().enable();
            let still_busy = busy(&self.lock());
            if still_busy.is_some_and(|now| Arc::ptr_eq(&now, &changed)) {
                notified.await;
            }
        }
    }

    pub async fn place(self: &Arc<Self>, ctx: &CancelCtx, delivery: Delivery) -> Attempt {
        let says_nothing = delivery.text.trim().is_empty() && delivery.pictures.is_empty();
        if delivery.id.to_string().is_empty() || says_nothing != delivery.compact {
            return Attempt::failed(InputError::other(
                "session input needs an attempt id, and text or a picture unless it is a compact",
            ));
        }
        let (ctx, cancel) = ctx.with_cancel();
        let (attempt, credited) = {
            let mut placed = std::pin::pin!(self.place_in_turn(&ctx, &delivery));
            tokio::select! {
                biased;
                () = self.registry.host.life().done().cancelled() => {
                    cancel.cancel();
                    placed.await
                }
                placed = &mut placed => placed,
            }
        };
        if let Some(run) = credited {
            self.lock().arm_auto_settle_for_user_input(run);
        }
        if attempt.stage == Stage::Placed && !delivery.origin.user {
            self.notification_placed(delivery.carries_capture()).await;
        }
        attempt
    }

    async fn notification_placed(self: &Arc<Self>, capture: bool) {
        let view = {
            let mut locked = self.lock();
            let working = locked.state.state == SessionState::Working;
            if !working && !capture {
                return;
            }
            if working {
                locked.sync_auto_settle();
            }
            locked.view()
        };
        self.publish(view).await;
    }

    async fn place_in_turn(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        delivery: &Delivery,
    ) -> (Attempt, Option<RunRef>) {
        let (steer, begun) = {
            let mut locked = self
                .await_placement(pausepoints::INPUT_PLACEMENT_AWAITED)
                .await;
            let steer = locked.overtime_steer(delivery);
            let begun = locked.begin_placing(steer.as_ref().unwrap_or(delivery));
            (steer, begun)
        };
        let mut held = None;
        let first = steer.as_ref().unwrap_or(delivery);
        let refused = match begun {
            Err(attempt) => (*attempt, None),
            Ok(begun) => self.carry_out(ctx, first, begun, &mut held).await,
        };
        if steer.is_none() || !refused.0.harness_refused_turn_use {
            return refused;
        }
        let begun = self.begin_after_refusal(delivery, held).await;
        match begun {
            Err(attempt) => (*attempt, None),
            Ok(begun) => self.carry_out(ctx, delivery, begun, &mut None).await,
        }
    }

    /// Begins the delivery on the lane where its steer was refused, before another placement can.
    async fn begin_after_refusal(
        self: &Arc<Self>,
        delivery: &Delivery,
        held: Option<Placing>,
    ) -> Result<Begun, Box<Attempt>> {
        if let Some(mut held) = held {
            let begun = {
                let mut locked = self.lock();
                let same = locked.input.id == held.lane;
                same.then(|| locked.begin_placing(delivery))
            };
            if let Some(begun) = begun {
                if begun.is_ok() {
                    held.monitor = None;
                }
                return begun;
            }
        }
        let mut locked = self
            .await_placement(pausepoints::INPUT_PLACEMENT_AWAITED)
            .await;
        locked.begin_placing(delivery)
    }

    /// Leaves the placement held when the harness refused how the delivery would use the running turn.
    async fn carry_out(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        delivery: &Delivery,
        mut begun: Begun,
        held: &mut Option<Placing>,
    ) -> (Attempt, Option<RunRef>) {
        let lane = begun.placing.lane;
        let over_conversation = self
            .place_over_conversation(ctx, delivery, &mut begun)
            .await;
        let attempt = match over_conversation {
            Some(attempt) => attempt,
            None => {
                let during_question = begun.standing.during_question;
                let refused = self.lock().refuse_typing(delivery, during_question);
                match refused {
                    Some(attempt) => attempt,
                    None => self.place_pty(ctx, delivery, lane).await,
                }
            }
        };
        if attempt.harness_refused_turn_use {
            *held = Some(begun.placing);
            return (attempt, None);
        }
        let credited = {
            let mut locked = self.lock();
            let credited = match attempt.stage {
                Stage::Placed => locked.record_placed(delivery, &attempt, &begun),
                _ => None,
            };
            begun.placing.end(&mut locked);
            credited
        };
        (attempt, credited)
    }

    async fn place_over_conversation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        delivery: &Delivery,
        begun: &mut Begun,
    ) -> Option<Attempt> {
        let facts = self.session_facts().await;
        let input = {
            let locked = self.lock();
            if locked.input.id != begun.placing.lane {
                return Some(Attempt::deferred(InputError::LaneClosed));
            }
            begun.standing = match locked.lets_through(delivery) {
                Ok(standing) => standing,
                Err(attempt) => return Some(*attempt),
            };
            let asked_in_turn = locked.input.question_in_turn;
            delivery.input(begun.standing.during_question, asked_in_turn)
        };
        pausepoint::at(pausepoints::SESSION_INPUT_DELIVERING).await;
        let conversation = self.registry.host.conversation(&facts);
        let custody = match delivery.compact {
            true => conversation.compact(ctx, input).await,
            false => conversation.deliver(ctx, input).await,
        };
        pausepoint::at(pausepoints::SESSION_INPUT_HANDED).await;
        Some(match custody.outcome {
            Outcome::NotMine => return None,
            Outcome::Stopped if delivery.origin.user => return None,
            Outcome::Stopped => {
                let now = self.registry.host.clock().now();
                let until = custody.at.map(|at| at + STOP_HOLD);
                let left = until.and_then(|until| until.duration_since(now).ok());
                Attempt::deferred(InputError::SessionStopped(Some(left.unwrap_or_default())))
            }
            Outcome::Rejected => Attempt {
                harness_refused_turn_use: delivery.turn != TurnUse::Queue,
                ..Attempt::failed(InputError::of_chat(custody.reason, custody.failure))
            },
            Outcome::Deferred => Attempt {
                uncertain: custody.uncertain,
                ..Attempt::deferred(InputError::of_chat(custody.reason, custody.failure))
            },
            Outcome::Taken | Outcome::Held => {
                let held = custody.outcome == Outcome::Held;
                Attempt {
                    stage: Stage::Placed,
                    at: custody.at,
                    held,
                    taken_as: peer_turn(custody.took_as),
                    steered: held,
                    ..Attempt::default()
                }
            }
        })
    }

    /// Whether the user typed the prompt that the harness reports.
    pub async fn observe_prompt_submitted(self: &Arc<Self>, at: Option<SystemTime>) -> bool {
        let (typed, credited, recomputed) = {
            let mut locked = self.lock();
            let started = std::mem::take(&mut locked.awaiting_harness);
            let cleared_trust = started && {
                locked.folder_trust_read = None;
                locked
                    .evidence
                    .last_harness_event
                    .take_if(|e| e.claim == attn_harness::sessionstate::Claim::FolderTrust)
                    .is_some()
            };
            let typed = std::mem::take(&mut locked.input.user_submit);
            locked.ensure_run();
            let claimed = std::mem::take(&mut locked.input.credit_next_run);
            if claimed || typed {
                locked.credit_run();
            }
            if let Some(run) = &mut locked.input.run {
                run.prompted = true;
            }
            let cleared = locked.evidence.standing_verdict.take().is_some();
            let marked = at > locked.last_model_request_at;
            if marked {
                locked.last_model_request_at = at;
            }
            locked.run_prompted();
            locked.held_capture_answered_by_next_prompt();
            let recomputed = if cleared || cleared_trust {
                let now = locked.wall();
                Some(locked.recompute(now, marked || started))
            } else if marked || started {
                Some(Recomputed::view(locked.view()))
            } else {
                None
            };
            (typed, locked.input.current_user_run(), recomputed)
        };
        if let Some(recomputed) = recomputed {
            self.finish_recompute(recomputed).await;
        }
        if let Some(run) = credited {
            self.lock().arm_auto_settle_for_user_input(run);
        }
        typed
    }

    pub fn reopen_input(self: &Arc<Self>) {
        self.lock().input.closing = false;
    }

    pub fn latest_run(self: &Arc<Self>) -> u64 {
        self.lock().input.epoch
    }

    pub async fn report_step(self: &Arc<Self>, at: SystemTime) -> bool {
        let view = {
            let mut locked = self.lock();
            locked.last_step_at = Some(at);
            locked.view()
        };
        self.publish(view).await
    }

    pub async fn mark_model_request_started(self: &Arc<Self>, at: Option<SystemTime>) -> bool {
        let view = {
            let mut locked = self.lock();
            if at <= locked.last_model_request_at {
                return false;
            }
            locked.last_model_request_at = at;
            locked.view()
        };
        self.publish(view).await
    }
}

impl Locked<'_> {
    pub(crate) fn fresh_lane(&mut self) -> Lane {
        self.lanes += 1;
        let phase = self.state.state.clone();
        let working = phase == SessionState::Working;
        Lane {
            id: self.lanes,
            run: working.then(|| RunState::new(1, self.wall())),
            epoch: u64::from(working),
            phase,
            stopped: self.monitor.registry.closed.load(Ordering::SeqCst),
            ..Lane::default()
        }
    }

    /// The lane that a placement began on, which a reset may have replaced since.
    pub(crate) fn lane(&mut self, id: u64) -> &mut Lane {
        let replaced = self.replaced_inputs.iter().position(|lane| lane.id == id);
        match replaced {
            Some(i) => &mut self.replaced_inputs[i],
            None => &mut self.input,
        }
    }

    fn submitting_lane(&self) -> Option<&Lane> {
        let mut lanes = std::iter::once(&self.input).chain(&self.replaced_inputs);
        lanes.find(|lane| lane.submitting)
    }

    fn end_placing(&mut self, id: u64) {
        let lane = self.lane(id);
        if lane.id != id {
            return;
        }
        lane.placing = false;
        lane.submitting = false;
        lane.changed.notify_waiters();
        self.replaced_inputs.retain(|lane| lane.id != id);
    }

    pub(crate) fn set_submitting(&mut self, id: u64) {
        self.lane(id).submitting = true;
    }

    fn overtime_steer(&self, delivery: &Delivery) -> Option<Delivery> {
        let waits_for_turn_end = delivery.turn == TurnUse::Queue
            && !delivery.after_turn
            && !delivery.compact
            && !prompt_ready(&self.state.state, &self.reason);
        (waits_for_turn_end && self.runs.overtime.began()).then(|| Delivery {
            turn: TurnUse::Steer,
            placement: Placement::WhenWorkingOrPromptReady,
            ..delivery.clone()
        })
    }

    fn begin_placing(&mut self, delivery: &Delivery) -> Result<Begun, Box<Attempt>> {
        let id = delivery.id.to_string();
        if let Some(placed) = self.input.placed.get(&id) {
            return Err(Box::new(placed.clone()));
        }
        let standing = self.lets_through(delivery)?;
        let placed = self.input.placed.len();
        if placed >= MAX_PLACED_DELIVERIES {
            return Err(Box::new(Attempt::failed(InputError::Other(format!(
                "session {}: max_placed_deliveries={MAX_PLACED_DELIVERIES}, asked for {}; reload the agent to reset its input lane",
                self.session,
                placed + 1
            )))));
        }
        self.input.placing = true;
        Ok(Begun {
            placing: Placing {
                monitor: Some(self.monitor.clone()),
                lane: self.input.id,
            },
            standing,
        })
    }

    /// Asked again after each wait before the delivery is handed over.
    fn lets_through(&self, delivery: &Delivery) -> Result<Standing, Box<Attempt>> {
        let deferred = |err| Err(Box::new(Attempt::deferred(err)));
        let failed = |err| Err(Box::new(Attempt::failed(err)));
        if self.input.stopped {
            return deferred(InputError::LaneClosed);
        }
        if self.input.closing && delivery.origin.user {
            return failed(InputError::ClosingRefusesUserInput);
        }
        if self.input.closing {
            return deferred(InputError::SessionClosing);
        }
        if !delivery.bypass_initial_gate && self.evidence.initial_prompt_owed {
            return deferred(InputError::InitialPrompt);
        }
        let allowed = allowed_for_phase(delivery.placement, &self.state.state, &self.reason);
        let during_question = allowed == Err(InputError::BlockedByApproval)
            && phase_allows(delivery.placement, &SessionState::Working);
        if let Err(err) = allowed
            && !during_question
        {
            return deferred(err);
        }
        if !self.delivery_target_matches(delivery) {
            return failed(InputError::other(
                "the input's driver run or native conversation has ended",
            ));
        }
        Ok(Standing {
            during_question,
            steering: self.input.run.is_some() || during_question,
            epoch: self.input.epoch,
            runs_started: self.runs.started,
            run_open: self.runs.open.is_some(),
        })
    }

    /// Why attn may not type the delivery, which the harness does not take over its conversation.
    fn refuse_typing(&self, delivery: &Delivery, during_question: bool) -> Option<Attempt> {
        let typed_as_the_users = match delivery.turn {
            TurnUse::Queue => true,
            TurnUse::Steer => delivery.voice == Voice::User,
            TurnUse::Interrupt => false,
        };
        if during_question {
            return Some(Attempt::deferred(InputError::BlockedByApproval));
        }
        if !typed_as_the_users {
            return Some(Attempt {
                harness_refused_turn_use: true,
                ..Attempt::failed(InputError::TurnUseNotTyped)
            });
        }
        let refused = match delivery.compact {
            true => "the session has no link that compacts its conversation",
            false if !self.delivery_target_matches(delivery) => TARGET_CHANGED,
            false => return None,
        };
        Some(Attempt::failed(InputError::other(refused)))
    }

    fn record_placed(
        &mut self,
        delivery: &Delivery,
        attempt: &Attempt,
        begun: &Begun,
    ) -> Option<RunRef> {
        let (id, standing) = (begun.placing.lane, &begun.standing);
        let lane = self.lane(id);
        lane.placed.insert(delivery.id.to_string(), attempt.clone());
        if delivery.compact && delivery.origin.source == COMPACTING_CLOSE {
            lane.closing = true;
        }
        if delivery.origin.user {
            let now = self.wall();
            self.run_heard_user(now);
        }
        if standing.steering {
            self.run_steered();
        }
        if delivery.carries_capture() {
            if attempt.held {
                self.runs.capture_next_prompt = true;
            } else {
                let next = u64::from(!standing.run_open);
                self.capture_answered_by(standing.runs_started + next);
            }
        }
        let credited = self.took(delivery, begun);
        if !standing.steering && !attempt.steered {
            let lane = self.lane(id);
            let started = lane.epoch != standing.epoch;
            if !delivery.origin.user {
                let notification = delivery.notification();
                match &mut lane.run {
                    _ if !started => lane.notify_next_run = notification,
                    Some(run) => run.notification = notification,
                    None => {}
                }
            }
            if started {
                self.run_started_during_placement();
            }
        }
        credited
    }

    pub(crate) fn delivery_target_matches(&self, delivery: &Delivery) -> bool {
        let native = match self.conversation.is_empty() {
            true => &self.conversation_input.observation.native_id,
            false => &self.conversation,
        };
        let conversation = &delivery.expected_conversation;
        delivery.expected_driver_run.is_empty()
            || self.run_record.id == delivery.expected_driver_run
                && (conversation.is_empty() || native == conversation)
    }

    fn took(&mut self, delivery: &Delivery, begun: &Begun) -> Option<RunRef> {
        if !delivery.user_awaits_reply() {
            return None;
        }
        self.title_from(delivery);
        let now = self.wall();
        let lane = self.lane(begun.placing.lane);
        if let Some(run) = &mut lane.run {
            run.credited = true;
            lane.last_user_run_at = Some(now);
            let reference = run.reference;
            self.credit_open_run();
            return Some(reference);
        }
        if lane.epoch == begun.standing.epoch {
            lane.credit_next_run = true;
        }
        None
    }

    fn title_from(&self, delivery: &Delivery) {
        let (monitor, text) = (self.monitor.clone(), delivery.text.clone());
        let life = self.host().life();
        life.go("maybeGenerateSessionTitleFromPrompt", async move {
            monitor.title_from_prompt(&text, true).await;
        });
    }

    fn ensure_run(&mut self) {
        if self.input.run.is_some() {
            return;
        }
        let now = self.wall();
        let lane = &mut self.input;
        lane.epoch += 1;
        lane.run = Some(RunState {
            notification: std::mem::take(&mut lane.notify_next_run),
            launch: std::mem::take(&mut lane.launch_next_run),
            ..RunState::new(lane.epoch, now)
        });
        lane.stopped_after_notification = false;
        if std::mem::take(&mut lane.credit_next_run) {
            self.credit_run();
        }
    }

    fn credit_run(&mut self) {
        let now = self.wall();
        if let Some(run) = &mut self.input.run {
            run.credited = true;
            self.input.last_user_run_at = Some(now);
            self.credit_open_run();
        }
    }

    fn credit_open_run(&mut self) {
        if let Some(open) = &mut self.runs.open {
            open.credited = true;
        }
    }

    pub(crate) fn launch_prompt_taken(&mut self) {
        match &mut self.input.run {
            Some(run) => run.launch = true,
            None => self.input.launch_next_run = true,
        }
    }

    pub(crate) fn observe_phase(&mut self) {
        let phase = self.state.state.clone();
        let infers_starts = self.policy.signals.turn_starts != TurnStarts::Reported;
        let lane = &mut self.input;
        let previous = std::mem::replace(&mut lane.phase, phase);
        let was_working = previous == SessionState::Working;
        lane.question_in_turn =
            lane.phase == SessionState::PendingApproval && (was_working || lane.question_in_turn);
        if lane.phase == SessionState::Working {
            if previous == SessionState::PendingApproval {
                lane.user_submit = false;
            }
            self.ensure_run();
            return;
        }
        if was_working && infers_starts {
            lane.user_submit = false;
        }
        if let Some(run) = lane.run.take() {
            lane.stopped_after_notification = run.started_by_notification();
        }
    }
}

impl Lane {
    pub(crate) fn in_notification_run(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(RunState::started_by_notification)
    }

    pub(crate) fn notification_keeps_turn(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.notification.keep_turn)
    }

    pub(crate) fn run_started_after(&self, at: Option<SystemTime>) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| Some(run.started_at) > at)
    }

    pub(crate) fn stop_follows_notification(&self) -> bool {
        match &self.run {
            Some(run) => run.started_by_notification(),
            None => self.stopped_after_notification,
        }
    }

    pub(crate) fn current_user_run(&self) -> Option<RunRef> {
        let run = self.run.as_ref().filter(|run| run.credited);
        run.map(|run| run.reference)
    }

    pub(crate) fn clear_unstarted_user_submit(&mut self) {
        if self.run.is_none() {
            self.user_submit = false;
        }
    }
}

pub fn prompt_ready(state: &SessionState, reason: &str) -> bool {
    settled_state(state)
        || *state == SessionState::Working && reason == Reason::BackgroundParked.to_string()
}

pub(crate) fn allowed_for_phase(
    placement: Placement,
    state: &SessionState,
    reason: &str,
) -> Result<(), InputError> {
    if *state == SessionState::PendingApproval {
        return Err(InputError::BlockedByApproval);
    }
    let working = *state == SessionState::Working;
    let ready = prompt_ready(state, reason);
    match placement {
        Placement::WhenPromptReady if !ready && working => Err(InputError::TargetWorking),
        Placement::WhenPromptReady if !ready => Err(InputError::Other(format!(
            "session input requires a prompt-ready session, got {state}"
        ))),
        Placement::WhenWorkingOrPromptReady if !ready && !working => Err(InputError::Other(
            format!("session input requires a working or prompt-ready session, got {state}"),
        )),
        _ => Ok(()),
    }
}

pub fn phase_allows(placement: Placement, state: &SessionState) -> bool {
    allowed_for_phase(placement, state, "").is_ok()
}
