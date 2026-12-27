//! Asks language servers where a name is defined and used, for the reviews and documents that attn shows.

mod conn;
mod definition;
pub mod identifiers;
mod manager;
mod server;

use std::fmt::{Display, Formatter};

pub use definition::{
    Definition, Definitions, Missing, Prepare, SEARCH_PATH_ENV, builtins, locate, no_definition,
    parse_definition,
};
pub use manager::{
    Answer, AskError, Config, Host, Manager, Needed, Question, Running, Status, reap,
};
pub use server::Worktree;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Starting,
    Ready,
    Missing,
    Failed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Starting => "starting",
            State::Ready => "ready",
            State::Missing => "missing",
            State::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub folder: String,
    pub language: String,
}

impl Display for Key {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        write!(to, "{} in {}", self.language, self.folder)
    }
}

/// Lines count from one, characters from zero.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub line: i64,
    pub character: i64,
    pub end_line: i64,
    pub end_char: i64,
}
