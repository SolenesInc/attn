#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::path::Path;

use attn_rt::files::{Fs, here};
use attn_schema::migrations::{check_schema, open_db_at_schema_version};
use attn_schema::{mirror_db, open_upgraded_store};
use rusqlite::Connection;
use serde_json::Value;

const BEFORE_STANDING_VERDICT: i64 = 1798680000262945;

fn seed_pre_migration_rows(conn: &Connection, is_mirror: bool) {
    if !is_mirror {
        conn.execute(
            "INSERT INTO profiles (id, name, created_at) VALUES ('p1', 'Work', '2026-01-01T00:00:00Z')",
            [],
        )
        .unwrap();
    }
    conn.execute_batch(
        "INSERT INTO sessions (id, user_label, directory, agent, kind, profile_id, created_at, host, transcript_path, closed_at)
         VALUES
           ('s-valid-transcript', 'ValidTranscript', '/tmp/a', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '/tmp/a.jsonl', ''),
           ('s-valid-conv-path', 'ValidConvPath', '/tmp/b', 'codex', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '', ''),
           ('s-valid-judged', 'ValidJudged', '/tmp/c', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '', ''),
           ('s-folder-trust', 'FolderTrust', '/tmp/d', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '', ''),
           ('s-failed-bot', 'FailedBot', '/tmp/e', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '/tmp/e.jsonl', ''),
           ('s-chat-question', 'ChatQuestion', '/tmp/f', 'claude', 'chat', 'p1', '2026-01-01T00:00:00Z', 'self', '/tmp/f.jsonl', ''),
           ('s-server-question', 'ServerQuestion', '/tmp/g', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '/tmp/g.jsonl', ''),
           ('s-closed', 'Closed', '/tmp/h', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '/tmp/h.jsonl', '2026-01-02T00:00:00Z'),
           ('s-idle', 'Idle', '/tmp/i', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '/tmp/i.jsonl', ''),
           ('s-no-since', 'NoSince', '/tmp/j', 'claude', 'terminal', 'p1', '2026-01-01T00:00:00Z', 'self', '/tmp/j.jsonl', '');",
    )
    .unwrap();

    let insert = |id: &str,
                  state: &str,
                  state_since: &str,
                  failure: &str,
                  driver_run_id: &str,
                  conv_path: &str,
                  judged_through: &str| {
        conn.execute(
            "INSERT INTO session_runtime (
                 session_id, state, state_since, failure, agent_driver_run_id,
                 conversation_transcript_path, judged_through
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                id,
                state,
                state_since,
                failure,
                driver_run_id,
                conv_path,
                judged_through
            ],
        )
        .unwrap();
    };

    insert(
        "s-valid-transcript",
        "waiting_input",
        "2026-12-30T10:00:00Z",
        "",
        "",
        "",
        "2026-12-30T09:59:59Z",
    );
    insert(
        "s-valid-conv-path",
        "waiting_input",
        "2026-12-30T11:00:00Z",
        "",
        "",
        "/tmp/conv.jsonl",
        "",
    );
    insert(
        "s-valid-judged",
        "waiting_input",
        "2026-12-30T12:00:00Z",
        "",
        "",
        "",
        "2026-12-30T11:59:00Z",
    );
    insert(
        "s-folder-trust",
        "waiting_input",
        "2026-12-30T13:00:00Z",
        "",
        "",
        "",
        "",
    );
    insert(
        "s-failed-bot",
        "waiting_input",
        "2026-12-30T14:00:00Z",
        "crash",
        "",
        "",
        "2026-12-30T13:59:00Z",
    );
    insert(
        "s-chat-question",
        "waiting_input",
        "2026-12-30T15:00:00Z",
        "",
        "",
        "",
        "2026-12-30T14:59:00Z",
    );
    insert(
        "s-server-question",
        "waiting_input",
        "2026-12-30T16:00:00Z",
        "",
        "run-1",
        "",
        "2026-12-30T15:59:00Z",
    );
    insert(
        "s-closed",
        "waiting_input",
        "2026-12-30T17:00:00Z",
        "",
        "",
        "",
        "2026-12-30T16:59:00Z",
    );
    insert(
        "s-idle",
        "idle",
        "2026-12-30T18:00:00Z",
        "",
        "",
        "",
        "2026-12-30T17:59:00Z",
    );
    insert(
        "s-no-since",
        "waiting_input",
        "",
        "",
        "",
        "",
        "2026-12-30T18:59:00Z",
    );
}

fn verdict_of(conn: &Connection, id: &str) -> String {
    conn.query_row(
        "SELECT standing_verdict FROM session_runtime WHERE session_id = ?1",
        [id],
        |r| r.get(0),
    )
    .unwrap()
}

fn assert_selective_backfill(conn: &Connection) {
    let valid_transcript: Value =
        serde_json::from_str(&verdict_of(conn, "s-valid-transcript")).unwrap();
    assert_eq!(valid_transcript["claim"], "waiting");
    assert_eq!(valid_transcript["observed_at"], "2026-12-30T10:00:00Z");
    assert_eq!(valid_transcript["applied_at"], "2026-12-30T10:00:00Z");
    assert_eq!(valid_transcript["reply_at"], "2026-12-30T09:59:59Z");
    assert_eq!(valid_transcript["turn_applied"], true);

    let valid_conv: Value = serde_json::from_str(&verdict_of(conn, "s-valid-conv-path")).unwrap();
    assert_eq!(valid_conv["claim"], "waiting");
    assert_eq!(valid_conv["observed_at"], "2026-12-30T11:00:00Z");
    assert_eq!(valid_conv["applied_at"], "2026-12-30T11:00:00Z");
    assert!(valid_conv.get("reply_at").is_none());
    assert_eq!(valid_conv["turn_applied"], true);

    let valid_judged: Value = serde_json::from_str(&verdict_of(conn, "s-valid-judged")).unwrap();
    assert_eq!(valid_judged["claim"], "waiting");
    assert_eq!(valid_judged["observed_at"], "2026-12-30T12:00:00Z");
    assert_eq!(valid_judged["applied_at"], "2026-12-30T12:00:00Z");
    assert_eq!(valid_judged["reply_at"], "2026-12-30T11:59:00Z");
    assert_eq!(valid_judged["turn_applied"], true);

    for skipped in [
        "s-folder-trust",
        "s-failed-bot",
        "s-chat-question",
        "s-server-question",
        "s-closed",
        "s-idle",
        "s-no-since",
    ] {
        assert_eq!(
            verdict_of(conn, skipped),
            "",
            "{skipped} should not receive a backfilled standing_verdict"
        );
    }

    let proposals: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM session_runtime WHERE proposal != ''",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(proposals, 0);
}

#[test]
fn home_upgrade_backfills_standing_verdict_selectively() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let path = dir.path().join("home.db");
        let home = open_db_at_schema_version(fs, &path, BEFORE_STANDING_VERDICT, &|_| ()).unwrap();
        seed_pre_migration_rows(&home, false);
        drop(home);

        let home = open_upgraded_store(fs, &path, &|_| ()).unwrap().home;
        check_schema(fs, &path).unwrap();
        assert_selective_backfill(&home);
    });
}

fn create_pre_migration_mirror_db(fs: &Fs, path: &Path) {
    let conn = mirror_db::open(fs, path, &|_| ()).unwrap();
    conn.execute_batch(
        "ALTER TABLE session_runtime DROP COLUMN standing_verdict;
         ALTER TABLE session_runtime DROP COLUMN proposal;
         INSERT OR REPLACE INTO mirror_meta (singleton, home_id) VALUES (1, 'home-1');",
    )
    .unwrap();
    seed_pre_migration_rows(&conn, true);
}

#[test]
fn mirror_db_rebuild_carries_rows_and_backfills_standing_verdict_only_on_pre_migration_source() {
    let dir = tempfile::tempdir().unwrap();
    here(|fs| {
        let mirror_path = dir.path().join("mirror.db");
        create_pre_migration_mirror_db(fs, &mirror_path);

        let rebuilt = mirror_db::open(fs, &mirror_path, &|_| ()).unwrap();
        assert_selective_backfill(&rebuilt);

        rebuilt
            .execute(
                "UPDATE session_runtime SET standing_verdict = '' WHERE session_id = 's-valid-transcript'",
                [],
            )
            .unwrap();
        rebuilt
            .execute("CREATE TABLE extra_drift_trigger (id TEXT PRIMARY KEY)", [])
            .unwrap();
        drop(rebuilt);

        let rebuilt_again = mirror_db::open(fs, &mirror_path, &|_| ()).unwrap();
        assert_eq!(
            verdict_of(&rebuilt_again, "s-valid-transcript"),
            "",
            "rebuilding a post-migration mirror.db must not synthesize standing_verdict for rows that already have the column"
        );
        assert_ne!(verdict_of(&rebuilt_again, "s-valid-conv-path"), "");
    });
}
