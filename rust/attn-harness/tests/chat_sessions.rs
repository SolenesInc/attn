//! How chats are kept in kernel sessions.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{
    Add, AgentWork, Assistant, Batch, Change, Chat, Data, End, FILE_NAME, Failure, FailureKind,
    InputState, Log, Next, Outcome, RequestStatus, TaskStep, User, is_storage_failure,
    rows_in_session,
};
use attn_harness::timeline::{Query, read_rows};
use attn_rt::bus::Logf;
use attn_rt::files::here;
use attnx_kernel::SQLITE_SCHEMA_VERSION;
use futures_util::future::BoxFuture;
use rusqlite::{Connection, OpenFlags};
use tempfile::TempDir;
use tokio::sync::Notify;

fn opened(folder: &Path) -> Log {
    saying(folder, Arc::new(|_| {}))
}

fn saying(folder: &Path, logf: Logf) -> Log {
    here(|fs| Log::open(fs, folder.to_str().unwrap(), logf)).unwrap()
}

fn new_log() -> (TempDir, Log) {
    let folder = tempfile::tempdir().unwrap();
    let log = opened(folder.path());
    (folder, log)
}

/// A run that has ended, and an answer that still grows.
fn runs(name: &str) -> Batch {
    let add = |id: &str, data| {
        Change::Add(Add {
            id: format!("{id}/{name}"),
            data,
        })
    };
    let end = End {
        outcome: Outcome::ANSWERED,
        ..End::default()
    };
    Batch {
        entries: vec![
            add("user", Data::User(User::default())),
            add("end", Data::End(end)),
            add("open", Data::Assistant(Assistant::default())),
        ],
        ..Batch::default()
    }
}

fn grows(name: &str) -> Batch {
    Batch {
        entries: vec![Change::Append {
            id: format!("open/{name}"),
            text: "more ".into(),
        }],
        ..Batch::default()
    }
}

fn runs_as(agent_session: &str) -> Batch {
    Batch {
        agent_session: agent_session.into(),
        ..Batch::default()
    }
}

async fn entries(chat: &Chat) -> Vec<(i64, String, String)> {
    let read = chat.changed(0).await.unwrap();
    let words = |data: &Data| match data {
        Data::Assistant(said) => said.text.clone(),
        _ => String::new(),
    };
    let entries = read.entries.into_iter();
    entries
        .map(|entry| (entry.seq, words(&entry.data), entry.id))
        .collect()
}

#[tokio::test]
async fn an_answer_that_grew_reads_the_same_after_a_restart() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    for _ in 0..200 {
        chat.commit(grows("1")).await.unwrap();
    }
    let before = entries(&chat).await;
    assert_eq!(before[2].1, "more ".repeat(200));
    log.close().await;

    let log = opened(folder.path());
    assert_eq!(entries(&log.chat("c")).await, before);
}

#[tokio::test]
async fn a_storage_that_failed_is_tried_again_when_something_is_asked_of_the_chat() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    let before = entries(&chat).await;

    let file = Connection::open(folder.path().join("chat-sessions/c.db")).unwrap();
    file.execute_batch(
        "CREATE TRIGGER refuses BEFORE INSERT ON document_contents BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .unwrap();
    let refused = chat.commit(runs("2")).await.unwrap_err();
    assert!(refused.to_string().contains("refused"), "{refused}");
    assert!(is_storage_failure(&refused));
    file.execute_batch("DROP TRIGGER refuses").unwrap();
    drop(file);

    let refused = chat.commit(runs("2")).await.unwrap_err();
    assert!(refused.to_string().contains("refused"), "{refused}");
    assert!(is_storage_failure(&refused));
    log.asked("c");
    assert_eq!(entries(&chat).await, before);
    chat.commit(runs("2")).await.unwrap();
    assert_eq!(entries(&chat).await.len(), 6);
}

#[tokio::test]
async fn a_batch_that_contradicts_the_chat_leaves_nothing_of_itself() {
    let (_folder, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs("1")).await.unwrap();
    let (head, before) = (chat.head().await.unwrap(), entries(&chat).await);
    let mut batch = runs("2");
    batch.agent_session = "another".into();
    batch.answered = vec![7];
    let refused = chat.commit(batch).await.unwrap_err();
    assert!(!is_storage_failure(&refused));
    assert_eq!(entries(&chat).await, before);
    assert_eq!(chat.head().await.unwrap(), head);
}

fn places_read_beside(folder: &Path) -> Vec<i64> {
    let rows = here(|fs| rows_in_session(fs, folder.to_str().unwrap(), "c"));
    let rows = rows.unwrap().unwrap();
    let places = rows["entry"].iter().map(|row| row["seq"].as_i64());
    places.map(Option::unwrap).collect()
}

#[test]
fn a_session_read_beside_its_chat_is_as_one_commit_left_it() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let commit = |name: usize| runtime.block_on(chat.commit(runs(&name.to_string())));
    commit(0).unwrap();
    let rows_of_a_commit = places_read_beside(folder.path()).len();
    std::thread::scope(|scope| {
        let writes = scope.spawn(|| {
            for name in 1..200 {
                commit(name).unwrap();
            }
        });
        while !writes.is_finished() {
            let places = places_read_beside(folder.path());
            let whole: Vec<i64> = (1..=places.len() as i64).collect();
            assert_eq!(places, whole);
            assert_eq!(places.len() % rows_of_a_commit, 0);
        }
    });
}

#[test]
fn a_commit_waits_for_another_that_has_the_session_locked_for_a_moment() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let commit = |name: usize| runtime.block_on(chat.commit(runs(&name.to_string())));
    commit(0).unwrap();
    let session = Connection::open(folder.path().join("chat-sessions/c.db")).unwrap();
    std::thread::scope(|scope| {
        let writes = scope.spawn(|| {
            for name in 1..50 {
                commit(name).unwrap();
            }
        });
        while !writes.is_finished() {
            session.execute_batch("BEGIN IMMEDIATE; COMMIT").unwrap();
        }
    });
}

struct StartWork<F>(F);

impl<F, W> AgentWork for StartWork<F>
where
    F: Fn(TaskStep) -> W + Send + Sync,
    W: Future<Output = Result<(), Error>> + Send + 'static,
{
    fn drain(self: Arc<Self>, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing drains") })
    }

    fn start(self: Arc<Self>, _: String, step: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin((self.0)(step))
    }

    fn stop(self: Arc<Self>, _: String) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing stops") })
    }

    fn switch(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing switches") })
    }

    fn go_back(self: Arc<Self>, _: String, _: TaskStep) -> BoxFuture<'static, Result<(), Error>> {
        Box::pin(async { panic!("nothing goes back") })
    }
}

#[test]
fn recovering_a_chat_waits_for_another_that_has_its_file_locked_for_a_moment() {
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let (source, source_log) = new_log();
    let began = Arc::new(Notify::new());
    let dies = Arc::new(StartWork({
        let began = began.clone();
        move |_| {
            let began = began.clone();
            async move {
                began.notify_one();
                std::future::pending().await
            }
        }
    }));
    runtime.block_on(async {
        let chat = source_log.chat("seed");
        chat.commit(runs("0")).await.unwrap();
        let starting = chat.clone();
        tokio::spawn(async move { starting.start("agent-1", dies).await });
        began.notified().await;
    });
    let left = killed(source.path());
    runtime.block_on(source_log.close());
    drop(source);

    let folder = tempfile::tempdir().unwrap();
    let sessions_dir = folder.path().join("chat-sessions");
    fs::create_dir(&sessions_dir).unwrap();
    let count = 20;
    for index in 0..count {
        for suffix in ["", "-wal"] {
            let from = left.path().join(format!("chat-sessions/seed.db{suffix}"));
            if from.exists() {
                fs::copy(&from, sessions_dir.join(format!("r{index}.db{suffix}"))).unwrap();
            }
        }
    }
    let log = opened(folder.path());
    let finishes = Arc::new(StartWork(|step: TaskStep| async move {
        step.commit(runs("recovered"), Next::Done).await?;
        Ok(())
    }));

    for index in 0..count {
        let name = format!("r{index}");
        let session = Connection::open(sessions_dir.join(format!("{name}.db"))).unwrap();
        std::thread::scope(|scope| {
            let recovers = scope.spawn(|| {
                runtime
                    .block_on(log.chat(&name).finish(finishes.clone()))
                    .unwrap();
            });
            while !recovers.is_finished() {
                session.execute_batch("BEGIN IMMEDIATE; COMMIT").unwrap();
            }
        });
        assert_eq!(runtime.block_on(entries(&log.chat(&name))).len(), 6);
    }
    runtime.block_on(log.close());
}

#[tokio::test]
async fn a_closed_log_has_no_session_open() {
    let (folder, log) = new_log();
    log.chat("c").commit(runs("1")).await.unwrap();
    log.chat("d").commit(runs("1")).await.unwrap();
    log.close().await;
    let left = fs::read_dir(folder.path().join("chat-sessions")).unwrap();
    let mut left: Vec<_> = left.map(|file| file.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(
        left,
        ["c.db", "d.db"],
        "SQLite deletes the other files when it closes the last connection"
    );
}

/// Refuses what the SQL names on a database of the test's own. The guard lets it through again.
fn refuses(file: &Path, what: &str) -> Connection {
    let db = Connection::open(file).unwrap();
    let refuse = "BEGIN SELECT RAISE(ABORT, 'refused'); END";
    db.execute_batch(&format!("CREATE TRIGGER refuses BEFORE {what} {refuse}"))
        .unwrap();
    db
}

#[tokio::test]
async fn a_chat_does_not_hold_the_session_of_a_change_that_the_disk_refused() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    chat.commit(runs_as("old")).await.unwrap();
    let session = folder.path().join("chat-sessions/c.db");
    let refuses = refuses(&session, "INSERT ON document_contents");
    chat.commit(runs_as("new")).await.unwrap_err();
    refuses.execute_batch("DROP TRIGGER refuses").unwrap();

    assert!(log.holding("new").await.unwrap().is_empty());
    assert_eq!(log.holding("old").await.unwrap(), ["c"]);
}

#[tokio::test]
async fn reading_a_chat_that_is_not_there_makes_no_session() {
    let (folder, log) = new_log();
    assert_eq!(log.chat("c").head().await.unwrap().position, 0);
    let sessions = fs::read_dir(folder.path().join("chat-sessions")).unwrap();
    assert_eq!(sessions.count(), 0);
}

#[tokio::test]
async fn a_removed_chat_leaves_no_session_and_a_new_one_of_its_name_begins_empty() {
    let (folder, log) = new_log();
    log.chat("c").commit(runs("1")).await.unwrap();
    let sessions = folder.path().join("chat-sessions");
    let files = || fs::read_dir(&sessions).unwrap().count();
    assert!(files() > 0);
    log.remove("c").await.unwrap();
    assert_eq!(files(), 0);

    let chat = log.chat("c");
    chat.commit(runs("2")).await.unwrap();
    assert_eq!(entries(&chat).await.len(), 3);
}

#[tokio::test]
async fn the_chats_of_an_agents_session_are_found_until_they_leave_it() {
    let (folder, log) = new_log();
    for chat in ["c", "d", "e"] {
        log.chat(chat).commit(runs_as("held")).await.unwrap();
    }
    log.chat("d").commit(runs_as("other")).await.unwrap();
    log.remove("e").await.unwrap();
    assert_eq!(log.holding("held").await.unwrap(), ["c"]);
    log.close().await;

    let log = opened(folder.path());
    assert_eq!(log.holding("held").await.unwrap(), ["c"]);
    assert_eq!(log.holding("other").await.unwrap(), ["d"]);
}

/// The folder as a daemon that was killed leaves it, with what SQLite has not put into the files yet.
fn killed(folder: &Path) -> TempDir {
    let left = tempfile::tempdir().unwrap();
    let sessions = left.path().join("chat-sessions");
    fs::create_dir(&sessions).unwrap();
    for file in fs::read_dir(folder.join("chat-sessions")).unwrap() {
        let file = file.unwrap();
        fs::copy(file.path(), sessions.join(file.file_name())).unwrap();
    }
    left
}

#[tokio::test]
async fn a_daemon_that_was_killed_knows_which_chats_hold_a_session() {
    let (folder, log) = new_log();
    log.chat("c").commit(runs_as("old")).await.unwrap();
    log.chat("d").commit(runs_as("held")).await.unwrap();
    log.chat("c").commit(runs_as("held")).await.unwrap();
    let left = killed(folder.path());

    let log = opened(left.path());
    assert_eq!(log.holding("held").await.unwrap(), ["c", "d"]);
    assert!(log.holding("old").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_copy_of_the_chats_has_what_was_said_last_and_names_a_chat_that_it_lacks() {
    let (folder, log) = new_log();
    for chat in ["c", "ruined"] {
        log.chat(chat).commit(runs_as("held")).await.unwrap();
    }
    log.close().await;
    let log = opened(folder.path());
    log.chat("c").commit(runs("1")).await.unwrap();
    fs::write(folder.path().join("chat-sessions/ruined.db"), "ruined").unwrap();

    let home = tempfile::tempdir().unwrap();
    let copy = home.path().join("chat-sessions");
    let failed = log.backup_to(copy.to_str().unwrap()).await.unwrap();
    assert!(
        matches!(&failed[..], [one] if one.starts_with("ruined.db: ")),
        "{failed:?}"
    );
    let copied = opened(home.path());
    assert_eq!(
        entries(&copied.chat("c")).await,
        entries(&log.chat("c")).await
    );
}

#[tokio::test]
async fn a_chat_written_by_v0_20_0_opens_migrated_with_its_rows_waiting_message_and_settled_requests()
 {
    let manifest =
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let fixture = Path::new(&manifest).join("testdata/v0.20.0-schema1-chat.db");
    let folder = tempfile::tempdir().unwrap();
    let sessions = folder.path().join("chat-sessions");
    fs::create_dir(&sessions).unwrap();
    let copy = sessions.join("v020.db");
    fs::copy(&fixture, &copy).unwrap();

    let schema_of = |path: &Path| -> i64 {
        let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        conn.query_row("SELECT schema FROM session", [], |row| row.get(0))
            .unwrap()
    };
    assert_eq!(schema_of(&copy), 1);

    let log = opened(folder.path());
    let chat = log.chat("v020");

    let head = chat.head().await.unwrap();
    assert!(head.position > 0, "expected persisted chat position");
    assert_eq!(head.harness.as_str(), "codex");

    let read = chat.changed(0).await.unwrap();
    let has_user = read
        .entries
        .iter()
        .any(|entry| matches!(&*entry.data, Data::User(user) if user.text == "hello from v0.20.0"));
    let has_assistant = read.entries.iter().any(|entry| {
        matches!(&*entry.data, Data::Assistant(said) if said.text.contains("hello from v0.20.0"))
    });
    let has_answered_end = read
        .entries
        .iter()
        .any(|entry| matches!(&*entry.data, Data::End(end) if end.outcome == Outcome::ANSWERED));
    assert!(has_user, "missing finished run user row");
    assert!(has_assistant, "missing finished run assistant row");
    assert!(has_answered_end, "missing finished run end row");

    let inputs = chat.stored().await.unwrap();
    let waiting = inputs
        .iter()
        .find(|input| input.text == "waiting from v0.20.0");
    assert!(
        matches!(waiting, Some(input) if input.state == InputState::STORED),
        "missing waiting message in stored inputs: {inputs:?}"
    );

    let settled_send = chat.request("req-v020-send").await.unwrap().unwrap();
    assert_eq!(settled_send.status, RequestStatus::Done);
    let settled_wait = chat.request("req-v020-wait").await.unwrap().unwrap();
    assert_eq!(settled_wait.status, RequestStatus::Done);
    let settled_refused = chat.request("req-v020-refused").await.unwrap().unwrap();
    assert_eq!(settled_refused.status, RequestStatus::Refused);
    assert!(settled_refused.failure.is_some());

    log.close().await;

    assert_eq!(schema_of(&copy), SQLITE_SCHEMA_VERSION);
    let conn = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut stmt = conn
        .prepare("SELECT version FROM schema_migrations ORDER BY version")
        .unwrap();
    let applied: Vec<i64> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(applied, vec![1, 2, 3]);
    let initialized: i64 = conn
        .query_row("SELECT initialized FROM session", [], |row| row.get(0))
        .unwrap();
    assert_eq!(initialized, 1);
}

#[tokio::test]
async fn a_chat_written_by_a_newer_schema_is_refused_without_changing_its_rows() {
    let assert_refused = |err: &attn_harness::Error| {
        assert!(is_storage_failure(err), "{err}");
        let failure = Failure::from_error(err, FailureKind::AttnFailed);
        assert_eq!(failure.kind, FailureKind::StorageFailed);
        assert_eq!(failure.kind.sentence(), "attn could not save this chat.");
        assert_eq!(
            failure.details,
            "A newer version of attn wrote this chat. Update attn to open it."
        );
    };

    {
        let (folder, log) = new_log();
        log.chat("future").commit(runs("1")).await.unwrap();
        let expected_head = log.chat("future").head().await.unwrap();
        let expected_entries = entries(&log.chat("future")).await;
        log.close().await;

        let path = folder.path().join("chat-sessions/future.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("UPDATE session SET schema = ?", [SQLITE_SCHEMA_VERSION + 1])
                .unwrap();
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .unwrap();
        }
        for suffix in ["-wal", "-shm"] {
            let _ = fs::remove_file(format!("{}{suffix}", path.display()));
        }

        let log = opened(folder.path());
        assert_refused(&log.chat("future").head().await.unwrap_err());
        log.close().await;

        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("UPDATE session SET schema = ?", [SQLITE_SCHEMA_VERSION])
                .unwrap();
        }
        let newer = opened(folder.path());
        assert_eq!(
            newer.chat("future").head().await.unwrap().position,
            expected_head.position
        );
        assert_eq!(entries(&newer.chat("future")).await, expected_entries);
        newer.close().await;
    }

    {
        let (source_folder, source_log) = new_log();
        source_log.chat("future").commit(runs("1")).await.unwrap();
        source_log.close().await;
        let source_db = source_folder.path().join("chat-sessions/future.db");
        {
            let conn = Connection::open(&source_db).unwrap();
            conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
                .unwrap();
        }

        let wal_folder = tempfile::tempdir().unwrap();
        let wal_sessions = wal_folder.path().join("chat-sessions");
        fs::create_dir(&wal_sessions).unwrap();

        let scratch_folder = tempfile::tempdir().unwrap();
        let scratch_sessions = scratch_folder.path().join("chat-sessions");
        fs::create_dir(&scratch_sessions).unwrap();
        let scratch_db = scratch_sessions.join("future.db");
        fs::copy(&source_db, &scratch_db).unwrap();

        let scratch_log = opened(scratch_folder.path());
        scratch_log.chat("future").commit(runs("2")).await.unwrap();
        let expected_head = scratch_log.chat("future").head().await.unwrap();
        let expected_entries = entries(&scratch_log.chat("future")).await;
        assert!(expected_entries.iter().any(|(_, _, id)| id.ends_with("/2")));

        let bump = Connection::open(&scratch_db).unwrap();
        bump.pragma_update(None, "wal_autocheckpoint", 0i64)
            .unwrap();
        bump.execute("UPDATE session SET schema = ?", [SQLITE_SCHEMA_VERSION + 1])
            .unwrap();

        let wal_db = wal_sessions.join("future.db");
        let wal_sidecar = wal_sessions.join("future.db-wal");
        fs::copy(&scratch_db, &wal_db).unwrap();
        fs::copy(scratch_sessions.join("future.db-wal"), &wal_sidecar).unwrap();
        drop(bump);
        scratch_log.close().await;

        assert!(fs::metadata(&wal_sidecar).unwrap().len() > 0);
        {
            let uri = format!("file:{}?mode=ro&immutable=1", wal_db.to_str().unwrap());
            let main_only = Connection::open_with_flags(
                uri,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
            )
            .unwrap();
            let main_entries: i64 = main_only
                .query_row("SELECT count(*) FROM entries", [], |row| row.get(0))
                .unwrap();
            assert!(
                (main_entries as usize) < expected_entries.len(),
                "expected last commits only in -wal"
            );
        }

        let log = opened(wal_folder.path());
        assert_refused(&log.chat("future").head().await.unwrap_err());
        log.close().await;

        {
            let conn = Connection::open(&wal_db).unwrap();
            conn.execute("UPDATE session SET schema = ?", [SQLITE_SCHEMA_VERSION])
                .unwrap();
        }
        let newer = opened(wal_folder.path());
        assert_eq!(
            newer.chat("future").head().await.unwrap().position,
            expected_head.position
        );
        assert_eq!(entries(&newer.chat("future")).await, expected_entries);
        newer.close().await;
    }
}

#[tokio::test]
async fn a_damaged_or_newer_chat_during_holding_check_does_not_stop_other_chats_from_migrating() {
    let manifest =
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into());
    let fixture = Path::new(&manifest).join("testdata/v0.20.0-schema1-chat.db");

    let (newer_source, newer_log) = new_log();
    newer_log.chat("ccc").commit(runs("1")).await.unwrap();
    let expected_newer_entries = entries(&newer_log.chat("ccc")).await;
    newer_log.close().await;
    let newer_src_db = newer_source.path().join("chat-sessions/ccc.db");
    {
        let conn = Connection::open(&newer_src_db).unwrap();
        conn.execute("UPDATE session SET schema = ?", [SQLITE_SCHEMA_VERSION + 1])
            .unwrap();
        conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))
            .unwrap();
    }

    let folder = tempfile::tempdir().unwrap();
    let sessions = folder.path().join("chat-sessions");
    fs::create_dir(&sessions).unwrap();
    fs::copy(&fixture, sessions.join("aaa.db")).unwrap();
    fs::write(sessions.join("bbb.db"), b"not a sqlite database").unwrap();
    fs::copy(&newer_src_db, sessions.join("ccc.db")).unwrap();
    fs::copy(&fixture, sessions.join("zzz.db")).unwrap();

    let log = opened(folder.path());
    assert_eq!(
        log.holding("fake-853062").await.unwrap(),
        vec!["aaa".to_string(), "zzz".to_string()]
    );

    for healthy in ["aaa", "zzz"] {
        let conn = Connection::open_with_flags(
            sessions.join(format!("{healthy}.db")),
            OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        let schema: i64 = conn
            .query_row("SELECT schema FROM session", [], |row| row.get(0))
            .unwrap();
        assert_eq!(schema, SQLITE_SCHEMA_VERSION);
    }

    for healthy in ["aaa", "zzz"] {
        let chat = log.chat(healthy);
        let read = chat.changed(0).await.unwrap();
        assert!(read.entries.iter().any(|entry| {
            matches!(&*entry.data, Data::User(user) if user.text == "hello from v0.20.0")
        }));
        let settled = chat.request("req-v020-send").await.unwrap().unwrap();
        assert_eq!(settled.status, RequestStatus::Done);
    }

    let damaged = log.chat("bbb").head().await.unwrap_err();
    assert!(is_storage_failure(&damaged), "{damaged}");
    let damaged_failure = Failure::from_error(&damaged, FailureKind::AttnFailed);
    assert_eq!(damaged_failure.kind, FailureKind::StorageFailed);

    let newer_err = log.chat("ccc").head().await.unwrap_err();
    assert!(is_storage_failure(&newer_err), "{newer_err}");
    let newer_failure = Failure::from_error(&newer_err, FailureKind::AttnFailed);
    assert_eq!(newer_failure.kind, FailureKind::StorageFailed);
    assert_eq!(
        newer_failure.details,
        "A newer version of attn wrote this chat. Update attn to open it."
    );
    log.close().await;

    {
        let conn = Connection::open(sessions.join("ccc.db")).unwrap();
        conn.execute("UPDATE session SET schema = ?", [SQLITE_SCHEMA_VERSION])
            .unwrap();
    }
    let reopened = opened(folder.path());
    assert_eq!(entries(&reopened.chat("ccc")).await, expected_newer_entries);
    reopened.close().await;
}

#[tokio::test]
async fn mapper_state_survives_restart_without_growing_the_session_file() {
    let (folder, log) = new_log();
    let chat = log.chat("c");
    let payload = |round: usize| {
        format!(r#"{{"round":{round},"blob":"{}"}}"#, "x".repeat(64 * 1024)).into_bytes()
    };
    for round in 0..40 {
        chat.commit(Batch {
            state: Some(payload(round)),
            ..Batch::default()
        })
        .await
        .unwrap();
    }
    log.close().await;

    let size = fs::metadata(folder.path().join("chat-sessions/c.db"))
        .unwrap()
        .len();
    assert!(
        size < 512 * 1024,
        "40 replacements of a 64 KiB mapper state should stay under 512 KiB, got {size}"
    );

    let log = opened(folder.path());
    let chat = log.chat("c");
    assert_eq!(chat.state().await.unwrap(), payload(39));

    log.close().await;
    let log = opened(folder.path());
    let chat = log.chat("c");
    chat.commit(Batch {
        state: Some(payload(40)),
        ..Batch::default()
    })
    .await
    .unwrap();
    log.close().await;

    let log = opened(folder.path());
    assert_eq!(log.chat("c").state().await.unwrap(), payload(40));
    log.close().await;
}

const CRASH_INDEX_HOME: &str = "ATTN_TEST_HOME_CRASH_INDEX";

fn round_batch(round: i64) -> Batch {
    Batch {
        entries: vec![
            Change::Add(Add {
                id: format!("u/{round}"),
                data: Data::User(User {
                    text: format!("prompt {round}"),
                    at: round * 1000,
                    ..User::default()
                }),
            }),
            Change::Add(Add {
                id: format!("a/{round}"),
                data: Data::Assistant(Assistant {
                    text: format!("reply {round}"),
                    at: round * 1000 + 100,
                    ..Assistant::default()
                }),
            }),
            Change::Add(Add {
                id: format!("e/{round}"),
                data: Data::End(End {
                    outcome: Outcome::ANSWERED,
                    at: round * 1000 + 200,
                    ..End::default()
                }),
            }),
        ],
        ..Batch::default()
    }
}

fn whole_db(path: &Path) -> Vec<String> {
    let db = Connection::open(path).unwrap();
    let rows = |sql: &str| -> Vec<String> {
        let mut query = db.prepare(sql).unwrap();
        let columns = query.column_count();
        let rows = query.query_map([], |row| {
            let values = (0..columns).map(|column| Ok(format!("{:?}", row.get_ref(column)?)));
            values.collect::<rusqlite::Result<Vec<_>>>()
        });
        rows.unwrap().map(|row| row.unwrap().join(" ")).collect()
    };
    let mut query = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap();
    let tables = query.query_map([], |row| row.get::<_, String>(0)).unwrap();
    let mut whole = rows("SELECT name, sql FROM sqlite_master ORDER BY name");
    for table in tables {
        whole.extend(rows(&format!("SELECT * FROM {}", table.unwrap())));
    }
    whole
}

#[tokio::test]
async fn a_converted_session_stays_read_only_beside_and_reads_identically() {
    let home = tempfile::tempdir().unwrap();
    let db = Connection::open(home.path().join(FILE_NAME)).unwrap();
    db.execute_batch(include_str!("../testdata/chatlog-of-plays.sql"))
        .unwrap();
    drop(db);

    opened(home.path()).close().await;

    let path = home.path().join("chat-sessions/went-back.db");
    let before = whole_db(&path);
    let dir = home.path().to_str().unwrap().to_owned();
    let beside = tokio::task::spawn_blocking(move || {
        here(|fs| rows_in_session(fs, &dir, "went-back"))
            .unwrap()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(!beside["entry"].is_empty());
    assert_eq!(
        whole_db(&path),
        before,
        "rows_in_session must not mutate a pre-index session file"
    );

    let log = opened(home.path());
    let chat = log.chat("went-back");
    let first_entries = entries(&chat).await;
    let first_tree = chat.tree().await.unwrap();
    let first_page = read_rows(&chat, Query::default()).await.unwrap();
    assert_eq!(first_entries.len(), beside["entry"].len());
    assert!(!first_tree.is_empty());
    assert!(!first_page.rows.is_empty());
    log.close().await;

    let log = opened(home.path());
    let chat = log.chat("went-back");
    assert_eq!(entries(&chat).await, first_entries);
    assert_eq!(chat.tree().await.unwrap(), first_tree);
    let second_page = read_rows(&chat, Query::default()).await.unwrap();
    assert_eq!(
        second_page
            .rows
            .iter()
            .map(|r| r.json.get())
            .collect::<Vec<_>>(),
        first_page
            .rows
            .iter()
            .map(|r| r.json.get())
            .collect::<Vec<_>>()
    );
    log.close().await;
}

#[test]
fn a_commit_cut_off_before_indexing_reads_identically_on_restart() {
    if let Ok(home) = std::env::var(CRASH_INDEX_HOME) {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let log = opened(Path::new(&home));
            log.chat("c").commit(round_batch(4)).await.unwrap();
            log.close().await;
        });
        return;
    }

    let rt = tokio::runtime::Runtime::new().unwrap();
    let (folder, log) = new_log();
    rt.block_on(async {
        let chat = log.chat("c");
        for round in 1..=3 {
            chat.commit(round_batch(round)).await.unwrap();
        }
        log.close().await;
    });

    let status = Command::new(std::env::current_exe().unwrap())
        .args([
            "a_commit_cut_off_before_indexing_reads_identically_on_restart",
            "--exact",
        ])
        .env(CRASH_INDEX_HOME, folder.path())
        .env("ATTN_CRASH_AT", "chat-row-index")
        .output()
        .unwrap()
        .status;
    assert!(!status.success(), "child should crash at chat-row-index");

    let beside = here(|fs| rows_in_session(fs, folder.path().to_str().unwrap(), "c"))
        .unwrap()
        .unwrap();
    assert_eq!(beside["entry"].len(), 12);

    rt.block_on(async {
        let log = opened(folder.path());
        let chat = log.chat("c");
        assert_eq!(entries(&chat).await.len(), 12);
        assert_eq!(chat.tree().await.unwrap().len(), 4);
        let page = read_rows(&chat, Query::default()).await.unwrap();
        let row_ids: Vec<&str> = page.rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(
            row_ids,
            [
                "u/1", "a/1", "e/1", "u/2", "a/2", "e/2", "u/3", "a/3", "e/3", "u/4", "a/4", "e/4",
            ]
        );
        chat.commit(round_batch(5)).await.unwrap();
        assert_eq!(chat.tree().await.unwrap().len(), 5);
        log.close().await;
    });
}
