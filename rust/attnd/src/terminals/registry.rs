use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};

use attn_rt::{KeyedGuard, KeyedLocks, clock};
use attn_store::TerminalBinding;
use attn_terminals::pty::TerminalTheme;
use parking_lot::Mutex;

use super::pty_size_owner::{PtySize, TerminalSizes};

const ENDING_GRACE: Duration = Duration::from_secs(60);

fn now() -> SystemTime {
    clock::process().wall()
}

struct Shown {
    binding: TerminalBinding,
    order: u64,
}

#[derive(Default)]
struct Registry {
    by_id: HashMap<String, Shown>,
    titles: HashMap<String, String>,
    started: HashMap<String, SystemTime>,
    shown: u64,
    ending: HashMap<String, (String, SystemTime)>,
    expected: HashMap<String, String>,
    stops: HashSet<String>,
}

#[derive(Default)]
pub struct Terminals {
    mu: Mutex<Registry>,
    ends: KeyedLocks<String>,
    pub(super) sizes: TerminalSizes,
    pub(super) theme: Mutex<TerminalTheme>,
}

pub struct Exiting {
    pub session: String,
    pub bound: bool,
}

impl Terminals {
    /// Held while the end of a session's terminal is settled.
    pub async fn lock_end(&self, session: String) -> KeyedGuard<String> {
        self.ends.lock(session).await
    }

    pub fn owned_size(&self, terminal: &str) -> Option<PtySize> {
        self.sizes.owned(terminal)
    }

    pub fn theme(&self) -> TerminalTheme {
        self.theme.lock().clone()
    }

    pub fn sync(&self, bindings: &[TerminalBinding]) {
        let mut registry = self.mu.lock();
        for binding in bindings {
            registry.expected.remove(&binding.terminal_id);
            let shown = registry.by_id.get(&binding.terminal_id);
            let known = shown.filter(|shown| shown.binding.session_id == binding.session_id);
            let order = known.map_or(registry.shown + 1, |shown| shown.order);
            registry.shown = registry.shown.max(order);
            let binding = binding.clone();
            let shown = Shown { binding, order };
            registry
                .by_id
                .insert(shown.binding.terminal_id.clone(), shown);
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
            if let Some(shown) = registry.by_id.remove(&id) {
                registry.started.remove(&id);
                registry.ending.insert(id, (shown.binding.session_id, at));
            }
        }
    }

    /// Every binding, by its terminal's id.
    pub fn bindings(&self) -> Vec<TerminalBinding> {
        let registry = self.mu.lock();
        let shown = registry.by_id.values();
        let mut bindings: Vec<_> = shown.map(|shown| shown.binding.clone()).collect();
        bindings.sort_by(|a, b| a.terminal_id.cmp(&b.terminal_id));
        bindings
    }

    pub fn showing(&self, terminal: &str) -> Option<String> {
        let registry = self.mu.lock();
        registry
            .by_id
            .get(terminal)
            .map(|shown| &shown.binding.session_id)
            .or_else(|| registry.expected.get(terminal))
            .cloned()
    }

    /// The sessions that one of these terminals shows.
    pub fn showing_any(&self, live: &HashSet<String>) -> HashSet<String> {
        let registry = self.mu.lock();
        let bound = registry.by_id.iter();
        let bound = bound.map(|(id, shown)| (id, &shown.binding.session_id));
        let shows = bound.chain(registry.expected.iter());
        let shows = shows.filter(|(id, _)| live.contains(*id));
        shows.map(|(_, session)| session.clone()).collect()
    }

    /// The session of a terminal that is shown, expected or ending.
    pub fn owner(&self, terminal: &str) -> Option<String> {
        self.showing(terminal).or_else(|| {
            let registry = self.mu.lock();
            registry
                .ending
                .get(terminal)
                .map(|(owner, _)| owner.clone())
        })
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
            .filter(|(_, shown)| shown.binding.session_id == session)
            .map(|(id, shown)| (id, shown.order))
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
            .map(|shown| &shown.binding.session_id)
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
