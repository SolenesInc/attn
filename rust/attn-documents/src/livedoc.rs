//! The diff and the transform are in attn-livedoc, which the app shares.

mod attribution;
mod suggestion;
mod thread;
mod time;

use std::time::Duration;

pub use attn_livedoc::{Op, Splice, diff, in_turn, transform_both, word_changes};
pub use attribution::{Author, AuthorKind, Document, Edit, Fragment, Span, Tombstone};
pub use suggestion::{Suggestion, SuggestionMode, SuggestionState};
pub use thread::{Collab, Thread, ThreadKind, ThreadMessage};
pub use time::Time;

pub const WRITE_OUT_DELAY: Duration = Duration::from_millis(700);

fn is_false(value: &bool) -> bool {
    !value
}

fn does_not_fit(what: &str, id: &str, start: i64, end: i64, text: &str) -> String {
    let len = text.len();
    format!("{what} {id}: range {start}..{end} does not fit a text of {len} bytes")
}

fn fits(text: &str, start: i64, end: i64) -> bool {
    start <= end && slice(text, start, end).is_some()
}

fn slice(text: &str, start: i64, end: i64) -> Option<&str> {
    text.get(usize::try_from(start).ok()?..usize::try_from(end).ok()?)
}

/// Where a range of the text is after the splice, and whether the splice changed what the range holds.
fn moved(mut start: i64, mut end: i64, splice: &Splice) -> (i64, i64, bool) {
    let at = splice.at as i64;
    let mut changed = false;
    if splice.del > 0 {
        let gone = at + splice.del as i64;
        changed = at < end && gone > start;
        let through = |place: i64| {
            if place <= at {
                place
            } else {
                at.max(place - splice.del as i64)
            }
        };
        (start, end) = (through(start), through(end));
    }
    if !splice.ins.is_empty() {
        let added = splice.ins.len() as i64;
        changed |= at > start && at < end;
        if start >= at {
            start += added;
        }
        if end > at {
            end += added;
        }
        end = end.max(start);
    }
    (start, end, changed)
}
