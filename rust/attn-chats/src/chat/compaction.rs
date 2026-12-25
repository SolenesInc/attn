use attn_harness::chatlog::{
    self, Add, Change, CompactTrigger, Data, Entry, Input, Notice, NoticeEvent,
};

use super::Step;

pub const COMPACT_COMMAND: &str = "/compact";

const ASKED_KEY: &str = "in/";

/// The notice of a chat's newest compaction: one per compaction, logged as it starts and set in place with how it ended.
#[derive(Clone, Debug)]
pub struct Compaction {
    pub(super) id: String,
    pub(super) notice: Notice,
}

fn compaction_prefix(agent: &str) -> String {
    format!("n/{agent}/c/")
}

/// The id of the compaction that `start_compaction_for` logs by that key.
pub(super) fn compaction_id(agent: &str, key: &str) -> String {
    compaction_prefix(agent) + key
}

pub fn is_compact_command(text: &str) -> bool {
    text.trim() == COMPACT_COMMAND
}

/// What made a compaction that starts now: idle with no run open, request in a run of /compact, and full in any other run.
pub fn compact_trigger(run_open: bool, asked: bool) -> CompactTrigger {
    match (run_open, asked) {
        (false, _) => CompactTrigger::IDLE,
        (true, true) => CompactTrigger::REQUEST,
        (true, false) => CompactTrigger::FULL,
    }
}

pub fn is_open(compaction: Option<&Compaction>) -> bool {
    compaction.is_some_and(|compaction| compaction.notice.compacting())
}

/// The input that asked for the compaction, empty when none did.
pub fn input_of(compaction: Option<&Compaction>) -> &str {
    let asked = compaction.and_then(|compaction| {
        let (_, key) = compaction.id.split_once("/c/")?;
        key.strip_prefix(ASKED_KEY)
    });
    asked.unwrap_or_default()
}

impl Compaction {
    /// The compaction that the entry logged for the agent, so a chat brought up from the log knows the newest.
    pub fn recover(agent: &str, entry: &Entry) -> Option<Compaction> {
        match &*entry.data {
            Data::Notice(notice)
                if notice.compaction.is_some()
                    && entry.id.starts_with(&compaction_prefix(agent)) =>
            {
                Some(Compaction {
                    id: entry.id.clone(),
                    notice: notice.clone(),
                })
            }
            _ => None,
        }
    }

    pub fn event(&self) -> &NoticeEvent {
        &self.notice.event
    }

    pub fn of(&self) -> chatlog::Compaction {
        self.notice.compaction.clone().unwrap_or_default()
    }

    fn becoming(&self, event: NoticeEvent, of: chatlog::Compaction) -> Compaction {
        Compaction {
            id: self.id.clone(),
            notice: Notice {
                event,
                compaction: Some(of),
                ..self.notice.clone()
            },
        }
    }

    fn set(&self) -> Change {
        Change::Set {
            id: self.id.clone(),
            data: Data::Notice(self.notice.clone()),
        }
    }

    pub(super) fn failed(&self, message: &str) -> Change {
        let of = chatlog::Compaction {
            message: message.into(),
            ..self.of()
        };
        self.becoming(NoticeEvent::COMPACTION_FAILED, of).set()
    }
}

impl Step {
    /// Logs a compaction notice for the line of the agent's journal that ends at that place.
    pub fn start_compaction(
        &mut self,
        agent: &str,
        end: i64,
        at: i64,
        event: NoticeEvent,
        of: chatlog::Compaction,
    ) -> Compaction {
        self.start_compaction_for(agent, &end.to_string(), at, event, of)
    }

    pub fn start_compaction_for(
        &mut self,
        agent: &str,
        key: &str,
        at: i64,
        event: NoticeEvent,
        of: chatlog::Compaction,
    ) -> Compaction {
        let started = Compaction {
            id: compaction_id(agent, key),
            notice: Notice {
                event,
                compaction: Some(of),
                at,
                ..Notice::default()
            },
        };
        self.change(Change::Add(Add {
            id: started.id.clone(),
            data: Data::Notice(started.notice.clone()),
        }));
        started
    }

    /// Logs the compaction that the input asks the agent for.
    pub fn start_asked_compaction(
        &mut self,
        agent: &str,
        input: &Input,
        before: i64,
        at: i64,
    ) -> Compaction {
        let of = chatlog::Compaction {
            trigger: input.compact.clone(),
            before,
            ..chatlog::Compaction::default()
        };
        let key = [ASKED_KEY, &input.id].concat();
        self.start_compaction_for(agent, &key, at, NoticeEvent::COMPACTING, of)
    }

    pub fn set_compaction(
        &mut self,
        compaction: &Compaction,
        event: NoticeEvent,
        of: chatlog::Compaction,
    ) -> Compaction {
        let set = compaction.becoming(event, of);
        self.change(set.set());
        set
    }

    /// Ends an open compaction, and leaves one that ended as it is.
    pub fn end_compaction(
        &mut self,
        compaction: Option<Compaction>,
        event: NoticeEvent,
        message: &str,
    ) -> Option<Compaction> {
        let open = compaction?;
        if !open.notice.compacting() {
            return Some(open);
        }
        let of = chatlog::Compaction {
            message: message.into(),
            ..open.of()
        };
        Some(self.set_compaction(&open, event, of))
    }
}
