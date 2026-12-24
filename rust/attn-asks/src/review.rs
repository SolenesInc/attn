//! The review of a change that a markdown document guides: its stops, notes, flows and what it leaves out, resolved
//! against the repository as it is now. Converted from internal/review.
//!
//! Await each call to its end, and stop it through its context: one that is dropped leaves its copy of git's index in the
//! temporary folder.

mod bundle;
mod file;
mod grammar;
mod linemap;
mod start;

pub use bundle::{MAX_BUNDLE_BYTES, MAX_STOP_FILE_BYTES, repository, resolve, stop_files};
pub use file::{
    MAX_FILE_ROWS_BYTES, MAX_SEARCH_FILES, MAX_SEARCH_HIT_BYTES, MAX_SEARCH_HITS,
    MAX_SEARCH_HITS_IN_FILE, edit, file, outside_file, search,
};
pub use grammar::{FRAME_BRIEF, FRAME_MAP, FRAME_WALKTHROUGH, is_review};
pub use start::{UNTRACKED_LIMITS, head_ref, mark_sent, sent_ref, start};
