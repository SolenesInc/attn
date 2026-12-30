use attn_harness::chatlog::{self, End, NoticeEvent, Outcome};
use attn_network::acp::{
    COMPACTION_CANCELLED, COMPACTION_COMPLETED, COMPACTION_FAILED, ClientCapabilities,
    ClientSessionCapabilities, CompactionUpdate, Empty, Implementation, InitializeParams,
    PROTOCOL_VERSION,
};

use super::handler::Fx;
use crate::chat::{Compaction, Received, compact_trigger, is_open};

const PI_COMPACT_ERROR: &str = "pi compact failed: ";
const ACP_ERROR: &str = "acp: error ";
const NO_REASON: &str = "compaction failed";

pub(super) fn client_capabilities() -> ClientCapabilities {
    ClientCapabilities {
        session: Some(ClientSessionCapabilities {
            compaction: Some(Empty {}),
            cursors: Some(Empty {}),
            rewind: Some(Empty {}),
        }),
        ..ClientCapabilities::default()
    }
}

pub(super) fn initialize(client_capabilities: ClientCapabilities) -> InitializeParams {
    InitializeParams {
        protocol_version: PROTOCOL_VERSION,
        client_capabilities,
        client_info: Some(Implementation {
            name: "attn".into(),
            version: "1".into(),
            ..Implementation::default()
        }),
    }
}

/// The agent's own words for why it did not compact.
fn failure_message(message: &str) -> &str {
    if let Some((_, said)) = message.split_once(PI_COMPACT_ERROR) {
        return said.trim();
    }
    let coded = message.strip_prefix(ACP_ERROR);
    let said = coded.and_then(|coded| coded.split_once(": "));
    said.map_or(message, |(_, said)| said).trim()
}

fn or_no_reason(why: String) -> String {
    match why.is_empty() {
        true => NO_REASON.into(),
        false => why,
    }
}

impl Fx<'_> {
    pub(super) fn before_tokens(&self) -> i64 {
        let used = self.h.usage.as_ref().map_or(0, |usage| usage.used);
        match used > 0 {
            true => used,
            false => self.h.seen.last_used,
        }
    }

    fn end_compaction(&mut self, event: NoticeEvent, message: &str) {
        let newest = self.h.tail.compaction().cloned();
        let ended = self.st.end_compaction(newest, event, message);
        self.h.tail.set_compaction(ended);
    }

    pub(super) fn close_compaction(&mut self) {
        self.end_compaction(NoticeEvent::COMPACTION_FAILED, "");
    }

    pub(super) fn compaction_update(&mut self, update: &CompactionUpdate, got: &Received) {
        let turn = &mut self.h.turn;
        if turn.open {
            turn.reported_compaction = true;
        }
        if !is_open(self.h.tail.compaction()) {
            let turn = &self.h.turn;
            let trigger = match turn.open && !turn.compact.is_empty() {
                true => turn.compact.clone(),
                false => compact_trigger(turn.open, false),
            };
            let of = chatlog::Compaction {
                trigger,
                before: self.before_tokens(),
                ..chatlog::Compaction::default()
            };
            let (agent, event) = (&self.h.agent, NoticeEvent::COMPACTING);
            let started = self.st.start_compaction(agent, got.end, got.at, event, of);
            self.h.tail.set_compaction(Some(started));
        }
        match &update.status[..] {
            COMPACTION_COMPLETED => {
                self.end_compaction(NoticeEvent::COMPACTED, "");
                (self.h.seen.awaiting_size, self.h.seen.last_used) = (true, 0);
                self.h.usage = None;
                self.compacted_instructions();
            }
            COMPACTION_FAILED | COMPACTION_CANCELLED => {
                self.end_compaction(NoticeEvent::COMPACTION_FAILED, &update.error);
            }
            _ => {}
        }
    }

    /// Ends the compaction of a run of /compact with the run. The run itself ends answered, as its notice says the rest.
    pub(super) fn finish_compact_run(&mut self, mut end: End) -> End {
        let answered = end.outcome == Outcome::ANSWERED;
        let mut failed = end.clone();
        if let Some(failure) = &mut failed.failure {
            failure.details = failure_message(&failure.details).into();
        }
        let why = failed.why();
        if is_open(self.h.tail.compaction()) {
            if answered {
                self.end_compaction(NoticeEvent::COMPACTED, "");
                (self.h.usage, self.h.seen.last_used) = (None, 0);
                self.compacted_instructions();
                end.context = None;
            } else {
                self.end_compaction(NoticeEvent::COMPACTION_FAILED, &why);
            }
        }
        if !self.h.turn.compact_input.is_empty() {
            let has_failed =
                |compaction: &&Compaction| *compaction.event() == NoticeEvent::COMPACTION_FAILED;
            let failed = match self.h.tail.compaction().filter(has_failed) {
                Some(failed) => or_no_reason(failed.of().message),
                None if !answered => or_no_reason(why),
                None => String::new(),
            };
            self.st.compacted(&self.h.turn.compact_input, &failed);
        }
        if !answered && end.outcome != Outcome::INTERRUPTED && !end.compact_has_own_fix() {
            (end.outcome, end.not_started) = (Outcome::ANSWERED, false);
            end.failure = None;
        }
        end
    }

    /// Adds the size that the agent says after it compacted.
    pub(super) fn compacted_to(&mut self, used: i64) {
        let newest = self.h.tail.compaction();
        if !self.h.seen.awaiting_size || is_open(newest) {
            return;
        }
        let Some(newest) = newest else {
            return;
        };
        let of = chatlog::Compaction {
            after: used,
            ..newest.of()
        };
        let set = self.st.set_compaction(newest, NoticeEvent::COMPACTED, of);
        self.h.tail.set_compaction(Some(set));
        self.h.seen.awaiting_size = false;
    }

    fn compacted_instructions(&mut self) {
        let mut applied = self.st.applied.clone();
        if self.h.reloads_at_compaction() {
            applied.instructed = true;
            applied.instructions_version = applied.instructions_loaded;
        } else if applied.instructions_in_session {
            return;
        } else {
            applied.instructed = false;
        }
        self.st.set_applied(applied);
    }

    /// Notes the compaction that a prompt of /compact starts.
    pub(super) fn asked_compaction(&mut self, input: &chatlog::Input, at: i64) {
        let before = self.before_tokens();
        self.h.usage = None;
        let agent = &self.h.agent;
        let started = self.st.start_asked_compaction(agent, input, before, at);
        self.h.tail.set_compaction(Some(started));
    }
}

#[cfg(test)]
mod tests {
    use super::failure_message;

    #[test]
    fn a_failed_compaction_says_the_agents_own_words() {
        for (message, said) in [
            ("acp: error -32603: Internal error", "Internal error"),
            (
                "acp: error -32603: pi compact failed: Nothing to compact ",
                "Nothing to compact",
            ),
            ("acp: error without a code", "acp: error without a code"),
            (" the agent ended ", "the agent ended"),
            ("", ""),
        ] {
            assert_eq!(failure_message(message), said, "{message:?}");
        }
    }
}
