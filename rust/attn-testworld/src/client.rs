use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

use attn_protocol::{
    CommandRefusal, DelegateAssignment, DelegateMessage, DelegateResult, DelegateStatusMessage,
    DelegationOperation, HookCompactionMessage, HookNotificationMessage, HookTurn,
    InjectTestSessionMessage, InjectTestStartedConversationMessage, QueryMessage,
    QuickCaptureSendMessage, Response, RunCommandMessage, SenderPairMessage, SenderPairingRequest,
    Session, SessionKind, SessionListMessage, SessionListResult, SetSessionResumeIDMessage,
    StateMessage, StopMessage, TerminalID, UnregisterMessage,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Deserializer, Value};
use uuid::Uuid;

use crate::agents::Transcript;
use crate::door::send_line;

/// The CLI's end of the daemon's socket. Each request has a connection of its own: the daemon reads one JSON value from it
/// and may answer and close before it has read a newline sent apart from the value.
pub struct Client {
    pub(crate) socket: PathBuf,
}

impl Client {
    fn send(&self, message: &impl Serialize) -> Response {
        let answer = self.answer(message);
        assert!(
            answer.ok,
            "{} was refused: {:?}",
            serde_json::to_string(message).unwrap(),
            answer.error
        );
        answer
    }

    /// The daemon's whole answer, which can be an error.
    pub fn answer(&self, message: &impl Serialize) -> Response {
        self.ended(message).expect("an answer").unwrap()
    }

    fn ended(&self, message: &impl Serialize) -> Option<serde_json::Result<Response>> {
        let conn = UnixStream::connect(&self.socket).unwrap();
        let request = serde_json::to_string(message).unwrap();
        send_line(&conn, &request).unwrap();
        let mut answers = Deserializer::from_reader(BufReader::new(conn)).into_iter::<Response>();
        answers.next()
    }

    pub fn update_state(&self, terminal: &str, state: &str) {
        self.send(&StateMessage {
            id: TerminalID::new(terminal),
            state: state.into(),
            ..StateMessage::new()
        });
    }

    /// The agent in the terminal says that its turn ended.
    pub fn end_turn(&self, terminal: &str) {
        self.send(&StopMessage {
            id: TerminalID::new(terminal),
            ..StopMessage::new()
        });
    }

    /// The agent in the terminal asks the user to approve what the detail says.
    pub fn ask_approval(&self, terminal: &str, detail: &str) {
        self.send(&HookNotificationMessage {
            id: TerminalID::new(terminal),
            turn: HookTurn::Approval,
            detail: Some(detail.into()),
            ..HookNotificationMessage::new()
        });
    }

    pub fn record_compaction(&self, terminal: &str, active: bool, trigger: &str) {
        self.send(&HookCompactionMessage {
            id: TerminalID::new(terminal),
            active,
            trigger: (!trigger.is_empty()).then(|| trigger.into()),
            ..HookCompactionMessage::new()
        });
    }

    pub fn observe_agent_conversation(&self, terminal: &str, transcript: &Transcript) {
        self.send(&SetSessionResumeIDMessage {
            id: TerminalID::new(terminal),
            resume_session_id: transcript.conversation.clone(),
            transcript_path: Some(transcript.path.clone().into()),
            ..SetSessionResumeIDMessage::new()
        });
    }

    pub fn query(&self) -> Vec<Session> {
        self.send(&QueryMessage::new()).sessions.unwrap_or_default()
    }

    pub fn session_list(&self, message: &SessionListMessage) -> SessionListResult {
        self.send(message).session_list_result.unwrap()
    }

    pub fn try_session_list(&self, message: &SessionListMessage) -> Response {
        self.answer(message)
    }

    /// Runs a command of the CLI as the person, such as `module install`.
    pub fn run<T: DeserializeOwned>(&self, command: &str, args: Value) -> T {
        self.run_from(None, command, args)
    }

    /// Runs a command of the CLI as the person in the named profile (`--profile`).
    pub fn run_in_profile<T: DeserializeOwned>(
        &self,
        profile: &str,
        command: &str,
        args: Value,
    ) -> T {
        let answer = self.send(&RunCommandMessage {
            profile_id: Some(attn_protocol::ProfileRef::new(profile)),
            command: command.into(),
            args: Some(serde_json::from_value(args).unwrap()),
            ..RunCommandMessage::new()
        });
        serde_json::from_value(answer.command_result.unwrap()).unwrap()
    }

    /// Runs a command of the CLI as the agent of the session.
    pub fn run_in<T: DeserializeOwned>(&self, session: &str, command: &str, args: Value) -> T {
        self.run_from(Some(session), command, args)
    }

    fn run_from<T: DeserializeOwned>(&self, from: Option<&str>, command: &str, args: Value) -> T {
        let answer = self.send(&RunCommandMessage {
            session_id: from.map(attn_protocol::SessionID::new),
            command: command.into(),
            args: Some(serde_json::from_value(args).unwrap()),
            ..RunCommandMessage::new()
        });
        serde_json::from_value(answer.command_result.unwrap()).unwrap()
    }

    /// Runs a command of the CLI as a session, such as `seed tend`.
    pub fn run_as<T: DeserializeOwned>(&self, session: &str, command: &str, args: Value) -> T {
        let answer = self.send(&RunCommandMessage {
            command: command.into(),
            args: Some(serde_json::from_value(args).unwrap()),
            session_id: Some(attn_protocol::SessionID::new(session)),
            ..RunCommandMessage::new()
        });
        serde_json::from_value(answer.command_result.unwrap()).unwrap()
    }

    /// Runs a command of the CLI that leads the daemon to its crash point.
    pub fn run_into_crash(&self, command: &str, args: Value) {
        let ended = self.ended(&RunCommandMessage {
            command: command.into(),
            args: Some(serde_json::from_value(args).unwrap()),
            ..RunCommandMessage::new()
        });
        if let Some(Ok(answer)) = ended {
            panic!(
                "{command} was answered before the crash: {:?}",
                answer.error
            );
        }
    }

    pub fn run_in_allowing_crash(&self, session: &str, command: &str, args: Value) {
        let _ = self.ended(&RunCommandMessage {
            session_id: Some(attn_protocol::SessionID::new(session)),
            command: command.into(),
            args: Some(serde_json::from_value(args).unwrap()),
            ..RunCommandMessage::new()
        });
    }

    /// Has the session start an agent of the harness on a new task, as a terminal or as a chat, and waits until it runs.
    pub fn delegate(
        &self,
        session: &str,
        harness: &str,
        kind: &str,
        cwd: &Path,
        task: &str,
    ) -> DelegateResult {
        std::fs::create_dir_all(cwd).unwrap();
        self.delegate_request(&DelegateMessage {
            source_session_id: Some(attn_protocol::SessionID::new(session)),
            agent: Some(harness.into()),
            kind: Some(SessionKind::from_wire(kind)),
            cwd: cwd.to_str().unwrap().into(),
            request_id: Uuid::new_v4().to_string(),
            assignment: DelegateAssignment {
                kind: attn_protocol::DelegateAssignmentKind::New,
                brief: Some(task.into()),
                ..DelegateAssignment::default()
            },
            ..DelegateMessage::new()
        })
    }

    pub fn delegate_request(&self, delegation: &DelegateMessage) -> DelegateResult {
        let operation = self.ended_delegation(delegation);
        let failure = operation.failure;
        (operation.result).unwrap_or_else(|| {
            panic!(
                "delegate {:?}: {failure:?}",
                delegation.assignment.brief.as_deref().unwrap_or("")
            )
        })
    }

    /// Why the daemon refuses a command of the CLI. An accepted one fails the test.
    pub fn refusal<A: Serialize>(&self, command: &str, args: A) -> CommandRefusal {
        let refused = self.try_run::<Value>(command, serde_json::to_value(args).unwrap());
        refused.expect_err(command)
    }

    /// The same for a command that a session runs.
    pub fn refusal_as(&self, session: &str, command: &str, args: Value) -> CommandRefusal {
        let refused = self.try_run_from::<Value>(Some(session), command, args);
        refused.expect_err(command)
    }

    /// The raw daemon reply to a catalog command, including `error`, `refusal`, and `command_refusal`.
    pub fn run_command_reply(&self, session: Option<&str>, command: &str, args: Value) -> Response {
        self.answer(&RunCommandMessage {
            session_id: session.map(attn_protocol::SessionID::new),
            command: command.into(),
            args: Some(serde_json::from_value(args).unwrap()),
            ..RunCommandMessage::new()
        })
    }

    /// The daemon's answer to a command of the CLI that it may refuse.
    pub fn try_run<T: DeserializeOwned>(
        &self,
        command: &str,
        args: Value,
    ) -> Result<T, CommandRefusal> {
        self.try_run_from(None, command, args)
    }

    pub fn try_run_command<T: DeserializeOwned>(
        &self,
        message: &RunCommandMessage,
    ) -> Result<T, CommandRefusal> {
        let answer = self.answer(message);
        if answer.ok {
            return Ok(serde_json::from_value(answer.command_result.unwrap()).unwrap());
        }
        Err(answer.command_refusal.unwrap_or_else(|| CommandRefusal {
            message: answer.error.unwrap_or_default(),
            ..CommandRefusal::default()
        }))
    }

    fn try_run_from<T: DeserializeOwned>(
        &self,
        from: Option<&str>,
        command: &str,
        args: Value,
    ) -> Result<T, CommandRefusal> {
        self.try_run_command(&RunCommandMessage {
            session_id: from.map(attn_protocol::SessionID::new),
            command: command.into(),
            args: Some(serde_json::from_value(args).unwrap()),
            ..RunCommandMessage::new()
        })
    }

    fn ended_delegation(&self, delegation: &DelegateMessage) -> DelegationOperation {
        let mut operation = self.send(delegation).delegation_operation.unwrap();
        while matches!(
            operation.state,
            attn_protocol::DelegationOperationState::Accepted
                | attn_protocol::DelegationOperationState::Preparing
        ) {
            let next = DelegateStatusMessage {
                id: operation.operation_id,
                wait_past: Some(operation.updated_at),
                ..DelegateStatusMessage::new()
            };
            operation = self.send(&next).delegation_operation.unwrap();
        }
        operation
    }

    /// Why a delegation that the daemon took did not start.
    pub fn delegation_failure(&self, delegation: &DelegateMessage) -> String {
        let failure = self.ended_delegation(delegation).failure;
        failure.expect("the delegation started").message
    }

    pub fn pair_sender(&self, name: &str, allow: impl FnOnce(SenderPairingRequest)) -> String {
        let conn = UnixStream::connect(&self.socket).unwrap();
        let pair = SenderPairMessage {
            name: name.into(),
            ..SenderPairMessage::new()
        };
        send_line(&conn, serde_json::to_string(&pair).unwrap()).unwrap();
        let mut answers = Deserializer::from_reader(BufReader::new(conn)).into_iter::<Response>();
        let mut next = || answers.next().expect("an answer to sender_pair").unwrap();
        allow(next().sender_pairing.expect("the pairing"));
        next().paired_sender_token.expect("the paired sender").token
    }

    pub fn send_capture(&self, message: &QuickCaptureSendMessage) -> Result<(), String> {
        let answer = self.answer(message);
        (answer.ok.then_some(())).ok_or_else(|| answer.error.unwrap_or_default())
    }

    /// Registers a session that has no agent, with the command `inject_test_session`.
    pub fn inject_session(&self, session: Session) {
        self.send(&InjectTestSessionMessage {
            session,
            ..InjectTestSessionMessage::new()
        });
    }

    pub fn unregister(&self, id: &str) {
        self.send(&UnregisterMessage {
            id: attn_protocol::SessionID::new(id),
            ..UnregisterMessage::new()
        });
    }

    pub fn try_start_server_conversation(
        &self,
        parent: &str,
        conversation: &str,
        title: Option<&str>,
        resume: bool,
    ) -> Result<(), String> {
        let answer = self.answer(&InjectTestStartedConversationMessage {
            parent_session_id: attn_protocol::SessionID::new(parent),
            conversation: conversation.into(),
            title: title.map(Into::into),
            resume: Some(resume),
            ..InjectTestStartedConversationMessage::new()
        });
        answer
            .ok
            .then_some(())
            .ok_or_else(|| answer.error.unwrap_or_default())
    }
}
