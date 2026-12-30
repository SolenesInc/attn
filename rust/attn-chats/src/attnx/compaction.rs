use attn_harness::chatlog::{self, CompactTrigger, End, NoticeEvent, Outcome};

use super::stream::{Stream, StreamStep};
use super::wire::Item;
use crate::chat::{Compaction, input_of};

const ASKED: &str = "manual";
pub(super) const COMPACTED: &str = "compacted";
pub(super) const NOTHING_TO_COMPACT: &str = "nothingToCompact";

impl StreamStep<'_> {
    pub(super) async fn compaction(&mut self, id: &str, item: &Item) {
        let asked = item.reason == ASKED;
        if asked {
            self.state.sending.retain(|sending| !sending.compacts);
        }
        let known = self.compaction_of(id, asked).await;
        let is_done = |of: &Compaction| *of.event() == NoticeEvent::COMPACTED;
        if known.as_ref().is_some_and(is_done) {
            return;
        }
        self.began();
        let shown = known.unwrap_or_else(|| {
            let of = chatlog::Compaction {
                trigger: match asked {
                    true => CompactTrigger::REQUEST,
                    false => CompactTrigger::FULL,
                },
                ..chatlog::Compaction::default()
            };
            let (session, at) = (self.ctx.session, self.at());
            let event = NoticeEvent::COMPACTING;
            self.st.start_compaction_for(session, id, at, event, of)
        });
        let of = shown.of();
        let (event, of) = match &item.end[..] {
            "" => {
                let message = String::new();
                let of = chatlog::Compaction { message, ..of };
                (NoticeEvent::COMPACTING, of)
            }
            COMPACTED => {
                let of = chatlog::Compaction {
                    before: item.before,
                    after: item.after,
                    message: String::new(),
                    ..of
                };
                (NoticeEvent::COMPACTED, of)
            }
            _ => {
                let message = item.why.clone();
                let of = chatlog::Compaction { message, ..of };
                (NoticeEvent::COMPACTION_FAILED, of)
            }
        };
        let shown = match event == *shown.event() {
            true => shown,
            false => self.st.set_compaction(&shown, event, of),
        };
        self.stream.tail.set_compaction(Some(shown));
    }

    async fn compaction_of(&mut self, id: &str, asked: bool) -> Option<Compaction> {
        let tail = &self.stream.tail;
        if asked && !self.stream.turn.compact_input.is_empty() {
            return tail.compaction().cloned();
        }
        let known = tail
            .compaction_for(&self.stream.chat, self.ctx.session, id)
            .await;
        known.unwrap_or_else(|err| {
            self.fail(err);
            None
        })
    }

    /// Ends the open compaction with the run. A run of /compact itself ends answered, as its notice says the rest.
    pub(super) fn settle_compaction(&mut self, mut end: End) -> End {
        let newest = self.stream.tail.compaction().cloned();
        let (failed, why) = (NoticeEvent::COMPACTION_FAILED, end.why());
        let settled = self.st.end_compaction(newest, failed, &why);
        let asked = &self.stream.turn.compact_input;
        if !asked.is_empty() {
            let is_done = |of: &&Compaction| *of.event() == NoticeEvent::COMPACTED;
            let failed = match settled.as_ref().filter(is_done) {
                Some(_) => String::new(),
                None => {
                    let message = settled.as_ref().map(|settled| settled.of().message);
                    let message = message.filter(|message| !message.is_empty());
                    message.unwrap_or_else(|| "compaction failed".into())
                }
            };
            self.st.compacted(asked, &failed);
            if end.outcome != Outcome::ANSWERED
                && end.outcome != Outcome::INTERRUPTED
                && !end.compact_has_own_fix()
            {
                (end.outcome, end.not_started) = (Outcome::ANSWERED, false);
                end.stop_reason.clear();
                end.failure = None;
            }
        }
        self.stream.tail.set_compaction(settled);
        end
    }

    pub(super) fn refuse_compactions(&mut self, why: &str) {
        for input in self.stored.iter().filter(|input| !input.compact.is_empty()) {
            self.st.compacted(&input.id, why);
        }
    }
}

impl Stream {
    /// Opens the run of a /compact again that no end follows in the log.
    pub(super) fn reopen_asked_compaction(&mut self) {
        let newest = self.tail.compaction();
        let asked = input_of(newest);
        if self.turn.open || !self.compacting || asked.is_empty() {
            return;
        }
        self.turn.reopen();
        self.turn.compact = newest.map(|newest| newest.of().trigger).unwrap_or_default();
        self.turn.compact_input = asked.into();
    }
}
