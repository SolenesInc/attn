//! The database files: how they are opened, created, migrated, split and backed up. It knows no store.

pub mod backup;
mod document_text;
mod documents;
pub mod error;
mod go_json;
mod home_desktop;
mod layouttree;
pub mod machine_db;
pub mod migrations;
pub mod mirror_db;
pub mod outpost_rekey;
pub mod scan;
pub mod schema_image;
mod session_cost;
pub mod sqlite;
pub mod storage_split;

/// Go's log.Printf, which goes on when the log cannot be written.
pub(crate) fn log(line: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let now = attn_rt::golang::log_stamp(attn_rt::clock::process().wall());
    #[expect(
        clippy::disallowed_methods,
        reason = "a migration is given no log; `attn db` shows these lines and a daemon in the background loses them"
    )]
    let _ = writeln!(std::io::stderr(), "{now} {line}");
}

/// Why Go's json.Unmarshal refuses a text that is not JSON, in Go's words. None for JSON of any shape.
pub fn json_syntax_error(text: &[u8]) -> Option<String> {
    go_json::unmarshal(text).err().map(|err| err.to_string())
}

pub use error::{Error, Result};
pub use sqlite::SchemaUpgrade;
pub use storage_split::{OpenFailure, OpenStore, open_current_store, open_upgraded_store};
