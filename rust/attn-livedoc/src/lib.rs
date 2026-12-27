//! The diff and transform that the app and the daemon must answer alike for a live document. Attribution, suggestions and
//! threads are in attn-documents.
//! - Go decodes an `at` or `del` below zero and refuses it when the splice is applied; here decoding refuses it.

mod diff;
mod splice;
pub mod textdiff;

pub use diff::{diff, in_turn, word_changes};
pub use splice::{Op, Splice, delete, insert, through_delete, transform_both};
