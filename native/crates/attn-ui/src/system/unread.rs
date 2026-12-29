use rune::El;

use super::{DotShape, DotSize, MarkSize, dot, round_mark};
use crate::Tokens;

/// What waits unread in something, such as a mailbox in a browser's tab.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Unread {
    Some,
    /// As many as this says, short enough to stand in a mark.
    Count(String),
}

impl Unread {
    /// How a screen reader hears it.
    pub fn spoken(&self) -> String {
        match self {
            Unread::Some => "unread".to_owned(),
            Unread::Count(count) => format!("{count} unread"),
        }
    }
}

/// The dot that says something is unread.
pub fn unread_dot(t: &Tokens) -> El {
    dot(t.unread, DotShape::Filled, DotSize::Small)
}

/// The number of unread things at the end of a row, or a dot when nothing says how many.
pub fn unread_mark(unread: &Unread, t: &Tokens) -> El {
    match unread {
        Unread::Some => unread_dot(t),
        Unread::Count(count) => round_mark(count.clone(), MarkSize::Regular, t.unread, t),
    }
}
