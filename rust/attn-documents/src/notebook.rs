mod document;
pub(crate) mod frontmatter;
mod instance_root;
mod layout;
mod links;
mod shelf;
mod store;
mod tree;
mod watcher;

pub use document::Document;
pub use frontmatter::Frontmatter;
pub use instance_root::instance_root;
pub(crate) use layout::below_root;
pub use layout::*;
pub use links::links;
pub use shelf::{Found, Shelf, Shelved};
pub use store::{Store, appended_journal, ensure_within_resolved_root, journal_path};
pub use watcher::{SelfWrite, WATCH_DEBOUNCE, WATCH_DEBOUNCE_TIMER, Watcher};

pub const TYPE_JOURNAL: &str = "journal";

pub const MAX_FILE_SIZE: u64 = 2 << 20;

pub fn hash(content: &[u8]) -> String {
    hex(&sha2::Sha256::digest(content))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

use sha2::Digest;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub kind: String,
    pub title: String,
    pub summary: String,
    pub updated: String,
    pub size: u64,
}
