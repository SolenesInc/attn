use std::time::{Duration, SystemTime};

use std::sync::Arc;

use crate::registry::{Locked, Monitor};

impl Locked<'_> {
    pub(crate) fn note_user_input(&mut self, terminal: &str, source: &str, data: &[u8]) -> bool {
        if !is_composer_keystroke(source, data) {
            return false;
        }
        let now = self.now();
        self.host().note_key(terminal, now);
        self.activity_at = Some(now);
        true
    }

    pub(crate) fn quiet_remaining(&self, last: Option<SystemTime>, within: Duration) -> Duration {
        let Some(last) = last else {
            return Duration::ZERO;
        };
        match self.now().duration_since(last) {
            Ok(passed) => within.saturating_sub(passed),
            Err(ahead) => within + ahead.duration(),
        }
    }
}

impl Monitor {
    pub fn note_activity(self: &Arc<Self>) {
        let mut locked = self.lock();
        locked.activity_at = Some(locked.now());
    }
}

pub fn is_user_keystroke_source(source: &str) -> bool {
    let others = [
        "agent",
        "automation",
        "attach_replay",
        "pointer",
        "response",
    ];
    !others.contains(&source)
}

pub fn is_composer_keystroke(source: &str, data: &[u8]) -> bool {
    is_user_keystroke_source(source) && user_input_edits_composer(data)
}

/// Anything but mouse reports and focus reports.
fn user_input_edits_composer(data: &[u8]) -> bool {
    let mut rest = data;
    while !rest.is_empty() {
        if rest.starts_with(b"\x1b[<") {
            let Some(end) = rest.iter().position(|byte| matches!(byte, b'M' | b'm')) else {
                return true;
            };
            rest = &rest[end + 1..];
        } else if rest.starts_with(b"\x1b[I") || rest.starts_with(b"\x1b[O") {
            rest = &rest[3..];
        } else {
            return true;
        }
    }
    false
}
