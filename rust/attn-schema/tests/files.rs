//! What holds for a folder whatever the migrations are.

#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::HashSet;
use std::path::Path;
use std::time::SystemTime;

use attn_rt::files::{Fs, here};
use attn_schema::{backup, open_current_store, open_upgraded_store};

fn identity(fs: &Fs, path: &Path) -> String {
    let store = open_current_store(fs, path, &|_| ()).unwrap();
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
        let made = open_upgraded_store(fs, &home, &|_| ()).unwrap();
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
        open_upgraded_store(fs, &home, &|_| ()).unwrap();
        assert_eq!(identity(fs, &home), machine);

        let second = other.path().join("home.db");
        open_upgraded_store(fs, &second, &|_| ()).unwrap();
        assert_ne!(identity(fs, &second), machine);
    });
}

#[test]
fn a_database_of_a_newer_attn_is_refused_and_left_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let home = dir.path().join("home.db");
        let made = open_upgraded_store(fs, &home, &|_| ()).unwrap();
        made.home
            .execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (9999999999999999, '')",
                [],
            )
            .unwrap();
        drop(made);
        let before = fs.read(&home).unwrap();

        let refused = open_upgraded_store(fs, &home, &|_| ()).err().unwrap();
        assert!(
            refused
                .error
                .to_string()
                .contains("contains migration 9999999999999999"),
            "{}",
            refused.error
        );
        assert!(open_current_store(fs, &home, &|_| ()).is_err());
        assert_eq!(fs.read(&home).unwrap(), before);
    });
}

#[test]
fn a_protected_backup_stays_whatever_way_its_folder_was_named() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("elsewhere")).unwrap();
    let named = dir.path().join("elsewhere/../backups");
    here(|fs| {
        let source = rusqlite::Connection::open_in_memory().unwrap();
        let taken = backup::take(fs, &source, &named, SystemTime::UNIX_EPOCH).unwrap();
        backup::prune(fs, &named, 0, &HashSet::from([taken.clone()])).unwrap();
        assert!(fs.metadata(&taken).is_ok(), "{}", taken.display());
    });
}

#[test]
fn a_backup_after_the_highest_number_is_taken_as_go_takes_it() {
    let dir = tempfile::tempdir().unwrap();
    let highest = format!("attn-19700101-000000-{}.db", i64::MAX);
    std::fs::write(dir.path().join(highest), "").unwrap();
    here(|fs| {
        let source = rusqlite::Connection::open_in_memory().unwrap();
        let taken = backup::take(fs, &source, dir.path(), SystemTime::UNIX_EPOCH).unwrap();
        assert!(fs.metadata(&taken).is_ok(), "{}", taken.display());
    });
}
