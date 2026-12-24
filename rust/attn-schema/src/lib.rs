//! Go's internal/store as far as it concerns the database files: how they are opened, created, migrated, split and backed
//! up. It knows no store. LEFT_OUT.md names what is not here.

pub mod backup;
pub mod error;
pub mod machine_db;
pub mod migrations;
pub mod mirror_db;
pub mod scan;
pub mod schema_image;
pub mod sqlite;
pub mod storage_split;

pub use error::{Error, Result};
pub use sqlite::SchemaUpgrade;
pub use storage_split::{OpenFailure, OpenStore, open_current_store, open_upgraded_store};
