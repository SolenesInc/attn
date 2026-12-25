use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

use attn_protocol::ChatSignInPlace;
use attn_rt::{KeyedGuard, KeyedLocks, clock};
use attn_store::TerminalBinding;
use attn_terminals::pty::TerminalTheme;
use parking_lot::Mutex;

use super::pty_size_owner::{ClientId, PtySize, TerminalSizes};
use super::support_snapshot::InputTraces;
use super::terminal_commands::TypedCommand;

/// Go's own number, unmeasured there too.
const ENDING_GRACE: Duration = Duration::from_mins(1);

fn now() -> SystemTime {
    clock::process().wall()
}

/// What holds a terminal in place of a desktop's pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalHolder {
    pub ask: String,
    pub move_check: String,
    /// The agent that a chat signs in to.
    pub chat_sign_in: String,
}

impl TerminalHolder {
    pub fn holds(&self) -> bool {
        *self != TerminalHolder::default()
    }
}

impl std::fmt::Display for TerminalHolder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if !self.ask.is_empty() {
            write!(f, "in ask {}", self.ask)
        } else if !self.move_check.is_empty() {
            write!(f, "held by the {} check of a home move", self.move_check)
        } else {
            write!(f, "held by the sign-in to {}", self.chat_sign_in)
        }
    }
}

#[derive(Default)]
struct Shown {
    session: String,
    copied: bool,
    holder: TerminalHolder,
    order: u64,
    last_key: Option<Duration>,
    started: Option<SystemTime>,
}

struct Expected {
    session: String,
    copied: bool,
    started: Option<SystemTime>,
}

struct Ending {
    session: String,
    copied: bool,
    at: SystemTime,
}

#[derive(Default)]
struct Registry {
    by_id: HashMap<String, Shown>,
    titles: HashMap<String, String>,
    shown: u64,
    ending: HashMap<String, Ending>,
    expected: HashMap<String, Expected>,
    stops: HashSet<String>,
    /// The runs of a terminal whose program is being replaced.
    replaced: HashMap<String, Vec<String>>,
}

impl Registry {
    fn end(&mut self, terminal: String, ending: Ending) {
        let passed = |old: &Ending| ending.at.duration_since(old.at).unwrap_or_default();
        self.ending.retain(|_, old| passed(old) <= ENDING_GRACE);
        self.ending.insert(terminal, ending);
    }
}

#[derive(Default)]
pub struct Terminals {
    mu: Mutex<Registry>,
    ends: KeyedLocks<String>,
    pub(super) sizes: TerminalSizes,
    pub(super) theme: Mutex<TerminalTheme>,
    pub(super) typed: Mutex<HashMap<String, TypedCommand>>,
    pub(super) traces: Mutex<InputTraces>,
    pub(super) ask_terminals_unsettled: AtomicBool,
}

/// Whose terminal has exited, or is about to.
pub struct Exiting {
    pub session: String,
    pub copied: bool,
    /// False once the session has let the terminal go.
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
            let (id, session) = (binding.terminal_id.trim(), binding.session_id.trim());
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
                shown.started = expected.and_then(|expected| expected.started);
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

    /// Every binding, by its terminal's id.
    pub fn bindings(&self) -> Vec<attn_protocol::TerminalBinding> {
        let given = |id: &String| Some(id.clone()).filter(|id| !id.is_empty());
        let registry = self.mu.lock();
        let shown = registry.by_id.iter();
        let mut bindings: Vec<_> = shown
            .map(|(id, shown)| attn_protocol::TerminalBinding {
                terminal_id: id.clone(),
                session_id: shown.session.clone(),
                ask_id: given(&shown.holder.ask),
                move_check: given(&shown.holder.move_check),
                chat_sign_in: given(&shown.holder.chat_sign_in)
                    .map(|agent| ChatSignInPlace { agent }),
            })
            .collect();
        bindings.sort_by(|a, b| a.terminal_id.cmp(&b.terminal_id));
        bindings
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

    pub fn expect(&self, terminal: &str, session: &str, copied: bool) {
        let expected = Expected {
            session: session.into(),
            copied,
            started: None,
        };
        self.mu.lock().expected.insert(terminal.into(), expected);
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

    pub fn note_started(&self, terminal: &str) {
        let mut registry = self.mu.lock();
        let registry = &mut *registry;
        if let Some(shown) = registry.by_id.get_mut(terminal) {
            shown.started = Some(now());
        } else if let Some(expected) = registry.expected.get_mut(terminal) {
            expected.started = Some(now());
        }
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

    pub fn note_ending(&self, terminal: &str, session: &str) {
        let mut registry = self.mu.lock();
        let shown = registry.by_id.get(terminal);
        let ended = registry.ending.get(terminal);
        let copied = shown.is_some_and(|shown| shown.session == session && shown.copied)
            || ended.is_some_and(|ended| ended.session == session && ended.copied);
        let ending = Ending {
            session: session.into(),
            copied,
            at: now(),
        };
        registry.end(terminal.into(), ending);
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

    pub fn note_replaced(&self, terminal: &str, lifecycle: String) {
        let mut registry = self.mu.lock();
        let replaced = registry.replaced.entry(terminal.into());
        replaced.or_default().push(lifecycle);
    }

    pub fn forget_replaced(&self, terminal: &str) {
        self.mu.lock().replaced.remove(terminal);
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

    pub fn title(&self, terminal: &str) -> String {
        let registry = self.mu.lock();
        registry.titles.get(terminal).cloned().unwrap_or_default()
    }

    pub fn set_title(&self, terminal: &str, title: String) {
        self.mu.lock().titles.insert(terminal.into(), title);
    }

    pub fn forget_title(&self, terminal: &str) {
        self.mu.lock().titles.remove(terminal);
    }
}
