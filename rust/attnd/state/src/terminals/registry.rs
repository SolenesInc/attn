use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::time::{Duration, SystemTime};

use attn_rt::KeyedLocks;
use attn_terminals::pty::TerminalTheme;
use parking_lot::Mutex;

use crate::terminals::pty_size_owner::TerminalSizes;
use crate::terminals::support_snapshot::InputTraces;
use crate::terminals::terminal_commands::TypedCommand;

/// What holds a terminal in place of a desktop's pane.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalHolder {
    pub ask: String,
    pub move_check: String,
    /// The agent that a chat signs in to.
    pub chat_sign_in: String,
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

/// Which of its views of a session the home has.
#[derive(Clone, PartialEq, Eq)]
pub struct ViewMark {
    pub epoch: String,
    pub revision: u64,
}

#[derive(Default)]
pub struct Shown {
    pub session: String,
    pub copied: bool,
    pub holder: TerminalHolder,
    pub order: u64,
    pub last_key: Option<Duration>,
    pub started: Option<SystemTime>,
    /// The view that the home had when it asked for the start.
    pub started_from: Option<ViewMark>,
}

pub struct Expected {
    pub session: String,
    pub copied: bool,
    pub started: Option<SystemTime>,
    /// The view that the home had when it asked for the start.
    pub started_from: Option<ViewMark>,
}

pub struct Ending {
    pub session: String,
    pub copied: bool,
    pub at: SystemTime,
}

#[derive(Default)]
pub struct Registry {
    pub by_id: HashMap<String, Shown>,
    pub titles: HashMap<String, String>,
    pub shown: u64,
    pub ending: HashMap<String, Ending>,
    pub expected: HashMap<String, Expected>,
    pub stops: HashSet<String>,
    /// The runs of a terminal whose program is being replaced.
    pub replaced: HashMap<String, Vec<String>>,
}

#[derive(Default)]
pub struct Terminals {
    pub mu: Mutex<Registry>,
    pub ends: KeyedLocks<String>,
    pub sizes: TerminalSizes,
    pub theme: Mutex<TerminalTheme>,
    pub typed: Mutex<HashMap<String, TypedCommand>>,
    pub traces: Mutex<InputTraces>,
    pub ask_terminals_unsettled: AtomicBool,
}
