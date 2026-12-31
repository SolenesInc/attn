//! What the server of a profile says that its conversations and programs do.

use std::collections::HashMap;

use super::wire_v2::{ServerMessage, Subject, Work};

#[derive(Default)]
pub(super) struct Registry {
    is_full: bool,
    work: HashMap<Subject, Work>,
    unreadable: HashMap<Subject, String>,
}

impl Registry {
    pub(super) fn take(&mut self, message: ServerMessage) {
        if message.full {
            *self = Registry {
                is_full: true,
                ..Registry::default()
            };
        }
        for subject in message.removed {
            self.work.remove(&subject);
            self.unreadable.remove(&subject);
        }
        for work in message.changed {
            self.unreadable.remove(&work.subject);
            self.work.insert(work.subject, work);
        }
        for unreadable in message.unreadable {
            self.unreadable.insert(unreadable.subject, unreadable.why);
        }
    }

    pub(super) fn is_full(&self) -> bool {
        self.is_full
    }

    pub(super) fn has_active_work(&self) -> bool {
        self.work.values().any(|work| work.phase.is_active())
    }

    /// The conversations that go on, or a program of which does, with the last entry that each has.
    pub(super) fn active_conversations(&self) -> HashMap<i64, Option<i64>> {
        let active = self.work.values().filter(|work| work.phase.is_active());
        active
            .map(|work| match work.subject {
                Subject::Conversation(id) => id,
                Subject::Program(_) => work.owner,
            })
            .map(|id| (id, self.last_entry(id)))
            .collect()
    }

    pub(super) fn last_entry(&self, conversation: i64) -> Option<i64> {
        let work = self.work.get(&Subject::Conversation(conversation));
        work.and_then(|work| work.last_entry)
    }

    pub(super) fn has(&self, conversation: i64) -> bool {
        let subject = Subject::Conversation(conversation);
        self.work.contains_key(&subject) || self.unreadable.contains_key(&subject)
    }

    pub(super) fn unreadable(&self, conversation: i64) -> Option<&str> {
        let subject = Subject::Conversation(conversation);
        self.unreadable.get(&subject).map(String::as_str)
    }

    /// Whether the conversation is one of that chat. A new database gives the numbers of an old one to other chats.
    pub(super) fn is_of(&self, conversation: i64, chat: &str) -> bool {
        let subject = Subject::Conversation(conversation);
        let holds = |work: &Work| work.session.as_deref() == Some(chat);
        self.work.get(&subject).is_some_and(holds) || self.unreadable.contains_key(&subject)
    }

    pub(super) fn is_archived(&self, conversation: i64) -> bool {
        let subject = Subject::Conversation(conversation);
        self.work.get(&subject).is_some_and(|work| work.archived)
    }

    pub(super) fn programs_of(&self, conversation: i64) -> Vec<i64> {
        let owned = self.work.values().filter(|work| work.owner == conversation);
        owned
            .filter_map(|work| match work.subject {
                Subject::Program(program) => Some(program),
                Subject::Conversation(_) => None,
            })
            .collect()
    }

    /// Who waits for the decision on that call, of the conversation and its programs, and with which task.
    pub(super) fn holder(&self, conversation: i64, call: &str) -> Option<(Subject, i64)> {
        let own = Subject::Conversation(conversation);
        let theirs = self.work.values().filter(|work| {
            let is_program = matches!(work.subject, Subject::Program(_));
            work.subject == own || (is_program && work.owner == conversation)
        });
        theirs
            .flat_map(|work| work.holds.iter().map(|hold| (work.subject, hold)))
            .find(|(_, hold)| hold.call == call)
            .map(|(subject, hold)| (subject, hold.task))
    }
}
