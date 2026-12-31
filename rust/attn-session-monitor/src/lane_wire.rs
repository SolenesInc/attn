use std::time::Duration;

use attn_harness::chatlog::Failure;
use attn_harness::harness::{TurnUse, Voice};
use attn_protocol::{
    Command, PeerTurn, SessionID, SessionPlaceErrorKind, SessionPlaceMessage, SessionPlaceOrigin,
    SessionPlacePhase, SessionPlaceResult, SessionPlaceStage,
};
use attn_rt::golang::{parse_rfc3339, rfc3339_nano};

use crate::lane::{Attempt, AttemptID, Delivery, InputError, InputOrigin, Placement, Stage};

impl Placement {
    fn wire(self) -> SessionPlacePhase {
        match self {
            Placement::WhenPromptReady => SessionPlacePhase::PromptReady,
            Placement::WhenWorkingOrPromptReady => SessionPlacePhase::WorkingOrPromptReady,
            Placement::AtTurnBoundary => SessionPlacePhase::TurnBoundary,
        }
    }

    fn from_wire(phase: &SessionPlacePhase) -> Placement {
        match phase {
            SessionPlacePhase::WorkingOrPromptReady => Placement::WhenWorkingOrPromptReady,
            SessionPlacePhase::TurnBoundary => Placement::AtTurnBoundary,
            _ => Placement::default(),
        }
    }
}

impl Stage {
    fn wire(self) -> SessionPlaceStage {
        match self {
            Stage::Deferred => SessionPlaceStage::Deferred,
            Stage::Placed => SessionPlaceStage::Placed,
            Stage::Failed => SessionPlaceStage::Failed,
        }
    }

    fn from_wire(stage: &SessionPlaceStage) -> Stage {
        match stage {
            SessionPlaceStage::Placed => Stage::Placed,
            SessionPlaceStage::Failed => Stage::Failed,
            _ => Stage::default(),
        }
    }
}

fn unless_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

impl Delivery {
    pub fn message(&self, session: &str) -> SessionPlaceMessage {
        let origin = match self.origin.user {
            true => SessionPlaceOrigin::UserConversation,
            false => SessionPlaceOrigin::Maintenance,
        };
        let users_words = self.voice == Voice::User && !self.origin.user;
        SessionPlaceMessage {
            cmd: SessionPlaceMessage::CMD.into(),
            session_id: SessionID::new(session),
            delivery_id: self.id.to_string(),
            text: self.text.clone(),
            pictures: (!self.pictures.is_empty()).then(|| self.pictures.clone()),
            phase: self.placement.wire(),
            origin,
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
        let user = msg.origin == SessionPlaceOrigin::UserConversation;
        let voice = match user || msg.user_words.unwrap_or_default() {
            true => Voice::User,
            false => Voice::Attn,
        };
        Delivery {
            voice,
            turn: turn_use(msg.turn.as_ref()),
            id: AttemptID::new(domain, key),
            text: msg.text,
            pictures: msg.pictures.unwrap_or_default(),
            placement: Placement::from_wire(&msg.phase),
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
    fn kind(&self) -> Option<SessionPlaceErrorKind> {
        Some(match self {
            InputError::LaneClosed => SessionPlaceErrorKind::LaneClosed,
            InputError::BlockedByApproval => SessionPlaceErrorKind::BlockedByApproval,
            InputError::UserTyping(_) => SessionPlaceErrorKind::UserTyping,
            InputError::InitialPrompt => SessionPlaceErrorKind::InitialPrompt,
            InputError::HarnessStarting => SessionPlaceErrorKind::HarnessStarting,
            InputError::SessionStopped(_) => SessionPlaceErrorKind::SessionStopped,
            InputError::SessionClosing => SessionPlaceErrorKind::SessionClosing,
            _ => return None,
        })
    }

    fn read(
        kind: Option<&SessionPlaceErrorKind>,
        text: &str,
        retry_after: Option<Duration>,
    ) -> InputError {
        match kind {
            Some(SessionPlaceErrorKind::LaneClosed) => InputError::LaneClosed,
            Some(SessionPlaceErrorKind::BlockedByApproval) => InputError::BlockedByApproval,
            Some(SessionPlaceErrorKind::UserTyping) => InputError::UserTyping(retry_after),
            Some(SessionPlaceErrorKind::InitialPrompt) => InputError::InitialPrompt,
            Some(SessionPlaceErrorKind::HarnessStarting) => InputError::HarnessStarting,
            Some(SessionPlaceErrorKind::SessionStopped) => InputError::SessionStopped(retry_after),
            Some(SessionPlaceErrorKind::SessionClosing) => InputError::SessionClosing,
            Some(SessionPlaceErrorKind::Unrecognized(_)) | None => InputError::other(text),
        }
    }
}

impl Attempt {
    pub fn result(&self) -> SessionPlaceResult {
        let err = self.err.as_ref();
        let retry_after = err.and_then(InputError::retry_delay);
        let whole_millis = |after: Duration| after.as_nanos().div_ceil(1_000_000);
        SessionPlaceResult {
            stage: self.stage.wire(),
            uncertain: self.uncertain.then_some(true),
            at: self.at.map(rfc3339_nano),
            held: self.held.then_some(true),
            taken_as: self.taken_as.clone(),
            error: err.map(InputError::to_string),
            error_kind: err.and_then(InputError::kind),
            failure: err.and_then(InputError::failure).map(Failure::wire),
            retry_after_ms: retry_after
                .map(|after| i64::try_from(whole_millis(after)).unwrap_or(i64::MAX)),
        }
    }

    pub fn from_result(result: SessionPlaceResult) -> Attempt {
        let retry_after = result.retry_after_ms.map(|ms| ms.max(0).unsigned_abs());
        let kind = result.error_kind;
        let failure = result.failure.map(Failure::of_wire);
        let read = |text: String| match failure {
            Some(failure) => InputError::Refused(text, failure),
            None => InputError::read(kind.as_ref(), &text, retry_after.map(Duration::from_millis)),
        };
        Attempt {
            stage: Stage::from_wire(&result.stage),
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
        TurnUse::Steer => Some(PeerTurn::Steer),
        TurnUse::Interrupt => Some(PeerTurn::Interrupt),
    }
}

pub fn turn_use(turn: Option<&PeerTurn>) -> TurnUse {
    match turn {
        Some(PeerTurn::Steer) => TurnUse::Steer,
        Some(PeerTurn::Interrupt) => TurnUse::Interrupt,
        _ => TurnUse::Queue,
    }
}
