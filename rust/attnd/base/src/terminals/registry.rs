use std::collections::HashSet;
use std::time::{Duration, SystemTime};

use attn_rt::{KeyedGuard, clock};
use attn_store::TerminalBinding;
use attn_terminals::pty::TerminalTheme;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::terminals::pty_size_owner::{ClientId, PtySize};
use attnd_state::terminals::registry::{
    Ending, Registry, Shown, TerminalHolder, Terminals, ViewMark,
};

/// Go's own number, unmeasured there too.
const ENDING_GRACE: Duration = Duration::from_mins(1);

pub fn now() -> SystemTime {
    clock::process().wall()
}

#[methods]
impl TerminalHolder {
    pub fn holds(&self) -> bool {
        *self != TerminalHolder::default()
    }
}

#[methods]
impl Registry {
    fn end(&mut self, terminal: String, ending: Ending) {
        let passed = |old: &Ending| ending.at.duration_since(old.at).unwrap_or_default();
        self.ending.retain(|_, old| passed(old) <= ENDING_GRACE);
        self.ending.insert(terminal, ending);
    }
}

/// Whose terminal has exited, or is about to.
pub struct Exiting {
    pub session: String,
    pub copied: bool,
    /// False once the session has let the terminal go.
    pub bound: bool,
}

#[methods]
impl Terminals {
    /// Held while the end of a session's terminal is settled.
    pub async fn lock_end(&self, session: String) -> KeyedGuard<String> {
        self.ends.lock(session).await
    }

    pub fn owned_size(&self, terminal: &str) -> Option<PtySize> {
        self.sizes.owned(terminal)
    }

    /// The client's size is the terminal's from its start, unless another client has it already.
    pub fn claim_size(&self, client: ClientId, terminal: &str, size: PtySize) {
        self.sizes.request(client, terminal, size);
    }

    pub fn theme(&self) -> TerminalTheme {
        self.theme.lock().clone()
    }

    pub fn sync(&self, bindings: &[TerminalBinding]) {
        let mut registry = self.mu.lock();
        let registry = &mut *registry;
        let mut bound = HashSet::new();
        for binding in bindings {
            let (id, session) = (
                binding.terminal_id.trim(),
                binding.session_id.as_str().trim(),
            );
            if id.is_empty() || session.is_empty() {
                continue;
            }
            bound.insert(id);
            let expected = registry.expected.remove(id);
            let shown = registry.by_id.entry(id.into()).or_default();
            if shown.session != session {
                registry.shown += 1;
                shown.session = session.into();
                shown.order = registry.shown;
                (shown.started, shown.started_from) = expected
                    .map(|expected| (expected.started, expected.started_from))
                    .unwrap_or_default();
            }
            shown.copied = binding.copied;
            shown.holder = TerminalHolder {
                ask: binding.ask_id.clone(),
                move_check: binding.move_check.clone(),
                chat_sign_in: binding.chat_sign_in.agent.clone(),
            };
        }
        let at = now();
        let gone = registry.by_id.extract_if(|id, _| !bound.contains(&id[..]));
        for (id, shown) in gone.collect::<Vec<_>>() {
            let Shown {
                session, copied, ..
            } = shown;
            let ending = Ending {
                session,
                copied,
                at,
            };
            registry.end(id, ending);
        }
    }

    pub fn holder(&self, terminal: &str) -> TerminalHolder {
        let registry = self.mu.lock();
        let shown = registry.by_id.get(terminal);
        shown.map(|shown| shown.holder.clone()).unwrap_or_default()
    }

    pub fn is_move_check(&self, terminal: &str) -> bool {
        !self.holder(terminal.trim()).move_check.is_empty()
    }

    pub fn has_move_check_session(&self, session: &str) -> bool {
        let session = session.trim();
        let registry = self.mu.lock();
        let mut shown = registry.by_id.values();
        shown.any(|shown| shown.session == session && !shown.holder.move_check.is_empty())
    }

    /// Whether an ask, a check of a home's move or a sign-in holds every terminal of the session.
    pub fn held_in_place_of_panes(&self, session: &str) -> bool {
        let terminals = self.of(session);
        !terminals.is_empty() && terminals.iter().all(|id| self.holder(id).holds())
    }

    pub fn showing(&self, terminal: &str) -> Option<String> {
        let registry = self.mu.lock();
        match registry.by_id.get(terminal) {
            Some(shown) => Some(shown.session.clone()),
            None => Some(registry.expected.get(terminal)?.session.clone()),
        }
    }

    /// The sessions that one of these terminals shows.
    pub fn showing_any(&self, live: &HashSet<String>) -> HashSet<String> {
        let shown = live.iter().filter_map(|terminal| self.showing(terminal));
        shown.collect()
    }

    /// The session that shows the terminal, or the one that just let it go.
    pub fn owner(&self, terminal: &str) -> Option<String> {
        self.showing(terminal).or_else(|| {
            let registry = self.mu.lock();
            Some(registry.ending.get(terminal)?.session.clone())
        })
    }

    pub fn unexpect(&self, terminal: &str) {
        self.mu.lock().expected.remove(terminal);
    }

    pub fn note_key(&self, terminal: &str, at: Duration) {
        if let Some(shown) = self.mu.lock().by_id.get_mut(terminal) {
            shown.last_key = Some(at);
        }
    }

    pub fn last_key_of(&self, terminal: &str) -> Option<Duration> {
        self.mu.lock().by_id.get(terminal)?.last_key
    }

    pub fn note_started(&self, terminal: &str, from: ViewMark) {
        let mut registry = self.mu.lock();
        let registry = &mut *registry;
        if let Some(shown) = registry.by_id.get_mut(terminal) {
            shown.started = Some(now());
            shown.started_from = Some(from);
        } else if let Some(expected) = registry.expected.get_mut(terminal) {
            expected.started = Some(now());
            expected.started_from = Some(from);
        }
    }

    /// Whether a terminal of the session has started and this is still the view from before.
    pub fn started_since(&self, session: &str, view: &ViewMark) -> bool {
        let registry = self.mu.lock();
        let shown = registry.by_id.values();
        let expected = registry.expected.values();
        shown
            .map(|shown| (&shown.session, &shown.started_from))
            .chain(expected.map(|expected| (&expected.session, &expected.started_from)))
            .any(|(shows, from)| shows == session && from.as_ref() == Some(view))
    }

    pub fn started_after(&self, session: &str, cutoff: SystemTime) -> bool {
        let registry = self.mu.lock();
        let shown = registry.by_id.values();
        let expected = registry.expected.values();
        shown
            .map(|shown| (&shown.session, shown.started))
            .chain(expected.map(|expected| (&expected.session, expected.started)))
            .any(|(shows, started)| shows == session && started.is_some_and(|at| at > cutoff))
    }

    /// The terminals that show the session, the one shown last first, then those that are starting.
    pub fn of(&self, session: &str) -> Vec<String> {
        let registry = self.mu.lock();
        let shown = registry.by_id.iter();
        let mut bound: Vec<_> = shown
            .filter(|(_, shown)| shown.session == session)
            .collect();
        bound.sort_by_key(|(_, shown)| std::cmp::Reverse(shown.order));
        let expected = registry.expected.iter();
        let starting = expected.filter(|(_, expected)| expected.session == session);
        let bound = bound.into_iter().map(|(id, _)| id);
        bound.chain(starting.map(|(id, _)| id)).cloned().collect()
    }

    pub fn take_stop(&self, terminal: &str) -> bool {
        self.mu.lock().stops.remove(terminal)
    }

    pub fn stop_asked(&self, terminal: &str) -> bool {
        self.mu.lock().stops.contains(terminal)
    }

    pub fn is_replaced(&self, terminal: &str, lifecycle: &str) -> bool {
        let registry = self.mu.lock();
        let replaced = registry.replaced.get(terminal);
        replaced.is_some_and(|runs| runs.iter().any(|run| run == lifecycle))
    }

    pub fn take_exiting(&self, terminal: &str) -> Option<Exiting> {
        let mut registry = self.mu.lock();
        let ending = registry.ending.remove(terminal);
        let shown = registry.by_id.get(terminal);
        let bound = shown
            .map(|shown| (&shown.session, shown.copied))
            .or_else(|| {
                let expected = registry.expected.get(terminal)?;
                Some((&expected.session, expected.copied))
            });
        if let Some((session, copied)) = bound {
            return Some(Exiting {
                session: session.clone(),
                copied,
                bound: true,
            });
        }
        ending.map(|ending| Exiting {
            session: ending.session,
            copied: ending.copied,
            bound: false,
        })
    }

    pub fn set_title(&self, terminal: &str, title: String) {
        self.mu.lock().titles.insert(terminal.into(), title);
    }

    pub fn forget_title(&self, terminal: &str) {
        self.mu.lock().titles.remove(terminal);
    }
}
