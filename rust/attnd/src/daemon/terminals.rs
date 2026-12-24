use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;

use crate::store::{TerminalBinding, now};

const ENDING_GRACE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Registry {
    by_id: HashMap<String, (String, u64)>,
    titles: HashMap<String, String>,
    started: HashMap<String, SystemTime>,
    shown: u64,
    ending: HashMap<String, (String, SystemTime)>,
    expected: HashMap<String, String>,
    stops: HashSet<String>,
}

#[derive(Default)]
pub struct TerminalRegistry {
    mu: Mutex<Registry>,
}

pub struct Exiting {
    pub session: String,
    pub bound: bool,
}

impl TerminalRegistry {
    pub fn sync(&self, bindings: &[TerminalBinding]) {
        let mut registry = self.mu.lock();
        for binding in bindings {
            registry.expected.remove(&binding.terminal_id);
            if registry
                .by_id
                .get(&binding.terminal_id)
                .is_none_or(|(session, _)| *session != binding.session_id)
            {
                registry.shown += 1;
                let shown = registry.shown;
                registry.by_id.insert(
                    binding.terminal_id.clone(),
                    (binding.session_id.clone(), shown),
                );
            }
        }
        let at = now();
        let gone: Vec<String> = registry
            .by_id
            .keys()
            .filter(|id| !bindings.iter().any(|binding| binding.terminal_id == **id))
            .cloned()
            .collect();
        registry
            .ending
            .retain(|_, (_, ended)| at.duration_since(*ended).unwrap_or_default() <= ENDING_GRACE);
        for id in gone {
            if let Some((session, _)) = registry.by_id.remove(&id) {
                registry.started.remove(&id);
                registry.ending.insert(id, (session, at));
            }
        }
    }

    pub fn showing(&self, terminal: &str) -> Option<String> {
        let registry = self.mu.lock();
        registry
            .by_id
            .get(terminal)
            .map(|(session, _)| session)
            .or_else(|| registry.expected.get(terminal))
            .cloned()
    }

    pub fn expect(&self, terminal: &str, session: &str) {
        let mut registry = self.mu.lock();
        if !registry.by_id.contains_key(terminal) {
            registry.expected.insert(terminal.into(), session.into());
        }
    }

    pub fn unexpect(&self, terminal: &str) {
        self.mu.lock().expected.remove(terminal);
    }

    pub fn note_started(&self, terminal: &str) {
        let mut registry = self.mu.lock();
        if registry.by_id.contains_key(terminal) || registry.expected.contains_key(terminal) {
            registry.started.insert(terminal.into(), now());
        }
    }

    pub fn started_after(&self, session: &str, cutoff: SystemTime) -> bool {
        let shown = self.of(session);
        let registry = self.mu.lock();
        shown.iter().any(|terminal| {
            registry
                .started
                .get(terminal)
                .is_some_and(|at| *at > cutoff)
        })
    }

    pub fn of(&self, session: &str) -> Vec<String> {
        let registry = self.mu.lock();
        let mut bound: Vec<(&String, u64)> = registry
            .by_id
            .iter()
            .filter(|(_, (shows, _))| shows == session)
            .map(|(id, (_, shown))| (id, *shown))
            .collect();
        bound.sort_by_key(|(_, shown)| std::cmp::Reverse(*shown));
        let expected = registry
            .expected
            .iter()
            .filter(|(_, shows)| *shows == session)
            .map(|(id, _)| id);
        bound
            .into_iter()
            .map(|(id, _)| id)
            .chain(expected)
            .cloned()
            .collect()
    }

    pub fn note_ending(&self, terminal: &str, session: &str) {
        self.mu
            .lock()
            .ending
            .insert(terminal.into(), (session.into(), now()));
    }

    pub fn is_ending(&self, terminal: &str) -> bool {
        self.mu.lock().ending.contains_key(terminal)
    }

    pub fn forget_ending(&self, terminal: &str) {
        self.mu.lock().ending.remove(terminal);
    }

    /// The exit that comes next is one the user asked for.
    pub fn note_stop(&self, terminal: &str) {
        self.mu.lock().stops.insert(terminal.into());
    }

    pub fn take_stop(&self, terminal: &str) -> bool {
        self.mu.lock().stops.remove(terminal)
    }

    pub fn take_exiting(&self, terminal: &str) -> Option<Exiting> {
        let mut registry = self.mu.lock();
        let ending = registry.ending.remove(terminal);
        let bound = registry
            .by_id
            .get(terminal)
            .map(|(session, _)| session)
            .or_else(|| registry.expected.get(terminal))
            .cloned();
        match (bound, ending) {
            (Some(session), _) => Some(Exiting {
                session,
                bound: true,
            }),
            (None, Some((session, _))) => Some(Exiting {
                session,
                bound: false,
            }),
            (None, None) => None,
        }
    }

    pub fn set_title(&self, terminal: &str, title: String) {
        self.mu.lock().titles.insert(terminal.into(), title);
    }

    pub fn forget_title(&self, terminal: &str) {
        self.mu.lock().titles.remove(terminal);
    }
}
