//! What holds for a folder whatever Go's migrations are; `scripts/schema-compare` holds every file against Go's.

#![allow(clippy::disallowed_methods)]

use std::path::Path;

use attn_rt::files::{Fs, here};
use attn_schema::{open_current_store, open_upgraded_store};

fn identity(fs: &Fs, path: &Path) -> String {
    let store = open_current_store(fs, path).unwrap();
    store
        .machine
        .query_row("SELECT id FROM machine_identity", [], |row| row.get(0))
        .unwrap()
}

#[test]
fn a_new_folder_gets_its_own_identity_and_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    here(|fs| {
        let home = dir.path().join("home.db");
        let made = open_upgraded_store(fs, &home).unwrap();
        let machine: String = made
            .home
            .query_row(
                "SELECT id FROM machines WHERE transport = 'self'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        drop(made);
        assert_eq!(identity(fs, &home), machine);
        open_upgraded_store(fs, &home).unwrap();
        assert_eq!(identity(fs, &home), machine);

        let second = other.path().join("home.db");
        open_upgraded_store(fs, &second).unwrap();
        assert_ne!(identity(fs, &second), machine);
    });
}

#[test]
fn a_database_of_a_newer_attn_is_refused_and_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let home = dir.path().join("home.db");
        let made = open_upgraded_store(fs, &home).unwrap();
        made.home
            .execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (9999999999999999, '')",
                [],
            )
            .unwrap();
        drop(made);
        let before = fs.read(&home).unwrap();

        let refused = open_upgraded_store(fs, &home).err().unwrap();
        assert!(
            refused
                .error
                .to_string()
                .contains("contains migration 9999999999999999"),
            "{}",
            refused.error
        );
        assert!(open_current_store(fs, &home).is_err());
        assert_eq!(fs.read(&home).unwrap(), before);
    });
}
