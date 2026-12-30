#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::path::Path;

use attn_rt::CancelCtx;
use attn_store::{MovedHome, MovedHomeFiles, build_moved_home};
use play::{Seed, execute, new_folder};
use rusqlite::Connection;

const SECRET: &str = "a secret that left for the keychain";

fn holds(database: &Path, text: &str) -> bool {
    let mut log = database.as_os_str().to_owned();
    log.push("-wal");
    [database, Path::new(&log)].iter().any(|file| {
        let bytes = std::fs::read(file).unwrap_or_default();
        bytes
            .windows(text.len())
            .any(|found| found == text.as_bytes())
    })
}

#[tokio::test]
async fn a_moved_home_keeps_no_bytes_of_a_secret_that_was_taken_out() {
    let dir = tempfile::tempdir().unwrap();
    let secret = Seed {
        file: "home".into(),
        sql: format!("INSERT INTO secrets (key, value) VALUES ('token', '{SECRET}')"),
    };
    new_folder(dir.path(), &[secret]);
    let snapshot = dir.path().join("home.db");
    execute(
        &snapshot,
        &["INSERT INTO machines (id, name, transport, destination, added_at) VALUES ('box', 'box', 'ssh', 'me@box', '2025-01-01T00:00:00Z')".into()],
    );
    assert!(holds(&snapshot, SECRET));

    let newest = "SELECT MAX(version) FROM schema_migrations";
    let schema = Connection::open(&snapshot)
        .and_then(|conn| conn.query_row(newest, [], |row| row.get(0)))
        .unwrap();
    let moved = MovedHome {
        home: "00000000-0000-0000-0000-000000000000".into(),
        target: "box".into(),
        home_transport: "ssh".into(),
        ..MovedHome::default()
    };
    let out = dir.path().join("moved.db");
    let files = MovedHomeFiles {
        snapshot,
        target_home: None,
        target_mirror: None,
        out: out.clone(),
    };
    build_moved_home(&CancelCtx::background(), moved, files, schema, |tx| {
        tx.execute("DELETE FROM main.secrets", [])?;
        Ok(())
    })
    .await
    .unwrap();

    assert!(!holds(&out, SECRET));
}
