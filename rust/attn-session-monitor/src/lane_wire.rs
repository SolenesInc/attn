use std::time::Duration;

use attn_harness::chatlog::Failure;
use attn_harness::harness::{TurnUse, Voice};
use attn_protocol::{Command, PeerTurn, SessionPlaceMessage, SessionPlaceResult};
use attn_rt::golang::{parse_rfc3339, rfc3339_nano};

use crate::lane::{Attempt, AttemptID, Delivery, InputError, InputOrigin, Placement, Stage};

const ORIGIN_MAINTENANCE: &str = "maintenance";
const ORIGIN_USER_CONVERSATION: &str = "user_conversation";
const TURN_STEER: &str = "steer";
const TURN_INTERRUPT: &str = "interrupt";

impl Placement {
    fn name(self) -> &'static str {
        match self {
            Placement::WhenPromptReady => "prompt_ready",
            Placement::WhenWorkingOrPromptReady => "working_or_prompt_ready",
            Placement::AtTurnBoundary => "turn_boundary",
        }
    }

    fn read(name: &str) -> Placement {
        let others = [
            Placement::WhenWorkingOrPromptReady,
            Placement::AtTurnBoundary,
        ];
        let named = others
            .into_iter()
            .find(|placement| placement.name() == name);
        named.unwrap_or_default()
    }
}

impl Stage {
    fn name(self) -> &'static str {
        match self {
            Stage::Deferred => "deferred",
            Stage::Placed => "placed",
            Stage::Failed => "failed",
        }
    }

    fn read(name: &str) -> Stage {
        let others = [Stage::Placed, Stage::Failed];
        let named = others.into_iter().find(|stage| stage.name() == name);
        named.unwrap_or_default()
    }
}

fn unless_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

impl Delivery {
    pub fn message(&self, session: &str) -> SessionPlaceMessage {
        let origin = match self.origin.user {
            true => ORIGIN_USER_CONVERSATION,
            false => ORIGIN_MAINTENANCE,
        };
        let users_words = self.voice == Voice::User && !self.origin.user;
        SessionPlaceMessage {
            cmd: SessionPlaceMessage::CMD.into(),
            session_id: session.into(),
            delivery_id: self.id.to_string(),
            text: self.text.clone(),
            pictures: (!self.pictures.is_empty()).then(|| self.pictures.clone()),
            phase: self.placement.name().into(),
            origin: origin.into(),
            source: Some(self.origin.source.clone()),
            bypass_initial_gate: Some(self.bypass_initial_gate),
            allow_user_composer: Some(self.allow_user_composer),
            compact: Some(self.compact),
            after_turn: Some(self.after_turn),
            place: self.place,
            restore_files: self.restore_files.then_some(true),
            send_anyway: self.send_anyway.then_some(true),
            note: unless_empty(&self.note),
            ring: self.ring.clone(),
            from: self.from.clone(),
            bot_instructions: self.bot_instructions,
            ask: unless_empty(&self.ask),
            shown: unless_empty(&self.shown),
            comes_back: self.comes_back.then_some(true),
            user_words: users_words.then_some(true),
            turn: peer_turn(self.turn),
            expected_driver_run: unless_empty(&self.expected_driver_run),
            expected_conversation: unless_empty(&self.expected_conversation),
        }
    }

    pub fn from_message(msg: SessionPlaceMessage) -> Delivery {
        let (domain, key) = msg
            .delivery_id
            .split_once('/')
            .unwrap_or((&msg.delivery_id, ""));
        let user = msg.origin == ORIGIN_USER_CONVERSATION;
        let voice = match user || msg.user_words.unwrap_or_default() {
            true => Voice::User,
            false => Voice::Attn,
        };
        Delivery {
            voice,
            turn: turn_use(msg.turn.as_deref()),
            id: AttemptID::new(domain, key),
            text: msg.text,
            pictures: msg.pictures.unwrap_or_default(),
            placement: Placement::read(&msg.phase),
            origin: InputOrigin {
                user,
                source: msg.source.unwrap_or_default(),
            },
            bypass_initial_gate: msg.bypass_initial_gate.unwrap_or_default(),
            allow_user_composer: msg.allow_user_composer.unwrap_or_default(),
            compact: msg.compact.unwrap_or_default(),
            after_turn: msg.after_turn.unwrap_or_default(),
            place: msg.place,
            restore_files: msg.restore_files.unwrap_or_default(),
            send_anyway: msg.send_anyway.unwrap_or_default(),
            note: msg.note.unwrap_or_default(),
            ring: msg.ring,
            from: msg.from,
            bot_instructions: msg.bot_instructions,
            ask: msg.ask.unwrap_or_default(),
            shown: msg.shown.unwrap_or_default(),
            comes_back: msg.comes_back.unwrap_or_default(),
            expected_driver_run: msg.expected_driver_run.unwrap_or_default(),
            expected_conversation: msg.expected_conversation.unwrap_or_default(),
        }
    }
}

impl InputError {
    fn kind(&self) -> Option<&'static str> {
        Some(match self {
            InputError::LaneClosed => "lane_closed",
            InputError::BlockedByApproval => "blocked_by_approval",
            InputError::UserTyping(_) => "user_typing",
            InputError::InitialPrompt => "initial_prompt",
            InputError::HarnessStarting => "harness_starting",
            InputError::SessionStopped(_) => "session_stopped",
            InputError::SessionClosing => "session_closing",
            _ => return None,
        })
    }

    fn read(kind: &str, text: &str, retry_after: Option<Duration>) -> InputError {
        match kind {
            "lane_closed" => InputError::LaneClosed,
            "blocked_by_approval" => InputError::BlockedByApproval,
            "user_typing" => InputError::UserTyping(retry_after),
            "initial_prompt" => InputError::InitialPrompt,
            "harness_starting" => InputError::HarnessStarting,
            "session_stopped" => InputError::SessionStopped(retry_after),
            "session_closing" => InputError::SessionClosing,
            _ => InputError::other(text),
        }
    }
}

impl Attempt {
    pub fn result(&self) -> SessionPlaceResult {
        let err = self.err.as_ref();
        let retry_after = err.and_then(InputError::retry_delay);
        let whole_millis = |after: Duration| after.as_nanos().div_ceil(1_000_000);
        SessionPlaceResult {
            stage: self.stage.name().into(),
            uncertain: self.uncertain.then_some(true),
            at: self.at.map(rfc3339_nano),
            held: self.held.then_some(true),
            taken_as: self.taken_as.clone(),
            error: err.map(InputError::to_string),
            error_kind: err.and_then(InputError::kind).map(Into::into),
            failure: err.and_then(InputError::failure).map(Failure::wire),
            retry_after_ms: retry_after
                .map(|after| i64::try_from(whole_millis(after)).unwrap_or(i64::MAX)),
        }
    }

    pub fn from_result(result: SessionPlaceResult) -> Attempt {
        let retry_after = result.retry_after_ms.map(|ms| ms.max(0).unsigned_abs());
        let kind = result.error_kind.unwrap_or_default();
        let failure = result.failure.map(Failure::of_wire);
        let read = |text: String| match failure {
            Some(failure) => InputError::Refused(text, failure),
            None => InputError::read(&kind, &text, retry_after.map(Duration::from_millis)),
        };
        Attempt {
            stage: Stage::read(&result.stage),
            held: result.held.unwrap_or_default(),
            taken_as: result.taken_as,
            uncertain: result.uncertain.unwrap_or_default(),
            at: result.at.and_then(|at| parse_rfc3339(&at)),
            err: result.error.map(read),
            ..Attempt::default()
        }
    }
}

pub fn peer_turn(turn: TurnUse) -> Option<PeerTurn> {
    match turn {
        TurnUse::Queue => None,
        TurnUse::Steer => Some(TURN_STEER.into()),
        TurnUse::Interrupt => Some(TURN_INTERRUPT.into()),
    }
}

pub fn turn_use(turn: Option<&str>) -> TurnUse {
    match turn {
        Some(TURN_STEER) => TurnUse::Steer,
        Some(TURN_INTERRUPT) => TurnUse::Interrupt,
        _ => TurnUse::Queue,
    }
}
