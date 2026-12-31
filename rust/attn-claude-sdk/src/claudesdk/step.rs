use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::opt::{self, Obj, Raw, Record, marshal, parse, to_raw};
use super::*;

/// Something that happened to a query: a line from the CLI, its exit, or what the caller did. at is the time it
/// happened, in nanoseconds on the driver's clock.
#[derive(Debug, Clone)]
pub enum Event {
    Line {
        at: i64,
        text: Vec<u8>,
    },
    Exited(Exited),
    Send {
        at: i64,
        message: UserMessage,
    },
    Call(Call),
    Answer(Answer),
    EndInput {
        at: i64,
        string_prompt: bool,
    },
    Tick {
        at: i64,
    },
    /// close(), or a break out of the message loop.
    Close {
        at: i64,
    },
    /// The abort controller firing, or the prompt stream throwing.
    Abort {
        at: i64,
    },
    Claim(Box<Claim>),
}

impl Event {
    pub fn at(&self) -> i64 {
        match self {
            Event::Line { at, .. }
            | Event::Send { at, .. }
            | Event::EndInput { at, .. }
            | Event::Tick { at }
            | Event::Close { at }
            | Event::Abort { at } => *at,
            Event::Exited(e) => e.at,
            Event::Call(e) => e.at,
            Event::Answer(e) => e.at,
            Event::Claim(e) => e.at,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Exited {
    pub at: i64,
    pub code: Option<i64>,
    pub signal: String,
    pub stderr: String,
}

/// Sends an outbound control request; reference is the caller's name for it, which the Resolve that answers it repeats.
#[derive(Debug, Clone)]
pub struct Call {
    pub at: i64,
    pub reference: String,
    pub request: Request,
}

/// A callback's answer to the Ask named id: result is what the callback returned, as the TypeScript callback's return
/// value in JSON, None for undefined; error is an error it threw.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    pub at: i64,
    pub id: String,
    pub result: Option<Raw>,
    pub error: String,
}

/// An outbound control request: its subtype and the request body without it.
#[derive(Debug, Clone)]
pub struct Request {
    pub subtype: &'static str,
    fields: Raw,
}

pub trait OutboundRequest: Serialize {
    const SUBTYPE: &'static str;
}

impl<R: OutboundRequest> From<R> for Request {
    fn from(request: R) -> Request {
        Request {
            subtype: R::SUBTYPE,
            fields: to_raw(&request),
        }
    }
}

impl Request {
    pub(super) fn body(&self) -> Raw {
        let fields = parse::<Record<Raw>>(self.fields.get()).unwrap_or_default();
        let mut body = Record::new();
        body.push("subtype", to_raw(self.subtype));
        body.0.extend(fields.0);
        to_raw(&body)
    }
}

/// A control request from the CLI that a caller's callback answers.
#[derive(Debug, Clone)]
pub enum InboundRequest {
    CanUseTool(Box<CanUseToolRequest>),
    HookCallback(HookCallbackRequest),
    Elicitation(ElicitationControlRequest),
    McpMessage(McpMessageRequest),
    UserDialog(UserDialogControlRequest),
}

impl InboundRequest {
    pub fn subtype(&self) -> &'static str {
        match self {
            InboundRequest::CanUseTool(_) => "can_use_tool",
            InboundRequest::HookCallback(_) => "hook_callback",
            InboundRequest::Elicitation(_) => "elicitation",
            InboundRequest::McpMessage(_) => "mcp_message",
            InboundRequest::UserDialog(_) => "request_user_dialog",
        }
    }

    /// The Options callback that answers it, by its TypeScript name.
    pub fn callback(&self) -> &'static str {
        match self {
            InboundRequest::CanUseTool(_) => "canUseTool",
            InboundRequest::HookCallback(_) => "hooks",
            InboundRequest::Elicitation(_) => "onElicitation",
            InboundRequest::McpMessage(_) => "mcpMessage",
            InboundRequest::UserDialog(_) => "onUserDialog",
        }
    }

    /// What the callback receives, as the TypeScript callback's arguments in one JSON object.
    pub fn input(&self) -> Raw {
        match self {
            InboundRequest::CanUseTool(r) => r.input(),
            InboundRequest::HookCallback(r) => r.input(),
            InboundRequest::Elicitation(r) => r.input(),
            InboundRequest::McpMessage(r) => r.input(),
            InboundRequest::UserDialog(r) => r.input(),
        }
    }

    /// The control_response body the SDK writes for the callback's answer.
    pub fn response(&self, answer: Option<&Raw>) -> Result<Option<Raw>, Error> {
        match self {
            InboundRequest::CanUseTool(r) => r.response(answer).map(Some),
            InboundRequest::McpMessage(r) => Ok(Some(r.response(answer))),
            InboundRequest::HookCallback(_)
            | InboundRequest::Elicitation(_)
            | InboundRequest::UserDialog(_) => Ok(answer.cloned()),
        }
    }

    fn answer_alone(&self, s: &State) -> Option<Answer> {
        match self {
            InboundRequest::CanUseTool(_) => None,
            InboundRequest::HookCallback(r) => r.answer_alone(s),
            InboundRequest::Elicitation(r) => r.answer_alone(s),
            InboundRequest::McpMessage(r) => r.answer_alone(s),
            InboundRequest::UserDialog(r) => r.answer_alone(s),
        }
    }
}

/// The reference of the Resolve that answers the initialize request begin writes.
pub const INITIALIZE_REF: &str = "initialize";

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Beginning {
    pub at: i64,
    pub seed: u64,
    pub startup: bool,
    pub string_prompt: bool,
    pub initialize_timeout: Option<i64>,
}

/// Starts a query on a prepared CLI: it writes the initialize request, the first line any CLI receives.
pub fn begin(launch: &Launch, beginning: Beginning, to: &mut dyn Effects) -> State {
    let mut s = State::default();
    s.d.schema = STATE_SCHEMA;
    s.d.begun = true;
    s.d.seed = beginning.seed;
    s.d.startup = beginning.startup;
    s.d.string_prompt = beginning.string_prompt;
    s.d.lifecycle = new_lifecycle(launch, &beginning);
    s.d.interrupt.start = beginning.at;
    let options = &launch.options;
    s.d.turns.verbatim = options.verbatim_prompts.unwrap_or(false);
    s.d.hooks.callback_ids = hook_callbacks(options)
        .into_keys()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    s.d.mcp = McpState::new(options);
    s.d.waits_for_idle = options.can_use_tool.is_some()
        || !s.d.hooks.callback_ids.is_empty()
        || !s.d.mcp.sdk_servers.is_empty()
        || s.d.mcp.elicits
        || s.d.mcp.dialogs;
    (s.d.frames.ceiling, s.d.frames.no_ceiling) = run_ceiling(&launch.env);
    let id = s.mint();
    s.d.calls.push(PendingCall {
        id: id.clone(),
        reference: INITIALIZE_REF.to_string(),
        redeliver: false,
    });
    s.d.control.request = Some(launch.initialize.clone());
    let settings = settings_by_initialize(options);
    s.d.settings.sent_settings = settings;
    s.d.hooks.block = hooks_block(options);
    s.d.control.holds = s.d.mcp.sent_servers || settings || s.d.hooks.block;
    s.write(to, &control_request(&id, &launch.initialize));
    s.touch();
    s
}

/// Applies one event and returns the next State. It does no I/O, reads no clock and draws no random number.
pub fn step(mut s: State, event: Event, to: &mut dyn Effects) -> State {
    s.apply(event, to);
    s
}

impl State {
    fn apply(&mut self, event: Event, to: &mut dyn Effects) {
        if !self.d.begun {
            to.refused(Refused {
                error: Error::NotBegun,
            });
            return;
        }
        if self.d.ended {
            return;
        }
        self.expire(event.at(), to);
        self.expire_startup(event.at(), to);
        self.write_interrupt(&event, to);
        match event {
            Event::Line { at, text } => self.line(at, &text, to),
            Event::Exited(ev) => self.exited(ev, to),
            Event::Send { message, .. } => self.send(&message, to),
            Event::Call(ev) => {
                self.call(ev.reference, ev.request, to);
                self.reject_after_close(to);
            }
            Event::Answer(ev) => {
                self.answer(ev, to);
                self.may_close_input(to);
            }
            Event::EndInput { string_prompt, .. } => {
                self.d.string_prompt = self.d.string_prompt || string_prompt;
                self.end_input(to);
            }
            Event::Tick { .. } => {}
            Event::Close { .. } => self.close(to),
            Event::Abort { .. } => self.abort(to),
            Event::Claim(ev) => self.claim(ev.options, to),
        }
    }

    fn line(&mut self, at: i64, text: &[u8], to: &mut dyn Effects) {
        let m = match read_frame(text) {
            Frame::Skipped => return,
            Frame::Scalar => {
                self.refuse(Some(Error::Type), false, Vec::new(), to);
                return;
            }
            Frame::Message(m) => m,
        };
        self.observe_startup(&m, at);
        match stdout_row(&m.kind()) {
            Some(row) => (row.on)(self, &m, to),
            None => self.yield_message(&m, to),
        }
        self.move_ceiling(&m, at);
    }

    pub(super) fn yield_message(&mut self, m: &Message, to: &mut dyn Effects) {
        if !preserves_error_result(m) {
            let before = self.d.errors.clone();
            let had_error =
                self.d.errors.result_error || self.d.errors.error_before_model_less_turns;
            self.d.errors.result_error = false;
            self.d.errors.startup_failure_reason.clear();
            if m.frame_type == "system" && m.subtype == "init" {
                self.d.errors.model_less_turn_ended = false;
                self.d.errors.error_before_model_less_turns = had_error;
            } else if clears_error_before_model_less_turns(m) {
                self.d.errors.error_before_model_less_turns = false;
                self.d.errors.model_less_turn_ended = false;
            } else {
                self.d.errors.error_before_model_less_turns = had_error;
            }
            if self.d.errors != before {
                self.touch();
            }
        }
        if self.d.lifecycle.closing {
            return;
        }
        to.yield_message(Yield { message: m.clone() });
    }

    pub(super) fn write(&mut self, to: &mut dyn Effects, line: &str) {
        if self.d.input_closed {
            return;
        }
        to.write(Write {
            line: line.to_string(),
        });
    }

    pub(super) fn close_input(&mut self, to: &mut dyn Effects) {
        if self.d.input_closed {
            return;
        }
        self.d.input_closed = true;
        self.touch();
        to.close_input();
    }

    pub(super) fn mint(&mut self) -> String {
        self.d.minted += 1;
        request_id(self.d.seed, self.d.minted)
    }

    pub(super) fn call(&mut self, reference: String, request: Request, to: &mut dyn Effects) {
        let body = request.body();
        let id = self.mint();
        self.d.calls.push(PendingCall {
            id: id.clone(),
            reference,
            redeliver: false,
        });
        self.touch();
        let line = control_request(&id, &body);
        if self.d.control.holds && !self.d.control.answered {
            self.hold(&line);
            return;
        }
        self.write(to, &line);
    }

    pub(super) fn hold(&mut self, line: &str) {
        if let Some(line) = opt::raw(line) {
            self.d.held.push(line);
        }
    }

    /// Resolves the outbound request a control_response answers; a response to no pending request is dropped.
    pub(super) fn match_response(&mut self, m: &Message, to: &mut dyn Effects) {
        let Ok(frame) = parse::<ControlResponseFrame>(m.raw.get()) else {
            return;
        };
        let Some(frame_response) = frame.response else {
            self.refuse(Some(Error::Type), false, Vec::new(), to);
            return;
        };
        if frame_response.get().trim() == "null" {
            self.refuse(Some(Error::Type), false, Vec::new(), to);
            return;
        }
        let Ok(response) = parse::<ControlResponse>(frame_response.get()) else {
            return;
        };
        let Some(i) = self
            .d
            .calls
            .iter()
            .position(|c| c.id == response.request_id)
        else {
            return;
        };
        let call = self.d.calls.remove(i);
        self.touch();
        let result = if response.subtype == "error" {
            let refused = Obj::lossy(frame_response.get());
            Err(Error::Control {
                message: refused.text("error"),
                code: refused.text("error_code"),
            })
        } else {
            Ok(response.response)
        };
        let mut resolve = Resolve {
            reference: call.reference,
            result,
        };
        if is_claim_ref(&resolve.reference) {
            self.claim_answered(resolve, to);
            return;
        }
        if resolve.reference == INITIALIZE_REF {
            resolve = self.initialized(resolve, to);
        }
        to.resolve(resolve);
        if call.redeliver && response.subtype == "success" {
            self.redeliver(&frame_response, to);
        }
    }

    pub(super) fn inbound(&mut self, frame: &str, to: &mut dyn Effects) {
        let Ok(frame) = parse::<ControlRequestFrame>(frame) else {
            return;
        };
        if self.asking(&frame.request_id) || self.d.lifecycle.closing {
            return;
        }
        let request = frame.request.unwrap_or_else(opt::null_raw);
        let subtype = subtype_of(&request);
        let decoded = match inbound_row(&subtype) {
            Some(row) => (row.decode)(&frame.request_id, &request),
            None => Err(Error::NotPorted),
        };
        match decoded {
            Err(Error::NotPorted) => self.unsupported(&frame.request_id, &subtype, to),
            Err(error) => self.write(
                to,
                &control_error(&frame.request_id, &error.to_string(), ""),
            ),
            Ok(decoded) => self.ask(frame.request_id, request, decoded, to),
        }
    }

    /// What the SDK writes for an inbound subtype it does not handle.
    fn unsupported(&mut self, id: &str, subtype: &str, to: &mut dyn Effects) {
        let message = format!("Unsupported control request subtype: {subtype}");
        self.write(to, &control_error(id, &message, "unsupported_request"));
    }

    /// Hands an inbound request to the caller's callback and remembers it until its Answer.
    fn ask(&mut self, id: String, raw: Raw, request: InboundRequest, to: &mut dyn Effects) {
        self.d.asks.push(PendingAsk {
            id: id.clone(),
            request: Some(raw),
        });
        self.touch();
        if let Some(mut alone) = request.answer_alone(self) {
            alone.id = id;
            self.answer(alone, to);
            return;
        }
        to.ask(Ask { id, request });
    }

    pub(super) fn answer(&mut self, ev: Answer, to: &mut dyn Effects) {
        let Some(i) = self.d.asks.iter().position(|a| a.id == ev.id) else {
            return;
        };
        let ask = self.d.asks.remove(i);
        self.touch();
        if !ev.error.is_empty() {
            self.write(to, &control_error(&ask.id, &ev.error, ""));
            return;
        }
        let raw = ask.request.unwrap_or_else(opt::null_raw);
        let decoded = match inbound_row(&subtype_of(&raw)) {
            Some(row) => (row.decode)(&ask.id, &raw),
            None => Err(Error::NotPorted),
        };
        let request = match decoded {
            Ok(request) => request,
            Err(error) => {
                self.write(to, &control_error(&ask.id, &error.to_string(), ""));
                return;
            }
        };
        let hook = matches!(request, InboundRequest::HookCallback(_));
        if !hook && is_empty_answer(ev.result.as_ref()) {
            return;
        }
        match request.response(ev.result.as_ref()) {
            Ok(body) => self.write(to, &control_success(&ask.id, body)),
            Err(error) => self.write(to, &control_error(&ask.id, &error.to_string(), "")),
        }
    }
}

/// The n-th request id of a process: eleven base-36 digits drawn from the seed, as the SDK's ids look.
pub fn request_id(seed: u64, n: u64) -> String {
    let mut x = seed.wrapping_add(n.wrapping_mul(0x9E37_79B9_7F4A_7C15));
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    let mut digits = Vec::new();
    loop {
        digits.push(char::from_digit((x % 36) as u32, 36).unwrap_or('0'));
        x /= 36;
        if x == 0 {
            break;
        }
    }
    digits.iter().rev().take(11).collect()
}

pub(super) fn control_request(id: &str, request: &Raw) -> String {
    marshal(&ControlRequestFrame {
        request_id: id.to_string(),
        frame_type: "control_request".to_string(),
        request: Some(request.clone()),
    })
}

fn subtype_of(request: &Raw) -> String {
    Obj::lossy(request.get()).text("subtype")
}

fn preserves_error_result(m: &Message) -> bool {
    if matches!(
        m.frame_type.as_str(),
        "result" | "active_goal" | "autocompact_state"
    ) {
        return true;
    }
    if m.frame_type != "system" {
        return false;
    }
    matches!(
        m.subtype.as_str(),
        "session_state_changed"
            | "post_turn_summary"
            | "task_summary"
            | "session_metadata"
            | "session_writes_lost"
            | "plugin_install"
    ) || (m.subtype.starts_with("ui_") && Obj::lossy(m.raw.get()).raw("op").is_some())
}

fn clears_error_before_model_less_turns(m: &Message) -> bool {
    if m.frame_type == "system" {
        return m.subtype == "compact_boundary";
    }
    if m.frame_type == "rate_limit_event" {
        return false;
    }
    let has_parent = Obj::lossy(m.raw.get())
        .raw("parent_tool_use_id")
        .is_some_and(|raw| raw.get().trim() != "null");
    !has_parent
}

fn control_error(id: &str, message: &str, code: &str) -> String {
    control_response(&ControlErrorResponse {
        subtype: "error".to_string(),
        request_id: id.to_string(),
        error: message.to_string(),
        code: code.to_string(),
    })
}

/// A callback that returned null or undefined: the SDK answers a hook with it and any other callback with nothing
/// (hooks/null-answer, hooks/undefined-answer, mcp/elicitation-null-answer, permissions/null-answer-then-interrupt).
fn is_empty_answer(result: Option<&Raw>) -> bool {
    result.is_none_or(|r| r.get() == "null")
}

fn control_success(id: &str, response: Option<Raw>) -> String {
    control_response(&ControlResponse {
        subtype: "success".to_string(),
        request_id: id.to_string(),
        response,
    })
}

fn control_response(body: &impl Serialize) -> String {
    marshal(&ControlResponseFrame {
        frame_type: "control_response".to_string(),
        response: Some(to_raw(body)),
    })
}

/// One kind of stdout frame, named by its manifest row. A kind no row names reaches the caller unchanged.
pub struct StdoutRow {
    pub kind: &'static str,
    pub row: &'static str,
    pub family: &'static str,
    on: fn(&mut State, &Message, &mut dyn Effects),
}

macro_rules! stdout_table {
    ($(($kind:literal, $row:literal, $family:literal, $on:expr)),* $(,)?) => {
        pub const STDOUT_TABLE: &[StdoutRow] = &[
            $(StdoutRow { kind: $kind, row: $row, family: $family, on: $on }),*
        ];
    };
}

stdout_table![
    ("active_goal", "wire.stdout:active_goal", "kinds", on_passed),
    ("assistant", "wire.stdout:assistant", "turns", on_passed),
    (
        "auth_status",
        "wire.stdout:auth_status",
        "errors",
        on_passed
    ),
    (
        "control_cancel_request",
        "wire.stdout:control_cancel_request",
        "lifecycle",
        on_control_cancel_request
    ),
    (
        "control_request",
        "wire.stdout:control_request",
        "frames",
        on_control_request
    ),
    (
        "control_response",
        "wire.stdout:control_response",
        "frames",
        on_control_response
    ),
    (
        "conversation_reset",
        "wire.stdout:conversation_reset",
        "kinds",
        on_passed
    ),
    ("keep_alive", "wire.stdout:keep_alive", "frames", on_dropped),
    (
        "prompt_suggestion",
        "wire.stdout:prompt_suggestion",
        "kinds",
        on_passed
    ),
    (
        "rate_limit_event",
        "wire.stdout:rate_limit_event",
        "errors",
        on_passed
    ),
    (
        "result/error_during_execution",
        "wire.stdout:result/error_during_execution",
        "turns",
        State::resulted
    ),
    (
        "result/error_max_budget_usd",
        "wire.stdout:result/error_max_budget_usd",
        "turns",
        State::resulted
    ),
    (
        "result/error_max_structured_output_retries",
        "wire.stdout:result/error_max_structured_output_retries",
        "turns",
        State::resulted
    ),
    (
        "result/error_max_turns",
        "wire.stdout:result/error_max_turns",
        "turns",
        State::resulted
    ),
    (
        "result/success",
        "wire.stdout:result/success",
        "turns",
        State::resulted
    ),
    (
        "stream_event",
        "wire.stdout:stream_event",
        "turns",
        on_passed
    ),
    (
        "system/api_retry",
        "wire.stdout:system/api_retry",
        "errors",
        on_passed
    ),
    (
        "system/background_tasks_changed",
        "wire.stdout:system/background_tasks_changed",
        "background",
        on_system_background_tasks_changed
    ),
    (
        "system/commands_changed",
        "wire.stdout:system/commands_changed",
        "control",
        on_system_commands_changed
    ),
    (
        "system/compact_boundary",
        "wire.stdout:system/compact_boundary",
        "context",
        on_passed
    ),
    (
        "system/control_request_progress",
        "wire.stdout:system/control_request_progress",
        "kinds",
        on_passed
    ),
    (
        "system/elicitation_complete",
        "wire.stdout:system/elicitation_complete",
        "mcp",
        on_passed
    ),
    (
        "system/files_persisted",
        "wire.stdout:system/files_persisted",
        "kinds",
        on_passed
    ),
    (
        "system/hook_progress",
        "wire.stdout:system/hook_progress",
        "hooks",
        on_passed
    ),
    (
        "system/hook_response",
        "wire.stdout:system/hook_response",
        "hooks",
        on_passed
    ),
    (
        "system/hook_started",
        "wire.stdout:system/hook_started",
        "hooks",
        on_passed
    ),
    (
        "system/informational",
        "wire.stdout:system/informational",
        "kinds",
        on_passed
    ),
    ("system/init", "wire.stdout:system/init", "turns", on_passed),
    (
        "system/local_command_output",
        "wire.stdout:system/local_command_output",
        "turns",
        on_passed
    ),
    (
        "system/memory_recall",
        "wire.stdout:system/memory_recall",
        "kinds",
        on_passed
    ),
    (
        "system/mirror_error",
        "wire.stdout:system/mirror_error",
        "kinds",
        on_passed
    ),
    (
        "system/model_refusal_fallback",
        "wire.stdout:system/model_refusal_fallback",
        "errors",
        on_passed
    ),
    (
        "system/model_refusal_no_fallback",
        "wire.stdout:system/model_refusal_no_fallback",
        "errors",
        on_passed
    ),
    (
        "system/notification",
        "wire.stdout:system/notification",
        "kinds",
        on_passed
    ),
    (
        "system/permission_denied",
        "wire.stdout:system/permission_denied",
        "permissions",
        on_passed
    ),
    (
        "system/plugin_install",
        "wire.stdout:system/plugin_install",
        "settings",
        on_passed
    ),
    (
        "system/session_state_changed",
        "wire.stdout:system/session_state_changed",
        "frames",
        on_system_session_state_changed
    ),
    (
        "system/session_writes_lost",
        "wire.stdout:system/session_writes_lost",
        "errors",
        on_passed
    ),
    (
        "system/status",
        "wire.stdout:system/status",
        "context",
        on_passed
    ),
    (
        "system/task_notification",
        "wire.stdout:system/task_notification",
        "background",
        on_passed
    ),
    (
        "system/task_progress",
        "wire.stdout:system/task_progress",
        "background",
        on_passed
    ),
    (
        "system/task_started",
        "wire.stdout:system/task_started",
        "background",
        on_system_task_started
    ),
    (
        "system/task_updated",
        "wire.stdout:system/task_updated",
        "background",
        on_passed
    ),
    (
        "system/thinking_tokens",
        "wire.stdout:system/thinking_tokens",
        "kinds",
        on_passed
    ),
    (
        "system/worker_shutting_down",
        "wire.stdout:system/worker_shutting_down",
        "kinds",
        on_passed
    ),
    (
        "tool_progress",
        "wire.stdout:tool_progress",
        "kinds",
        on_passed
    ),
    (
        "tool_use_summary",
        "wire.stdout:tool_use_summary",
        "kinds",
        on_passed
    ),
    ("user", "wire.stdout:user", "turns", on_passed),
    (
        "command_lifecycle",
        "capture.stdout:command_lifecycle",
        "turns",
        on_passed
    ),
    (
        "system/model_fallback",
        "capture.stdout:system/model_fallback",
        "errors",
        on_passed
    ),
    (
        "system/session_title_changed",
        "capture.stdout:system/session_title_changed",
        "sessions",
        on_passed
    ),
    (
        "system/ui_invalidate",
        "capture.stdout:system/ui_invalidate",
        "kinds",
        on_passed
    ),
    (
        "transcript_mirror",
        "capture.stdout:transcript_mirror",
        "frames",
        on_dropped
    ),
];

fn stdout_row(kind: &str) -> Option<&'static StdoutRow> {
    STDOUT_TABLE.iter().find(|r| r.kind == kind)
}

fn on_passed(s: &mut State, m: &Message, to: &mut dyn Effects) {
    s.yield_message(m, to);
}

fn on_dropped(_s: &mut State, _m: &Message, _to: &mut dyn Effects) {}

/// Reads a control request the CLI sends into the InboundRequest the caller answers. A subtype no row names, or one its
/// family has not ported, gets the SDK's unsupported_request error.
pub struct InboundRow {
    pub subtype: &'static str,
    pub row: &'static str,
    pub family: &'static str,
    decode: fn(&str, &Raw) -> Result<InboundRequest, Error>,
}

macro_rules! inbound_table {
    ($(($subtype:literal, $family:literal, $decode:ident)),* $(,)?) => {
        pub const INBOUND_TABLE: &[InboundRow] = &[
            $(InboundRow {
                subtype: $subtype,
                row: concat!("wire.control_request:", $subtype),
                family: $family,
                decode: $decode,
            }),*
        ];
    };
}

inbound_table![
    ("can_use_tool", "permissions", decode_can_use_tool),
    ("hook_callback", "hooks", decode_hook_callback),
    ("elicitation", "mcp", decode_elicitation),
    ("mcp_message", "mcp", decode_mcp_message),
    ("request_user_dialog", "mcp", decode_request_user_dialog),
    ("cancel_async_message", "control", decode_internal_only),
    ("file_suggestions", "control", decode_internal_only),
    ("get_binary_version", "control", decode_internal_only),
    ("get_hooks_listing", "control", decode_internal_only),
    ("get_session_cost", "control", decode_internal_only),
    ("get_task_output", "control", decode_internal_only),
    ("list_models", "control", decode_internal_only),
    ("list_permission_rules", "control", decode_internal_only),
    ("mcp_call", "control", decode_internal_only),
    ("register_repo_root", "control", decode_internal_only),
    ("rename_session", "control", decode_internal_only),
    ("set_color", "control", decode_internal_only),
    ("set_has_subscribers", "control", decode_internal_only),
];

fn inbound_row(subtype: &str) -> Option<&'static InboundRow> {
    INBOUND_TABLE.iter().find(|r| r.subtype == subtype)
}

/// A control request the SDK sends.
pub struct OutboundRow {
    pub subtype: &'static str,
    pub row: &'static str,
    pub family: &'static str,
}

macro_rules! outbound_table {
    ($(($request:ty, $source:literal, $family:literal)),* $(,)?) => {
        pub const OUTBOUND_TABLE: &[OutboundRow] = &[
            $(OutboundRow {
                subtype: <$request as OutboundRequest>::SUBTYPE,
                row: $source,
                family: $family,
            }),*
        ];
    };
}

outbound_table![
    (
        ApplyFlagSettingsRequest,
        "wire.control_request:apply_flag_settings",
        "settings"
    ),
    (
        BackgroundTasksRequest,
        "wire.control_request:background_tasks",
        "background"
    ),
    (
        GetContextUsageRequest,
        "wire.control_request:get_context_usage",
        "context"
    ),
    (
        GetSettingsRequest,
        "wire.control_request:get_settings",
        "control"
    ),
    (GetUsageRequest, "wire.control_request:get_usage", "control"),
    (
        InterruptRequest,
        "wire.control_request:interrupt",
        "interrupt"
    ),
    (
        McpReadResourceRequest,
        "wire.control_request:mcp_read_resource",
        "mcp"
    ),
    (
        McpReconnectRequest,
        "wire.control_request:mcp_reconnect",
        "mcp"
    ),
    (
        McpSetServersRequest,
        "wire.control_request:mcp_set_servers",
        "mcp"
    ),
    (McpStatusRequest, "wire.control_request:mcp_status", "mcp"),
    (McpToggleRequest, "wire.control_request:mcp_toggle", "mcp"),
    (ReadFileRequest, "wire.control_request:read_file", "control"),
    (
        ReloadOutputStylesRequest,
        "wire.control_request:reload_output_styles",
        "settings"
    ),
    (
        ReloadPluginsRequest,
        "wire.control_request:reload_plugins",
        "settings"
    ),
    (
        ReloadSkillsRequest,
        "wire.control_request:reload_skills",
        "settings"
    ),
    (
        RewindFilesRequest,
        "wire.control_request:rewind_files",
        "sessions"
    ),
    (
        SeedReadStateRequest,
        "wire.control_request:seed_read_state",
        "control"
    ),
    (
        SetMaxThinkingTokensRequest,
        "wire.control_request:set_max_thinking_tokens",
        "control"
    ),
    (SetModelRequest, "wire.control_request:set_model", "control"),
    (
        SetPermissionModeRequest,
        "wire.control_request:set_permission_mode",
        "permissions"
    ),
    (
        StopTaskRequest,
        "wire.control_request:stop_task",
        "interrupt"
    ),
    (
        UpdateSettingsRequest,
        "wire.control_request:update_settings",
        "settings"
    ),
    (
        SetMcpPermissionModeOverrideRequest,
        "capture.control_request:set_mcp_permission_mode_override",
        "mcp"
    ),
    (
        ClaimSessionRequest,
        "capture.control_request:claim_session",
        "lifecycle"
    ),
];

/// One public Query method, by its TypeScript name: call starts it on the core with the caller's arguments as JSON, and
/// result turns the Resolve that answers it into what the method returns.
pub struct MethodRow {
    pub method: &'static str,
    pub row: &'static str,
    pub family: &'static str,
    call: fn(&mut State, &str, &[Raw], &mut dyn Effects) -> Result<(), Error>,
    pub result: fn(Option<&Raw>) -> Result<Option<Raw>, Error>,
}

macro_rules! method_table {
    ($(($method:literal, $family:literal, $call:ident, $result:ident)),* $(,)?) => {
        pub const METHOD_TABLE: &[MethodRow] = &[
            $(MethodRow {
                method: $method,
                row: concat!("member:Query.", $method),
                family: $family,
                call: $call,
                result: $result,
            }),*
        ];
    };
}

method_table![
    (
        "accountInfo",
        "control",
        call_account_info,
        result_account_info
    ),
    (
        "applyFlagSettings",
        "settings",
        call_apply_flag_settings,
        result_nothing
    ),
    (
        "backgroundTasks",
        "background",
        call_background_tasks,
        result_background_tasks
    ),
    ("close", "lifecycle", call_close, result_close),
    (
        "getContextUsage",
        "context",
        call_get_context_usage,
        result_unchanged
    ),
    (
        "initializationResult",
        "control",
        call_initialization_result,
        result_unchanged
    ),
    ("interrupt", "interrupt", call_interrupt, result_unchanged),
    (
        "mcpServerStatus",
        "mcp",
        call_mcp_server_status,
        result_mcp_server_status
    ),
    ("readFile", "control", call_read_file, result_unchanged),
    (
        "readMcpResource",
        "mcp",
        call_read_mcp_resource,
        result_unchanged
    ),
    (
        "reconnectMcpServer",
        "mcp",
        call_reconnect_mcp_server,
        result_nothing
    ),
    (
        "reinitialize",
        "control",
        call_reinitialize,
        result_unchanged
    ),
    (
        "reloadOutputStyles",
        "settings",
        call_reload_output_styles,
        result_unchanged
    ),
    (
        "reloadPlugins",
        "settings",
        call_reload_plugins,
        result_unchanged
    ),
    (
        "reloadSkills",
        "settings",
        call_reload_skills,
        result_unchanged
    ),
    (
        "rewindFiles",
        "sessions",
        call_rewind_files,
        result_unchanged
    ),
    (
        "seedReadState",
        "control",
        call_seed_read_state,
        result_nothing
    ),
    (
        "setMaxThinkingTokens",
        "control",
        call_set_max_thinking_tokens,
        result_nothing
    ),
    (
        "setMcpPermissionModeOverride",
        "mcp",
        call_set_mcp_permission_mode_override,
        result_set_mcp_permission_mode_override
    ),
    (
        "setMcpServers",
        "mcp",
        call_set_mcp_servers,
        result_unchanged
    ),
    ("setModel", "control", call_set_model, result_nothing),
    (
        "setPermissionMode",
        "permissions",
        call_set_permission_mode,
        result_set_permission_mode
    ),
    ("stopTask", "interrupt", call_stop_task, result_nothing),
    ("streamInput", "turns", call_stream_input, result_nothing),
    (
        "supportedAgents",
        "control",
        call_supported_agents,
        result_supported_agents
    ),
    (
        "supportedCommands",
        "control",
        call_supported_commands,
        result_supported_commands
    ),
    (
        "supportedModels",
        "control",
        call_supported_models,
        result_supported_models
    ),
    (
        "toggleMcpServer",
        "mcp",
        call_toggle_mcp_server,
        result_nothing
    ),
    (
        "updateSettings",
        "settings",
        call_update_settings,
        result_nothing
    ),
    (
        "usage_EXPERIMENTAL_MAY_CHANGE_DO_NOT_RELY_ON_THIS_API_YET",
        "control",
        call_usage_experimental,
        result_unchanged
    ),
];

fn result_unchanged(response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    Ok(response.cloned())
}

fn result_nothing(_response: Option<&Raw>) -> Result<Option<Raw>, Error> {
    Ok(None)
}

/// Finds a Query method by its TypeScript name.
pub fn method(name: &str) -> Option<&'static MethodRow> {
    METHOD_TABLE.iter().find(|m| m.method == name)
}

/// Starts a Query method on the core, as step does for an event.
pub fn call_method(
    mut s: State,
    method: &MethodRow,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> (State, Result<(), Error>) {
    if !s.d.begun {
        return (s, Err(Error::NotBegun));
    }
    let called = (method.call)(&mut s, reference, args, to);
    s.reject_after_close(to);
    (s, called)
}
