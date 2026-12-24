//! What the values from Go cannot show: threads, wakes, and files that the store writes.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod play;

use std::path::Path;

use attn_protocol::CopyRow;
use attn_rt::{CancelCtx, files};
use play::World;
use serde_json::json;

fn a_folder() -> (tempfile::TempDir, World) {
    let dir = tempfile::tempdir().unwrap();
    let mirror = play::new_folder(dir.path(), &[]);
    let world = World::open(dir.path(), &mirror);
    (dir, world)
}

fn a_setting(value: &str) -> CopyRow {
    serde_json::from_value(json!({
        "table": "settings", "key": "theme", "columns": {"key": "theme", "value": value}
    }))
    .unwrap()
}

fn an_outpost(dir: &Path) {
    let outpost =
        "INSERT INTO machines (id, name, transport, added_at) VALUES ('box', 'box', 'ssh', '')";
    play::execute(&dir.join("home.db"), &[outpost.to_string()]);
}

#[tokio::test]
async fn a_row_queued_for_an_outpost_wakes_who_waits_for_it() {
    let (dir, world) = a_folder();
    an_outpost(dir.path());
    let home = world.store.home();
    let queued = home.outbox_changed();
    home.set_setting("theme", "dark", Vec::new()).await.unwrap();
    queued.await;
    let batch = home.outbox_batch("box", 1 << 20).await.unwrap();
    assert_eq!(batch.rows[0].key, "theme");
}

#[tokio::test]
async fn a_copy_whose_caller_gave_up_writes_nothing() {
    let (_dir, world) = a_folder();
    let (ctx, giving_up) = CancelCtx::background().with_cancel();
    giving_up.cancel();
    let mirror = world.store.mirror();
    let refused = mirror
        .apply_copy(&ctx, "home-1", vec![a_setting("dark")])
        .await;
    assert_eq!(refused.unwrap_err().to_string(), "context canceled");
    assert!(!mirror.active());
}

#[tokio::test]
async fn a_snapshot_is_a_whole_home_that_only_its_owner_reads() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, world) = a_folder();
    let home = world.store.home();
    home.set_setting("theme", "dark", Vec::new()).await.unwrap();
    let to = dir.path().join("copy.db");
    files::here(|fs| fs.write(&to, b"an older copy", 0o644)).unwrap();
    home.snapshot(&to, |_| Ok(())).await.unwrap();
    let mode = files::here(|fs| fs.metadata(&to))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let conn = rusqlite::Connection::open(&to).unwrap();
    let theme: String = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'theme'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(theme, "dark");
}

#[tokio::test(flavor = "multi_thread")]
async fn after_writes_of_one_setting_at_once_memory_and_row_agree() {
    let (dir, world) = a_folder();
    let store = world.store.clone();
    let writes = (0..200).map(|n: i32| {
        let store = store.clone();
        async move {
            let value = n.to_string();
            store
                .set_setting("theme", &value, Vec::new())
                .await
                .unwrap();
        }
    });
    let all: tokio::task::JoinSet<()> = writes.collect();
    all.join_all().await;
    let conn = rusqlite::Connection::open(dir.path().join("home.db")).unwrap();
    let saved: String = conn
        .query_row(
            "SELECT value FROM settings WHERE key = 'theme'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(store.setting("theme"), saved);
}

#[tokio::test]
async fn a_closed_store_refuses_and_has_run_what_was_asked_before() {
    let (dir, world) = a_folder();
    let store = &world.store;
    let written = store.set_setting("theme", "dark", Vec::new());
    let (written, ()) = tokio::join!(written, async { store.close().await.unwrap() });
    written.unwrap();
    assert!(
        store
            .set_setting("theme", "light", Vec::new())
            .await
            .is_err()
    );
    store.close().await.unwrap();
    let rows = play::read_rows(dir.path());
    assert_eq!(
        rows["home.settings"],
        [json!({"key": "theme", "value": "dark"})]
    );
}
