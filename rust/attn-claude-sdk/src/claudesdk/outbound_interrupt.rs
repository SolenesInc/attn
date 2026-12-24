use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::opt::parse_object;
use super::opt::{Raw, is_false, is_zero, parse, present_raw, raw, zero};
use super::{Effects, Error, Event, OutboundRequest, PendingCall, Request, State, control_request};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InterruptState {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub start: i64,
    #[serde(
        deserialize_with = "present_raw",
        skip_serializing_if = "Option::is_none"
    )]
    pub line: Option<Raw>,
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_zero")]
    pub due: i64,
}

impl InterruptState {
    pub(super) fn is_zero(&self) -> bool {
        self.start == 0 && self.line.is_none() && self.due == 0
    }
}

/// How long an interrupt made before the initialize answer waits before it is written. The reference wrote it 0.74 ms
/// after initialize in interrupt/before-answer, and its close() in the same JavaScript turn dropped it in
/// interrupt/before-close-at-start; the CLI answered initialize 89 to 161 ms after it started in the interrupt
/// recordings, so 10 ms still lands before the answer and leaves a driver's close() room to come first.
pub const INTERRUPT_WRITE_DELAY: Duration = Duration::from_millis(10);

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct InterruptOptions {
    #[serde(deserialize_with = "zero", skip_serializing_if = "is_false")]
    pub cancel_queued: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
pub struct InterruptRequest {
    #[serde(skip_serializing_if = "is_false")]
    pub cancel_queued: bool,
}

impl OutboundRequest for InterruptRequest {
    const SUBTYPE: &'static str = "interrupt";
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct StopTaskRequest {
    pub task_id: String,
}

impl OutboundRequest for StopTaskRequest {
    const SUBTYPE: &'static str = "stop_task";
}

pub(super) fn call_interrupt(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let options = match args.first() {
        Some(options) => parse_object::<InterruptOptions>(options.get()).map_err(|e| {
            Error::Other(format!("claudesdk: interrupt takes an options object: {e}"))
        })?,
        None => InterruptOptions::default(),
    };
    let request: Request = InterruptRequest {
        cancel_queued: options.cancel_queued,
    }
    .into();
    if s.d.control.answered {
        s.call(reference.into(), request, to);
        return Ok(());
    }
    let id = s.mint();
    let line = control_request(&id, &request.body());
    s.d.calls.push(PendingCall {
        id,
        reference: reference.into(),
        redeliver: false,
    });
    if s.waits_for_initialize() || s.d.interrupt.line.is_some() {
        s.hold(&line);
    } else {
        s.d.interrupt.line = raw(line);
        s.d.interrupt.due =
            s.d.interrupt
                .start
                .wrapping_add(INTERRUPT_WRITE_DELAY.as_nanos() as i64);
    }
    s.touch();
    Ok(())
}

impl State {
    pub(super) fn write_interrupt(&mut self, event: &Event, to: &mut dyn Effects) {
        let Some(line) = self.d.interrupt.line.clone() else {
            return;
        };
        match event {
            Event::Close { .. } | Event::Abort { .. } => {}
            Event::Tick { at } if *at < self.d.interrupt.due => return,
            _ => self.write(to, line.get()),
        }
        self.d.interrupt.line = None;
        self.d.interrupt.due = 0;
        self.touch();
    }
}

pub(super) fn call_stop_task(
    s: &mut State,
    reference: &str,
    args: &[Raw],
    to: &mut dyn Effects,
) -> Result<(), Error> {
    let task_id = match args.first() {
        Some(id) => parse::<Option<String>>(id.get())
            .map_err(|e| Error::Other(format!("claudesdk: stopTask takes a task id string: {e}")))?
            .unwrap_or_default(),
        None => String::new(),
    };
    s.call(reference.into(), StopTaskRequest { task_id }.into(), to);
    Ok(())
}
