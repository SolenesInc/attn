use attn_claude_sdk::claudesdk::{GetContextUsageRequest, Raw};
use attn_harness::chatlog::{self, CompactTrigger, NoticeEvent};
use attn_rt::gojson::from_json;

use super::effects::{Fx, read};
use crate::chat::{Compaction, compact_trigger, is_open};

pub(super) const COMPACTS_AT_REF: &str = "compacts-at";

/// Answers from the last reply, with no call to count tokens.
const CONTEXT_USAGE_SUMMARY: &str = "summary";

const STATUS_COMPACTING: &str = "compacting";
const COMPACT_SUCCEEDED: &str = "success";
const COMPACT_FAILED: &str = "failed";
const TRIGGER_USER: &str = "manual";

from_json! {
    struct Status {
        status: Option<String>,
        compact_result: String,
        compact_error: String,
    }

    struct Boundary {
        compact_metadata: Metadata,
    }

    struct ContextUsage {
        #[serde(rename = "autoCompactThreshold")]
        auto_compact_threshold: i64,
    }

    struct Metadata {
        trigger: String,
        pre_tokens: i64,
        post_tokens: i64,
    }
}

fn is_unsized(compaction: Option<&Compaction>) -> bool {
    compaction.is_some_and(|compaction| {
        *compaction.event() == NoticeEvent::COMPACTED && compaction.of().before == 0
    })
}

impl Fx<'_> {
    fn trigger(&self) -> CompactTrigger {
        if !self.s.compact.is_empty() {
            return self.s.compact.clone();
        }
        let turn = &self.m.turn;
        compact_trigger(turn.open, !turn.compact.is_empty())
    }

    pub(super) fn compaction_status(&mut self, raw: &str) {
        let Some(status) = read::<Status>(raw) else {
            return;
        };
        let open = is_open(self.m.tail.compaction());
        let of = chatlog::Compaction {
            trigger: self.trigger(),
            ..chatlog::Compaction::default()
        };
        if status.status.as_deref() == Some(STATUS_COMPACTING) {
            if !open {
                self.start_compaction(NoticeEvent::COMPACTING, of);
            }
        } else if status.compact_result == COMPACT_SUCCEEDED {
            self.end_compaction(NoticeEvent::COMPACTED, "");
        } else if status.compact_result == COMPACT_FAILED && open {
            self.end_compaction(NoticeEvent::COMPACTION_FAILED, &status.compact_error);
        } else if status.compact_result == COMPACT_FAILED {
            let message = status.compact_error;
            let of = chatlog::Compaction { message, ..of };
            self.start_compaction(NoticeEvent::COMPACTION_FAILED, of);
        }
    }

    pub(super) fn compact_boundary(&mut self, raw: &str) {
        let boundary: Boundary = read(raw).unwrap_or_default();
        let sizes = boundary.compact_metadata;
        let sized = |of: chatlog::Compaction| {
            let by_agent = of.trigger.is_empty() || of.trigger == CompactTrigger::FULL;
            chatlog::Compaction {
                before: sizes.pre_tokens,
                after: sizes.post_tokens,
                trigger: match sizes.trigger == TRIGGER_USER && by_agent {
                    true => CompactTrigger::REQUEST,
                    false => of.trigger,
                },
                ..of
            }
        };
        let newest = self.m.tail.compaction();
        if let Some(newest) = newest.filter(|_| is_open(newest) || is_unsized(newest)) {
            let of = sized(newest.of());
            let set = self.st.set_compaction(newest, NoticeEvent::COMPACTED, of);
            return self.m.tail.set_compaction(Some(set));
        }
        let of = chatlog::Compaction {
            trigger: self.trigger(),
            ..chatlog::Compaction::default()
        };
        self.start_compaction(NoticeEvent::COMPACTED, sized(of));
    }

    /// Asks where the agent compacts itself, after each run that the model answered. Receipt (2.1.358, claude-opus-5-6,
    /// 2026-12-31): until the model answers a process, Claude Code says 967,000, also of a chat that it then compacts at
    /// 367,000.
    pub(super) async fn ask_compacts_at(&mut self) {
        if !self.answered_run || self.st.ending() || self.st.ends_rested() {
            return;
        }
        let request = GetContextUsageRequest {
            detail: Some(CONTEXT_USAGE_SUMMARY.into()),
        };
        self.feed(self.call_core(COMPACTS_AT_REF, request.into()))
            .await;
    }

    pub(super) fn told_compacts_at(&mut self, answer: Option<&Raw>) {
        let usage = answer.and_then(|raw| read::<ContextUsage>(raw.get()));
        let at = usage.unwrap_or_default().auto_compact_threshold;
        self.set_config(|config| config.compacts_at = at);
    }

    fn end_compaction(&mut self, event: NoticeEvent, message: &str) {
        if !is_open(self.m.tail.compaction()) {
            return;
        }
        let open = self.m.tail.compaction().cloned();
        let ended = self.st.end_compaction(open, event, message);
        self.m.tail.set_compaction(ended);
    }

    pub(super) fn close_compaction(&mut self) {
        self.end_compaction(NoticeEvent::COMPACTION_FAILED, "");
    }

    pub(super) fn close_compaction_with(&mut self, message: &str) {
        self.end_compaction(NoticeEvent::COMPACTION_FAILED, message);
    }

    pub(super) fn start_compaction(&mut self, event: NoticeEvent, of: chatlog::Compaction) {
        let (end, at) = (self.end(), self.at());
        let started = self.st.start_compaction(&self.m.agent, end, at, event, of);
        self.m.compacted_in_run = true;
        self.m.tail.set_compaction(Some(started));
    }
}
