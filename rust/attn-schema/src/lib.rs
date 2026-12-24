//! Go's internal/store as far as it concerns the database files: how they are opened, created, migrated, split and backed
//! up. It knows no store. LEFT_OUT.md names what is not here.

pub mod backup;
mod document_text;
mod documents;
mod documents_late;
pub mod error;
mod go_json;
mod go_json_late;
mod go_time;
mod home_desktop;
mod layouttree;
pub mod machine_db;
pub mod migrations;
pub mod mirror_db;
pub mod scan;
pub mod schema_image;
mod session_cost;
pub mod sqlite;
pub mod storage_split;

/// Go's log.Printf, which goes on when the log cannot be written.
pub(crate) fn log(line: std::fmt::Arguments<'_>) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{line}");
}

pub use error::{Error, Result};
pub use sqlite::SchemaUpgrade;
pub use storage_split::{OpenFailure, OpenStore, open_current_store, open_upgraded_store};
