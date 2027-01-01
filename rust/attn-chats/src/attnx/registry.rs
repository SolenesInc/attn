//! What the server of a profile says that its conversations and programs do.

use std::collections::{HashMap, HashSet};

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

    pub(super) fn conversation(&self, id: i64) -> Option<&Work> {
        self.work.get(&Subject::Conversation(id))
    }

    pub(super) fn conversations(&self) -> Vec<i64> {
        let subjects = self.work.keys();
        subjects
            .filter_map(|subject| match subject {
                Subject::Conversation(id) => Some(*id),
                Subject::Program(_) => None,
            })
            .collect()
    }

    pub(super) fn conversations_of(&self, session: &str) -> Vec<i64> {
        let own = self
            .work
            .values()
            .filter(|work| work.session.as_deref() == Some(session));
        own.filter_map(|work| match work.subject {
            Subject::Conversation(id) => Some(id),
            Subject::Program(_) => None,
        })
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
        self.conversation(conversation)
            .is_some_and(|work| work.archived)
    }

    pub(super) fn archived(&self) -> HashSet<i64> {
        let all = self.conversations().into_iter();
        all.filter(|id| self.is_archived(*id)).collect()
    }

    /// The sessions of the agents above, the nearest first.
    pub(super) fn sessions_above(&self, work: &Work) -> Vec<String> {
        let owner = |work: &&Work| {
            let is_root = work.subject == Subject::Conversation(work.owner);
            self.conversation(work.owner).filter(|_| !is_root)
        };
        let above = std::iter::successors(owner(&work), owner);
        above.filter_map(|above| above.session.clone()).collect()
    }

    /// What to call the archived conversation from now on, when another agent took its name meanwhile.
    pub(super) fn new_name_for(&self, conversation: i64) -> Option<String> {
        let own = self.conversation(conversation)?;
        let is_taken = |name: &str| {
            self.work.values().any(|work| {
                let is_other =
                    matches!(work.subject, Subject::Conversation(id) if id != conversation);
                is_other && !work.archived && work.root == own.root && work.title == name
            })
        };
        let mut names = (2..).map(|n| format!("{} {n}", own.title));
        is_taken(&own.title).then(|| names.find(|name| !is_taken(name)))?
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

    /// The program of the conversation that the call started, while it runs.
    pub(super) fn program_of(&self, conversation: i64, call: &str) -> Option<i64> {
        let owned = self.work.values().filter(|work| work.owner == conversation);
        owned
            .filter(|work| {
                let origin = work.origin.as_ref();
                origin.is_some_and(|of| format!("{}/{}", of.generation, of.call) == call)
            })
            .find_map(|work| match work.subject {
                Subject::Program(program) => Some(program),
                Subject::Conversation(_) => None,
            })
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
