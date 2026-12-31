use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::opt::{Obj, Raw, is_false, is_zero, present_raw, zero};
use super::{Effects, Frame, Message, State, read_frame};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FramesState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub open: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub by_running: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub prompted: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub results: i64,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub ended: i64,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub result: Option<Raw>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub ceiling: i64,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub no_ceiling: bool,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub due: i64,
}

impl FramesState {
    pub(super) fn is_zero(&self) -> bool {
        !self.open
            && !self.by_running
            && !self.prompted
            && self.results == 0
            && self.ended == 0
            && self.result.is_none()
            && self.ceiling == 0
            && !self.no_ceiling
            && self.due == 0
    }
}

/// How long the SDK waits for idle after a run's result before it ends the run: measured at 600,007.3 ms on seed
/// s-7amjzt.
pub const RUN_CEILING: Duration = Duration::from_secs(600);

/// The variable whose milliseconds replace RUN_CEILING: with 1000, stdin ended 1,003.0 to 1,007.9 ms after the result
/// over 20 runs; with 3000, 3,005.1 to 3,006.1 ms over 3 (seed s-7amjzt). With 0 there is no ceiling:
/// frames/ceiling-zero answers an ask 3,000 ms after the result.
pub const RUN_CEILING_ENV: &str = "CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RunEnd {
    Idle,
    Result,
    Ceiling,
    Exit,
}

pub const SESSION_RUNNING: &str = "running";
pub const SESSION_REQUIRES_ACTION: &str = "requires_action";
pub const SESSION_IDLE: &str = "idle";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionStateChanged {
    #[serde(deserialize_with = "super::opt::lenient")]
    pub state: String,
    #[serde(rename = "sdk_host_only", deserialize_with = "super::opt::lenient")]
    pub host_only: bool,
    #[serde(deserialize_with = "super::opt::lenient")]
    pub session_id: String,
    #[serde(deserialize_with = "super::opt::lenient")]
    pub uuid: String,
}

/// Says the CLI started a run; self_started when it started it without a prompt from the caller.
#[derive(Debug, Clone, Default)]
pub struct RunOpened {
    pub self_started: bool,
    pub uuids: Vec<String>,
}

/// The open run ended, by what, with the result that closed it when there was one.
#[derive(Debug, Clone)]
pub struct RunEnded {
    pub by: RunEnd,
    pub result: Option<Message>,
}

/// The ceiling in nanoseconds, zero for the default, and whether there is none.
pub(super) fn run_ceiling(env: &[String]) -> (i64, bool) {
    for kv in env {
        let Some(value) = kv
            .strip_prefix(RUN_CEILING_ENV)
            .and_then(|rest| rest.strip_prefix('='))
        else {
            continue;
        };
        if let Ok(ms) = value.parse::<i64>()
            && ms >= 0
        {
            return (ms.wrapping_mul(1_000_000), ms == 0);
        }
    }
    (0, false)
}

pub(super) fn on_system_session_state_changed(s: &mut State, m: &Message, to: &mut dyn Effects) {
    let frame = Obj::lossy(m.raw.get());
    if !frame.flag("sdk_host_only") {
        s.yield_message(m, to);
    }
    match frame.text("state").as_str() {
        SESSION_RUNNING => s.open_run(true, to),
        SESSION_IDLE if s.d.frames.open && s.d.frames.results > 0 => {
            let result = s.run_result();
            s.end_run(RunEnd::Idle, result, to);
        }
        _ => {}
    }
}

impl State {
    pub(super) fn open_run(&mut self, by_running: bool, to: &mut dyn Effects) {
        if self.d.frames.open {
            return;
        }
        let self_started = !self.d.frames.prompted;
        self.d.frames.open = true;
        self.d.frames.by_running = by_running;
        self.d.frames.prompted = false;
        self.touch();
        to.run_opened(RunOpened {
            self_started,
            uuids: Vec::new(),
        });
    }

    /// Yields a result and counts it toward the open run, which it ends when no running opened the run.
    pub(super) fn resulted(&mut self, m: &Message, to: &mut dyn Effects) {
        self.yield_message(m, to);
        let result = Obj::lossy(m.raw.get());
        let is_error = result.flag("is_error");
        let has_error_text = if is_error {
            if m.subtype == "success" && result.raw("errors").is_none() {
                !result.text("result").is_empty()
            } else {
                result
                    .get::<Vec<String>>("errors")
                    .unwrap_or_default()
                    .iter()
                    .any(|item| !item.trim().is_empty())
            }
        } else {
            false
        };
        let model_less = m.subtype == "success"
            && !is_error
            && result.get::<f64>("num_turns") == Some(0.0)
            && result.raw("result").is_some()
            && result.text("result").is_empty();
        let had_error = self.d.errors.result_error || self.d.errors.error_before_model_less_turns;
        if model_less {
            self.d.errors.result_error = false;
            self.d.errors.startup_failure_reason.clear();
            self.d.errors.model_less_turn_ended = had_error;
            self.d.errors.error_before_model_less_turns = had_error;
        } else {
            self.d.errors.result_error = has_error_text;
            self.d.errors.startup_failure_reason = if is_error {
                result.text("startup_failure_reason")
            } else {
                String::new()
            };
            self.d.errors.model_less_turn_ended = false;
            self.d.errors.error_before_model_less_turns = false;
        }
        if !self.d.frames.open {
            self.open_run(false, to);
        }
        self.d.frames.results += 1;
        self.d.frames.result = Some(m.raw.clone());
        self.touch();
        if !self.d.frames.by_running {
            self.end_run(RunEnd::Result, Some(m.clone()), to);
            return;
        }
        self.may_close_input(to);
    }

    pub(super) fn run_result(&self) -> Option<Message> {
        let result = self.d.frames.result.as_ref()?;
        match read_frame(result.get().as_bytes()) {
            Frame::Message(m) => Some(m),
            Frame::Skipped | Frame::Scalar => None,
        }
    }

    /// Starts the run-end ceiling again at a result or a running after the run's first result, and clears it at a
    /// requires_action or a main-thread assistant or stream_event (frames/ceiling-restarted-by-*,
    /// frames/ceiling-cleared-by-*, frames/ceiling-kept-by-subagent-assistant).
    pub(super) fn move_ceiling(&mut self, m: &Message, at: i64) {
        if !self.d.frames.open || self.d.frames.results == 0 {
            return;
        }
        let state = session_state(m);
        if m.frame_type == "result" || state == SESSION_RUNNING {
            let ceiling = match self.d.frames.ceiling {
                0 => RUN_CEILING.as_nanos() as i64,
                ceiling => ceiling,
            };
            self.d.frames.due = if self.d.frames.no_ceiling {
                0
            } else {
                at.wrapping_add(ceiling)
            };
        } else if state == SESSION_REQUIRES_ACTION || main_thread_model_frame(m) {
            self.d.frames.due = 0;
        } else {
            return;
        }
        self.touch();
    }

    pub(super) fn expire(&mut self, at: i64, to: &mut dyn Effects) {
        if self.d.frames.due == 0 || at < self.d.frames.due {
            return;
        }
        let result = self.run_result();
        self.end_run(RunEnd::Ceiling, result, to);
    }

    pub(super) fn end_run(&mut self, by: RunEnd, result: Option<Message>, to: &mut dyn Effects) {
        let frames = &mut self.d.frames;
        frames.open = false;
        frames.by_running = false;
        frames.results = 0;
        frames.result = None;
        frames.due = 0;
        frames.ended += 1;
        self.touch();
        to.run_ended(RunEnded { by, result });
        self.may_close_input(to);
    }

    pub(super) fn may_close_input(&mut self, to: &mut dyn Effects) {
        if !self.d.input_ended
            || self.d.input_closed
            || self.d.ended
            || !self.d.asks.is_empty()
            || self.waits_for_initialize()
        {
            return;
        }
        if self.d.waits_for_idle {
            if self.d.frames.open || self.d.frames.ended == 0 {
                return;
            }
        } else if self.d.string_prompt && self.d.frames.results == 0 && self.d.frames.ended == 0 {
            return;
        }
        self.close_input(to);
    }
}

fn session_state(m: &Message) -> String {
    if m.kind() != "system/session_state_changed" {
        return String::new();
    }
    Obj::lossy(m.raw.get()).text("state")
}

fn main_thread_model_frame(m: &Message) -> bool {
    if m.frame_type != "assistant" && m.frame_type != "stream_event" {
        return false;
    }
    Obj::read(m.raw.get())
        .is_some_and(|f| f.checked::<Option<String>>("parent_tool_use_id") == Some(None))
}
