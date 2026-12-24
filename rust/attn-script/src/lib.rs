//! Go's internal/script: runs an agent's JavaScript in a child process, on QuickJS, with attn's commands as functions.
//!
//! Left out, with what happens instead:
//! - The text of Go's JSON errors, when a child sends a broken message: serde_json's text follows the same words.
//! - QuickJS's own count of live blocks. The memory limit counts what QuickJS takes from the allocator, which is whole
//!   4 KB pages of small blocks, so a script that frees most of 200,000 objects still has their pages counted.
//! - Go's endless wait when a script makes Promise.resolve give a promise that never settles: the run ends.
//! - Reading the cause of an error, which only a script with a getter or a toString there notices.
//! - Refusals that a script rewrote: code, fix and command are read by their exact names, from an array too.
//! - Go's handling of signals from outside the child. It dies of some that a Go child reports or survives, and
//!   signal_name knows the ones a crash or a kill gives.
//! - rquickjs bundles a later snapshot of QuickJS 0.18.0 than quickjs-go does. An unusual function's length and the
//!   class of some syntax errors differ.
//! - catalog.NearestNames is the only part of internal/catalog here. The crate that converts the catalog takes it over.

mod engine;
mod heap;
mod nearest;
mod script;
mod serve;

pub use nearest::nearest_names;
pub use script::{
    ARGUMENTS, Answer, COMMAND, Job, Limits, Output, RESULT_TEXT, Refusal, Search, run,
};
pub use serve::serve;
