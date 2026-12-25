use serde::{Deserialize, Serialize};

use super::{Event, EventKind};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AssistantMessage {
    pub key: String,
    pub content: String,
}

/// Zero sets no limit. Go counts characters in bytes.
#[derive(Clone, Copy, Debug, Default)]
pub struct AssistantWindowLimits {
    pub max_messages: usize,
    pub max_message_chars: usize,
    pub max_total_chars: usize,
}

pub const ANNOTATABLE_WINDOW_LIMITS: AssistantWindowLimits = AssistantWindowLimits {
    max_messages: 32,
    max_message_chars: 64 * 1024,
    max_total_chars: 256 * 1024,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AssistantWindowReport {
    pub dropped_oversize: usize,
    pub largest_dropped: usize,
    pub dropped_old: usize,
    pub omitted_prefix: bool,
}

impl AssistantWindowReport {
    pub fn truncated(&self) -> bool {
        self.omitted_prefix || self.dropped_oversize > 0 || self.dropped_old > 0
    }
}

#[derive(Debug, Default)]
pub struct AssistantWindow {
    limits: AssistantWindowLimits,
    messages: Vec<AssistantMessage>,
    report: AssistantWindowReport,
}

impl AssistantWindow {
    pub fn new(limits: AssistantWindowLimits) -> AssistantWindow {
        AssistantWindow {
            limits,
            ..AssistantWindow::default()
        }
    }

    pub fn annotatable() -> AssistantWindow {
        AssistantWindow::new(ANNOTATABLE_WINDOW_LIMITS)
    }

    pub fn mark_prefix_omitted(&mut self) {
        self.report.omitted_prefix = true;
    }

    /// Whether the assistant said anything, also when it was too long to keep.
    pub fn apply(&mut self, events: &[Event]) -> bool {
        let said = |event: &&Event| event.kind == EventKind::Assistant && !event.text.is_empty();
        let mut changed = false;
        for event in events.iter().filter(said) {
            changed = true;
            let size = event.text.len();
            if self.limits.max_message_chars > 0 && size > self.limits.max_message_chars {
                self.report.dropped_oversize += 1;
                self.report.largest_dropped = self.report.largest_dropped.max(size);
                continue;
            }
            self.messages.push(AssistantMessage {
                key: event.cursor.clone(),
                content: event.text.clone(),
            });
        }
        if changed {
            self.cap();
        }
        changed
    }

    fn cap(&mut self) {
        if self.limits.max_messages > 0 {
            self.drop_old(self.messages.len().saturating_sub(self.limits.max_messages));
        }
        if self.limits.max_total_chars == 0 {
            return;
        }
        let mut total = 0;
        let newest = self.messages.iter().rev().take_while(|message| {
            total += message.content.len();
            total <= self.limits.max_total_chars
        });
        self.drop_old(self.messages.len() - newest.count());
    }

    fn drop_old(&mut self, count: usize) {
        self.report.dropped_old += count;
        self.messages.drain(..count);
    }

    pub fn snapshot(&self) -> (Vec<AssistantMessage>, AssistantWindowReport) {
        (self.messages.clone(), self.report)
    }
}
