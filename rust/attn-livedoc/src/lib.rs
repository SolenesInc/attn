//! Go's internal/livedoc Diff and Transform, with the diff of internal/textdiff: what the app and the daemon must answer
//! alike for a live document.
//!
//! Left out, with what happens instead:
//! - The rest of internal/livedoc (attribution, suggestions, threads, WriteOutDelay): attn-documents holds it.
//! - internal/textdiff's standing.go: attn-foundation holds it.
//! - Go decodes an `at` or `del` below zero and refuses it when the splice is applied; here decoding refuses it.

mod diff;
mod splice;
pub mod textdiff;

pub use diff::{diff, in_turn, word_changes};
pub use splice::{Op, Splice, delete, insert, through_delete, transform_both};
