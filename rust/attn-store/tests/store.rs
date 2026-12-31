//! What the values from Go cannot show: threads, wakes, and files that the store writes.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

mod play;

use std::future::Future as _;
use std::path::Path;
use std::pin::pin;
use std::task::{Context, Poll, Waker};

use attn_garden::layouttree::tile_leaves;
use attn_harness::runtime::{RuntimeCore, RuntimeRecord};
use attn_protocol::{CopyRow, Session};
use attn_rt::bus::log::EventLog;
use attn_rt::docstore::{Change, DocumentsMemo, Schema, Write};
use attn_rt::{CancelCtx, files};
use attn_store::{
    ChatHarness, DeleteProfileFacts, Kind, SessionRuntimeBundle, Succession, SuccessionFacts,
    trim_garden_receipts,
};
use play::World;
use serde_json::{Value, json};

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
    assert_eq!(the_theme_in(&to), "dark");
}

#[tokio::test]
async fn whoever_acts_on_a_closed_session_can_tell_that_it_is_closed() {
    let (dir, world) = a_folder();
    an_outpost(dir.path());
    let closed = "INSERT INTO sessions (id, user_label, directory, agent, kind, host, closed_at) VALUES ('gone', 'Gone', '/', 'claude', 'chat', 'box', '2025-01-01T00:00:00Z')";
    play::execute(&dir.path().join("home.db"), &[closed.to_string()]);
    let store = &world.store;
    let again = Session {
        id: attn_protocol::SessionID::new("gone"),
        agent: "claude".into(),
        ..Session::default()
    };
    let added = store.add_checked(again, "Gone").await.map(drop);
    let harness = ChatHarness {
        agent: "codex".into(),
        ..ChatHarness::default()
    };
    let switched = store.set_session_agent("gone", harness, Vec::new()).await;
    let succession = Succession {
        from: attn_protocol::SessionID::new("gone"),
        to: attn_protocol::SessionID::new("next"),
        ..Succession::default()
    };
    let facts = SuccessionFacts::default();
    let succeeded = store.commit_succession(succession, "t-1", facts).await;
    for refused in [added, switched, succeeded.map(drop)] {
        assert_eq!(refused.unwrap_err().kind(), &Kind::SessionClosed);
    }
}

#[tokio::test]
async fn a_session_whose_chat_failed_says_so_when_it_is_read_again() {
    let (_dir, world) = a_folder();
    let store = &world.store;
    let chat = Session {
        id: attn_protocol::SessionID::new("chat"),
        agent: "claude".into(),
        directory: "/".into(),
        ..Session::default()
    };
    store.add_checked(chat, "Chat").await.unwrap();
    for (saved, read, pick, read_pick) in [
        (
            "rate_limited",
            Some("rate_limited"),
            "switch_failed",
            Some("switch_failed"),
        ),
        ("", None, "", None),
    ] {
        let bundle = SessionRuntimeBundle {
            runtime: Some(RuntimeRecord {
                core: RuntimeCore {
                    state: attn_protocol::SessionState::Idle,
                    failure: saved.into(),
                    pick_failure: pick.into(),
                    ..RuntimeCore::default()
                },
                ..RuntimeRecord::default()
            }),
            ..SessionRuntimeBundle::default()
        };
        let now = std::time::SystemTime::now();
        let saved = store.save_session_runtime_bundle("chat", bundle, Vec::new(), now, |_| {});
        saved.await.unwrap();
        let session = store
            .across_profiles("test reads saved session failure")
            .sessions("")
            .await
            .into_iter()
            .find(|s| s.id.as_str() == "chat")
            .unwrap();
        assert_eq!(
            session
                .failure
                .as_ref()
                .map(attn_protocol::ChatFailureKind::as_str),
            read
        );
        assert_eq!(
            session
                .pick_failure
                .as_ref()
                .map(attn_protocol::ChatFailureKind::as_str),
            read_pick
        );
    }
}

#[tokio::test]
async fn load_runtime_record_reads_a_saved_runtime_bundle_in_one_load() {
    use std::collections::BTreeMap;
    use std::time::{Duration, UNIX_EPOCH};

    use attn_harness::runtime::{
        Background, BranchInfo, ConversationObservation, FileReport, PullRequest, RunRecordExtra,
        TurnStamps,
    };
    use attn_store::{SessionCostWrite, SessionExitScreen, SessionExitWrite};
    use attn_transcript::sessioncost::{Checkpoint, Source};

    let (_dir, world) = a_folder();
    let store = &world.store;
    let session = Session {
        id: attn_protocol::SessionID::new("rt-1"),
        agent: "claude".into(),
        directory: "/shop".into(),
        kind: attn_protocol::SessionKind::Terminal,
        ..Session::default()
    };
    store.add_checked(session, "Shop").await.unwrap();
    let t1 = UNIX_EPOCH + Duration::from_secs(1_750_000_001);
    let t2 = UNIX_EPOCH + Duration::from_secs(1_750_000_002);
    let t3 = UNIX_EPOCH + Duration::from_secs(1_750_000_003);
    let record = RuntimeRecord {
        core: RuntimeCore {
            live: true,
            state: attn_protocol::SessionState::WaitingInput,
            state_since: Some(t1),
            state_updated: Some(t2),
            last_seen: Some(t3),
            last_model_request_at: Some(t1),
            turn: TurnStamps {
                opened_at: Some(t2),
                settled_at: Some(t1),
                snoozed_until: Some(t3),
                agent_at: Some(t2),
                requested_at: Some(t1),
                capture_at: Some(t3),
                ..TurnStamps::default()
            },
            driver_run_id: "run-9".into(),
            driver_path: "/d/9".into(),
            branch: BranchInfo {
                branch: "main".into(),
                is_worktree: true,
                main_repo: "/repo".into(),
                repository: "o/r".into(),
                origin: "git@x:o/r".into(),
            },
            harness_title: "Checkout".into(),
            notification_stop: true,
            failure: "rate_limited".into(),
            pick_failure: "switch_failed".into(),
            ..RuntimeCore::default()
        },
        judged_through: Some(t2),
        conversation: ConversationObservation {
            native_id: "conv-1".into(),
            transcript_path: "/t/1.jsonl".into(),
            forked: false,
        },
        run_record_extra: RunRecordExtra {
            route: "r".into(),
            owner: "plug".into(),
            sequence: 7,
            note: "{\"k\":1}".into(),
        },
        pull_requests: std::sync::Arc::new(BTreeMap::from([(
            "o/r#1".into(),
            PullRequest {
                repository: "o/r".into(),
                number: 1,
                url: "https://github.com/o/r/pull/1".into(),
                sequence: 0,
            },
        )])),
        sent_files: std::sync::Arc::new(BTreeMap::from([(
            "/a".into(),
            FileReport {
                sequence: 3,
                at: Some(t1),
                away_from_home: true,
            },
        )])),
        edited_files: std::sync::Arc::new(BTreeMap::from([(
            "/b".into(),
            FileReport {
                sequence: 4,
                at: Some(t2),
                away_from_home: false,
            },
        )])),
        background: Background {
            reported: true,
            tasks: std::sync::Arc::default(),
        },
        ..RuntimeRecord::default()
    };
    let file_reports = record.encode_file_reports();
    let mut checkpoint = Checkpoint {
        initialized: true,
        ..Checkpoint::default()
    };
    checkpoint.sources.insert(
        "root".into(),
        Source {
            root: true,
            initialized: true,
            cursor: "42".into(),
            ..Source::default()
        },
    );
    let bundle = SessionRuntimeBundle {
        runtime: Some(record.clone()),
        cost: Some(SessionCostWrite {
            checkpoint,
            durable: true,
        }),
        exit_screen: Some(SessionExitWrite {
            screen: SessionExitScreen {
                session_id: attn_protocol::SessionID::new("rt-1"),
                text: "bye".into(),
                cols: 80,
                rows: 24,
                exit_code: 2,
                exit_signal: "SIGTERM".into(),
                ..SessionExitScreen::default()
            },
            at: t3,
        }),
        file_reports: Some(file_reports),
        pull_requests: Vec::new(),
        after_exit: None,
    };
    store
        .save_session_runtime_bundle("rt-1", bundle, Vec::new(), t3, |_| {})
        .await
        .unwrap();

    let loaded = store.load_runtime_record("rt-1").await.unwrap();
    assert!(loaded.session_known && loaded.runtime_known);
    assert_eq!(loaded.agent, "claude");
    assert_eq!(loaded.directory, "/shop".into());
    assert_eq!(loaded.record.core, record.core);
    assert_eq!(loaded.record.judged_through, Some(t2));
    assert_eq!(loaded.record.conversation, record.conversation);
    assert_eq!(loaded.record.run_record_extra, record.run_record_extra);
    assert_eq!(loaded.record.pull_requests, record.pull_requests);
    assert_eq!(loaded.record.sent_files, record.sent_files);
    assert_eq!(loaded.record.edited_files, record.edited_files);
    assert!(loaded.record.background.reported);
    assert!(loaded.cost.initialized);
    assert_eq!(loaded.cost.sources["root"].cursor, "42");
    let exit = loaded.record.exit.unwrap();
    assert_eq!(
        (exit.text.as_str(), exit.cols, exit.rows, exit.code),
        ("bye", 80, 24, 2)
    );
    assert_eq!(exit.signal, "SIGTERM");
    assert_eq!(exit.at, Some(t3));
    assert_eq!(store.session_runtime_home_id("rt-1").await, "");
    assert!(store.load_runtime_record("missing").await.is_none());
}

#[tokio::test]
async fn save_session_runtime_bundle_upserts_pull_requests_atomically_without_duplicate_facts() {
    use std::time::{Duration, UNIX_EPOCH};

    let (_dir, world) = a_folder();
    let store = &world.store;
    let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    store
        .add_checked(
            Session {
                id: attn_protocol::SessionID::new("pr-1"),
                agent: "claude".into(),
                directory: "/shop".into(),
                kind: attn_protocol::SessionKind::Terminal,
                ..Session::default()
            },
            "Shop",
        )
        .await
        .unwrap();

    let pr_write = attn_store::SessionPullRequestWrite {
        record: attn_store::SessionPullRequestRecord {
            session_id: attn_protocol::SessionID::new("pr-1"),
            pr_id: "acme/shop#42".into(),
            repository: "acme/shop".into(),
            number: 42,
            url: "https://github.com/acme/shop/pull/42".into(),
            ..attn_store::SessionPullRequestRecord::default()
        },
        fact: attn_rt::bus::Event::new("session.pull_request.changed", "pr-1"),
    };
    let mut record = RuntimeRecord::default();
    record.core.state = attn_protocol::SessionState::WaitingInput;
    let seen = std::sync::Arc::new(parking_lot::Mutex::new(Vec::new()));
    let seen_c = seen.clone();
    let outcome = store
        .save_session_runtime_bundle(
            "pr-1",
            SessionRuntimeBundle {
                runtime: Some(record.clone()),
                pull_requests: vec![pr_write.clone()],
                ..SessionRuntimeBundle::default()
            },
            Vec::new(),
            now,
            move |seqs| seen_c.lock().extend_from_slice(seqs),
        )
        .await
        .unwrap();
    assert!(outcome.found);
    assert!(outcome.saved);
    assert_eq!(outcome.seqs.len(), 1);
    assert_eq!(*seen.lock(), outcome.seqs);
    let prs = store.session_pull_requests("pr-1").await;
    assert_eq!(prs.len(), 1);
    assert_eq!(prs[0].pr_id, "acme/shop#42");

    let dup = store
        .save_session_runtime_bundle(
            "pr-1",
            SessionRuntimeBundle {
                runtime: Some(record.clone()),
                pull_requests: vec![pr_write.clone()],
                ..SessionRuntimeBundle::default()
            },
            Vec::new(),
            now,
            |_| {},
        )
        .await
        .unwrap();
    assert!(dup.found);
    assert!(dup.seqs.is_empty(), "duplicate PR emitted a bus event");

    let committed_missing = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = committed_missing.clone();
    let missing = store
        .save_session_runtime_bundle(
            "missing",
            SessionRuntimeBundle {
                runtime: Some(record),
                pull_requests: vec![attn_store::SessionPullRequestWrite {
                    record: attn_store::SessionPullRequestRecord {
                        session_id: attn_protocol::SessionID::new("missing"),
                        ..pr_write.record
                    },
                    fact: pr_write.fact,
                }],
                ..SessionRuntimeBundle::default()
            },
            Vec::new(),
            now,
            move |_| flag.store(true, std::sync::atomic::Ordering::SeqCst),
        )
        .await
        .unwrap();
    assert!(!missing.found);
    assert!(!missing.saved);
    assert!(missing.seqs.is_empty());
    assert!(!committed_missing.load(std::sync::atomic::Ordering::SeqCst));
    assert!(store.session_pull_requests("missing").await.is_empty());
}

#[tokio::test]
async fn the_kind_of_no_session_is_known_without_the_database() {
    let (_dir, world) = a_folder();
    let asked = pin!(world.store.session_kind(""));
    let answer = asked.poll(&mut Context::from_waker(Waker::noop()));
    assert_eq!(answer, Poll::Ready(None));
}

#[tokio::test]
async fn text_that_is_edited_live_is_refused_when_it_would_be_saved_altered() {
    let (dir, world) = a_folder();
    let store = &world.store;
    let damaged = "CAST(x'7b2261223a22ff227d' AS TEXT)";
    let statements = [
        format!(
            "INSERT INTO live_docs (path, written_rev, written) VALUES ('/file', 1, {damaged}), ('/op', 1, '{{}}')"
        ),
        format!("INSERT INTO live_doc_ops (path, rev, entry) VALUES ('/op', 2, {damaged})"),
        format!(
            "INSERT INTO attndoc_sidecar (profile_id, doc_key, state, updated_at) VALUES ('p', 'doc', {damaged}, '')"
        ),
    ];
    play::execute(&dir.path().join("home.db"), &statements);
    assert!(store.live_doc("/file").await.is_err());
    assert!(store.live_doc("/op").await.is_err());
    assert!(store.for_profile("p").attndoc_sidecar("doc").await.is_err());
}

#[tokio::test]
async fn a_home_desktop_that_cannot_be_put_first_keeps_its_tiles() {
    let (dir, world) = a_folder();
    let store = &world.store;
    let (profile, desktop) = store.create_profile("Work", "").await.unwrap();
    store.list_home_desktop(true);
    let statements = [
        "UPDATE desktops SET tree_json = '' WHERE kind = 'home'".to_string(),
        format!(
            "CREATE TRIGGER stays BEFORE UPDATE OF order_key ON desktops WHEN NEW.id = '{}' BEGIN SELECT RAISE(ABORT, 'stays'); END",
            desktop.id
        ),
    ];
    play::execute(&dir.path().join("home.db"), &statements);
    let profile_store = store.for_profile(profile.id.as_str());
    let before = profile_store.home_desktop().await.unwrap();
    let refused = profile_store.reset_home_desktop().await.unwrap_err();
    assert_eq!(refused.to_string(), "stays");
    assert_eq!(profile_store.home_desktop().await.unwrap(), before);
}

#[tokio::test]
async fn a_backup_is_a_whole_home_that_only_its_owner_reads() {
    let (dir, world) = a_folder();
    let (store, backups) = (&world.store, dir.path().join("backups"));
    let set = store.set_setting("theme", "dark", Vec::new());
    set.await.unwrap();
    let first = store.home().backup_now(&backups).await.unwrap();
    let second = store.home().backup_now(&backups).await.unwrap();
    assert_ne!(first, second);
    let names = files::here(|fs| fs.read_dir(&backups)).unwrap();
    assert_eq!(names.len(), 2);
    for backup in [first, second] {
        assert_eq!(the_theme_in(&backup), "dark");
        use std::os::unix::fs::PermissionsExt;
        let about = files::here(|fs| fs.metadata(&backup)).unwrap();
        assert_eq!(about.permissions().mode() & 0o777, 0o600);
    }
    store.close().await.unwrap();
    let refused = store.home().backup_now(&backups).await.unwrap_err();
    assert_eq!(refused.to_string(), "sql: database is closed");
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
    let saved = the_theme_in(&dir.path().join("home.db"));
    assert_eq!(store.setting("theme"), saved);
}

fn the_theme_in(home: &Path) -> String {
    let conn = rusqlite::Connection::open(home).unwrap();
    let query = "SELECT value FROM settings WHERE key = 'theme'";
    conn.query_row(query, [], |row| row.get(0)).unwrap()
}

#[tokio::test]
async fn home_db_alone_has_every_write_once_the_store_is_closed() {
    let (dir, world) = a_folder();
    let (store, ctx) = (&world.store, CancelCtx::background());
    for (key, value) in [("theme", "dark"), ("projects_directory", "/src")] {
        store.set_setting(key, value, Vec::new()).await.unwrap();
    }
    let copied = vec![a_setting("light")];
    let copied = store.mirror().apply_copy(&ctx, "home-1", copied).await;
    copied.unwrap();
    let another_process = ["home", "machine", "mirror"].map(|file| {
        let file = dir.path().join(format!("{file}.db"));
        let conn = rusqlite::Connection::open(&file).unwrap();
        let count = "SELECT count(*) FROM sqlite_master";
        conn.query_row(count, [], |_| Ok(())).unwrap();
        (conn, file)
    });
    store.close().await.unwrap();
    for (_, file) in &another_process {
        let wal = files::here(|fs| fs.metadata(format!("{}-wal", file.display())));
        assert_eq!(wal.unwrap().len(), 0, "{}", file.display());
    }
    let home = &another_process[0].1;
    let copy = dir.path().join("copy.db");
    let content = files::here(|fs| fs.read(home)).unwrap();
    files::here(|fs| fs.write(&copy, content, 0o600)).unwrap();
    assert_eq!(the_theme_in(&copy), "dark");
}

#[tokio::test]
async fn a_close_says_when_home_db_did_not_get_its_writes() {
    let (dir, world) = a_folder();
    let home = dir.path().join("home.db");
    files::here(|fs| fs.rename(&home, dir.path().join("moved.db"))).unwrap();
    files::here(|fs| fs.create_dir(&home, 0o700)).unwrap();
    let refused = world.store.close().await.unwrap_err().to_string();
    assert!(refused.contains("home.db"), "{refused}");
}

#[tokio::test]
async fn a_close_that_nobody_waited_for_can_be_asked_again() {
    let (dir, world) = a_folder();
    let (held, is_held) = tokio::sync::oneshot::channel();
    let (go_on, goes_on) = std::sync::mpsc::channel();
    let (home, to) = (world.store.home(), dir.path().join("copy.db"));
    let snapshot = tokio::spawn(async move {
        let hold = move |_: &Path| {
            held.send(()).unwrap();
            goes_on.recv().unwrap();
            Ok(())
        };
        home.snapshot(&to, hold).await
    });
    is_held.await.unwrap();
    let store = world.store.clone();
    let mut close = Box::pin(async move { store.close().await });
    let set = async || world.store.set_setting("theme", "dark", Vec::new()).await;
    loop {
        tokio::select! {
            biased;
            closed = &mut close => panic!("closed beside a snapshot: {closed:?}"),
            set = set() => if set.is_err() { break },
        }
    }
    drop(close);
    go_on.send(()).unwrap();
    snapshot.await.unwrap().unwrap();
    world.store.close().await.unwrap();
}

#[tokio::test]
async fn a_snapshot_makes_no_home_db_where_it_was_taken_away() {
    let (dir, world) = a_folder();
    let (home, to) = (dir.path().join("home.db"), dir.path().join("copy.db"));
    files::here(|fs| fs.remove_file(&home)).unwrap();
    world
        .store
        .home()
        .snapshot(&to, |_| Ok(()))
        .await
        .unwrap_err();
    assert!(!home.exists());
}

#[tokio::test]
async fn a_snapshot_of_a_closed_store_is_refused_and_makes_no_home_db() {
    let (dir, world) = a_folder();
    let (home, to) = (dir.path().join("home.db"), dir.path().join("copy.db"));
    world.store.close().await.unwrap();
    files::here(|fs| fs.remove_file(&home)).unwrap();
    let refused = world.store.home().snapshot(&to, |_| Ok(())).await;
    assert_eq!(refused.unwrap_err().to_string(), "sql: database is closed");
    assert!(!home.exists());
}

#[tokio::test]
async fn a_worktree_counts_for_its_repository_and_a_folder_that_is_gone_is_forgotten() {
    let (dir, world) = a_folder();
    let store = &world.store;
    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    let git_dir = format!("gitdir: {}\n", at("main/.git/worktrees/linked"));
    files::here(|fs| {
        fs.create_dir_all(at("main/.git/worktrees/linked"), 0o755)?;
        fs.write(
            at("main/.git/worktrees/linked/commondir"),
            b"../..\n",
            0o644,
        )?;
        fs.write(at("main/.git/HEAD"), b"ref: refs/heads/main\n", 0o644)?;
        fs.create_dir_all(at("linked/inside"), 0o755)?;
        fs.write(at("linked/.git"), git_dir, 0o644)?;
        fs.create_dir_all(at("gone"), 0o755)
    })
    .unwrap();
    let work = store.for_profile("work");
    for name in ["main", "linked/inside", "gone"] {
        let (own, path) = (store.machine_id(), at(name));
        work.upsert_recent_location(own, &path, "").await;
    }
    files::here(|fs| fs.remove_dir_all(at("gone"))).unwrap();
    let found = work.recent_locations(0, true).await;
    let main = at("main");
    let [location] = &found[..] else {
        panic!("one repository: {found:?}");
    };
    assert_eq!((&location.path, location.use_count), (&main, 2));
    assert_eq!(location.repo_root.as_ref(), Some(&main));
    store.close().await.unwrap();
    let rows = &play::read_rows(dir.path())["home.recent_locations"];
    let paths: Vec<_> = rows.iter().map(|row| row["path"].clone()).collect();
    assert_eq!(paths, [json!(main)]);
}

#[tokio::test]
async fn a_folder_under_an_empty_git_folder_counts_for_no_repository() {
    let (dir, world) = a_folder();
    let store = &world.store;
    let photos = dir.path().join("downloads/photos");
    files::here(|fs| {
        fs.create_dir_all(dir.path().join("downloads/.git"), 0o755)?;
        fs.create_dir_all(&photos, 0o755)
    })
    .unwrap();
    let photos = photos.to_str().unwrap();
    let work = store.for_profile("work");
    work.upsert_recent_location(store.machine_id(), photos, "")
        .await;
    let found = work.recent_locations(0, true).await;
    let [location] = &found[..] else {
        panic!("one folder: {found:?}");
    };
    assert_eq!((&*location.path, &location.repo_root), (photos, &None));
}

#[tokio::test]
async fn what_is_remembered_of_documents_forgets_those_of_a_deleted_profile() {
    let (_dir, world) = a_folder();
    let (store, docs) = (&world.store, world.store.documents());
    let (profile, _) = store.create_profile("Work", "").await.unwrap();
    docs.define(Schema::declare("core/garden", "seeds", &[], &[]).unwrap())
        .await
        .unwrap();
    let seed = json!({"id": "s-1", "profile_id": profile.id, "status": "harvested"});
    let put = Write {
        namespace: "core/garden".into(),
        collection: "seeds".into(),
        id: "s-1".into(),
        change: Change::Put(seed.to_string()),
        expected: None,
    };
    docs.commit(put).await.unwrap();
    let of = docs.collection("core/garden", "seeds").await.unwrap();
    let memo = DocumentsMemo::default();
    let seeds = || {
        let read = || async { Ok(docs.all(&of).await?.len()) };
        docs.remember(&memo, &of, read, |kept, _| async move { Ok(kept) })
    };
    assert_eq!(seeds().await.unwrap(), 1);
    let revision = store
        .live_profile(profile.id.as_str())
        .await
        .unwrap()
        .revision;
    let facts = DeleteProfileFacts::default();
    let deleted = store
        .delete_profile(profile.id.as_str(), revision, 0, facts)
        .await;
    deleted.unwrap();
    assert_eq!(seeds().await.unwrap(), 0);
}

#[tokio::test]
async fn a_modules_tile_keeps_its_file_when_its_outpost_is_pinned_under_a_new_id() {
    let (dir, world) = a_folder();
    an_outpost(dir.path());
    let (profile, desktop) = world.store.create_profile("Work", "").await.unwrap();
    let tile = |id: &str, subject: Value| {
        let params = json!({"module": "video", "screen": "player", "subject": subject});
        json!({"type": "tile", "tile_id": id, "tile_kind": "module", "tile_params": params.to_string()})
    };
    let shown_on = |machine: &str| {
        let subjects = [
            json!({"attn": "file", "machine": machine, "path": "/srv/a <b>.mp4"}),
            json!({"attn": "folder", "machine": machine, "path": "/srv/dir"}),
            json!({"attn": "file", "machine": "other", "path": "/srv/demo.mp4"}),
            json!({"attn": "file", "path": "/srv/box.mp4"}),
            json!({"machine": "box", "path": "/srv/untagged.mp4"}),
            json!({"machine": "box"}),
        ];
        let tiles = (subjects.into_iter().enumerate())
            .map(|(at, subject)| tile(&format!("tile-{at}"), subject));
        json!({"type": "split", "split_id": "s", "direction": "vertical", "children": tiles.collect::<Vec<_>>()})
    };
    let conn = rusqlite::Connection::open(dir.path().join("home.db")).unwrap();
    let place = "UPDATE desktops SET tree_json = ?, active_pane_id = 'tile-0' WHERE id = ?";
    conn.execute(place, [&shown_on("box").to_string(), &desktop.id])
        .unwrap();
    let pinned = world
        .store
        .pin_outpost("box", "moved", "hk", "d", Vec::new());
    pinned.await.unwrap();

    let after = world
        .store
        .for_profile(profile.id.as_str())
        .get_desktop(&desktop.id)
        .await
        .unwrap();
    let params = |tree: Value| -> Vec<Value> {
        (tree["children"].as_array().unwrap().iter())
            .map(|tile| serde_json::from_str(tile["tile_params"].as_str().unwrap()).unwrap())
            .collect()
    };
    let kept = tile_leaves(&after.tree).into_iter();
    let kept: Vec<Value> = kept
        .map(|leaf| serde_json::from_str(&leaf.tile_params).unwrap())
        .collect();
    assert_eq!(kept, params(shown_on("moved")));
    assert_eq!(after.active_pane_id, "tile-0");
}

#[tokio::test]
async fn a_home_that_routes_to_an_outpost_by_its_id_still_does_once_it_is_pinned_under_a_new_id() {
    let (dir, world) = a_folder();
    an_outpost(dir.path());
    let store = &world.store;
    let set = store.set_setting("delegation.routing", "box", Vec::new());
    set.await.unwrap();
    let pinned = store.pin_outpost("box", "moved", "hk", "d", Vec::new());
    assert!(pinned.await.unwrap().settings);
    assert_eq!(store.setting("delegation.routing"), "moved");
}

#[tokio::test]
async fn what_is_remembered_of_documents_follows_an_outpost_pinned_under_a_new_id() {
    let (dir, world) = a_folder();
    an_outpost(dir.path());
    let docs = world.store.documents();
    let bodies = [
        ("dispatches", json!({"machine": "box"})),
        ("beds", json!({"repo_paths": [{"machine": "box"}]})),
    ];
    for (name, body) in bodies {
        let schema = Schema::declare("core/garden", name, &[], &[]).unwrap();
        docs.define(schema).await.unwrap();
        let put = Write {
            namespace: "core/garden".into(),
            collection: name.into(),
            id: "one".into(),
            change: Change::Put(body.to_string()),
            expected: None,
        };
        docs.commit(put).await.unwrap();
    }
    let dispatches = docs.collection("core/garden", "dispatches").await.unwrap();
    let beds = docs.collection("core/garden", "beds").await.unwrap();
    let memos = [DocumentsMemo::default(), DocumentsMemo::default()];
    let remembered = async || {
        let mut bodies = Vec::new();
        for (memo, of) in memos.iter().zip([&dispatches, &beds]) {
            let read = || async { Ok(docs.all(of).await?.remove(0).body) };
            let kept = docs.remember(memo, of, read, |kept, _| async move { Ok(kept) });
            bodies.push(kept.await.unwrap());
        }
        bodies
    };
    let of = |machine: &str| {
        [
            json!({"machine": machine}).to_string(),
            json!({"repo_paths": [{"machine": machine}]}).to_string(),
        ]
    };
    assert_eq!(remembered().await, of("box"));
    let pinned = world
        .store
        .pin_outpost("box", "moved", "hk", "d", Vec::new());
    pinned.await.unwrap();
    assert_eq!(remembered().await, of("moved"));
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
    let log = EventLog::new(store.database(), Box::new(trim_garden_receipts));
    let nothing = log.append(Vec::new(), std::time::SystemTime::UNIX_EPOCH);
    assert!(nothing.await.unwrap().is_empty());
    let rows = play::read_rows(dir.path());
    assert_eq!(
        rows["home.settings"],
        [json!({"key": "theme", "value": "dark"})]
    );
}
