//! The chat log's file from build to build, and what a chat's readers wait for.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs;
use std::path::{Path, PathBuf};

use attn_harness::RawJson;
use attn_harness::chatlog::{
    self, Add, Applied, Approval, ApprovalState, Assistant, Batch, Call, Change, Chat, Data,
    Desired, End, FILE_NAME, Log, Outcome, Removed, ToolKind, User, migrations, snapshot,
};
use attn_harness::timeline::{Harnesses, Query, read_rows, source};
use attn_protocol::{ChatFromKind, SessionPlacePicture};
use attn_rt::CancelCtx;
use attn_rt::files::here;
use rusqlite::Connection;
use serde_json::Value;
use tempfile::TempDir;

fn open(path: &Path) -> Result<Log, attn_harness::Error> {
    here(|fs| Log::open(fs, path.to_str().unwrap()))
}

fn new_log() -> (TempDir, PathBuf, Log) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(FILE_NAME);
    let log = open(&path).unwrap();
    (folder, path, log)
}

/// Go's migrations, as their folder has them.
fn go_migrations() -> Vec<(i64, String)> {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../internal/chatlog/migrations"
    );
    let files = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().path());
    let mut files: Vec<_> = files
        .map(|path| {
            let name = path.file_name().unwrap().to_str().unwrap();
            (
                name.split_once('_').unwrap().0.parse().unwrap(),
                fs::read_to_string(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

/// A log that holds every migration before that version, and then these rows.
fn log_before(version: i64, rows: &str) -> (TempDir, Log) {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join(FILE_NAME);
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TABLE schema_migrations (version INTEGER PRIMARY KEY)")
        .unwrap();
    for (applied, text) in go_migrations()
        .into_iter()
        .filter(|(found, _)| *found < version)
    {
        db.execute_batch(&text).unwrap();
        db.execute(
            "INSERT INTO schema_migrations (version) VALUES (?)",
            [applied],
        )
        .unwrap();
    }
    db.execute_batch(rows).unwrap();
    drop(db);
    let log = open(&path).unwrap();
    (folder, log)
}

#[test]
fn this_build_knows_every_migration_that_go_has() {
    let go: Vec<_> = go_migrations()
        .into_iter()
        .map(|(version, _)| version)
        .collect();
    assert_eq!(migrations().collect::<Vec<_>>(), go);
}

#[tokio::test]
async fn a_log_that_a_newer_build_migrated_is_refused() {
    let (_folder, path, log) = new_log();
    log.close().await;
    open(&path).unwrap().close().await;
    let db = Connection::open(&path).unwrap();
    db.execute_batch("INSERT INTO schema_migrations (version) VALUES (9007199254740991)")
        .unwrap();
    drop(db);
    let refused = open(&path).err().unwrap().to_string();
    assert!(
        refused.contains("contains migration 9007199254740991, which"),
        "{refused}"
    );
}

#[tokio::test]
async fn chats_from_before_know_what_they_want_and_what_their_session_has() {
    let (_folder, log) = log_before(
        1797817781580891,
        r#"INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, out_seq, harness, leaving_for)
        VALUES ('settled', 5, 'sess-1', '', 'inc-1/agent-1', 100, 2, 'claude', ''),
               ('compacted', 6, 'sess-2', '', 'inc-1/agent-2', 120, 2, 'opencode', ''),
               ('leaving', 4, 'sess-3', '', 'inc-1/agent-3', 80, 1, 'claude', '{"harness":"codex","model":"gpt-6.2-astra","effort":"high"}');
        INSERT INTO entry (chat, seq, id, kind, data, changed) VALUES
        ('settled', 1, 'i/1', 'notice', '{"event":"instructions","instructions":2,"at":1}', 1),
        ('settled', 2, 'm/1', 'notice', '{"event":"model","model":{"harness":"claude","id":"opus","effort":"high"},"at":2}', 2),
        ('compacted', 1, 'i/1', 'notice', '{"event":"instructions","instructions":1,"at":1}', 1),
        ('compacted', 2, 'c/1', 'notice', '{"event":"compacted","compaction":{"trigger":"full"},"at":2}', 2),
        ('compacted', 3, 'm/1', 'notice', '{"event":"model","model":{"harness":"opencode","id":"m1"},"at":3}', 3),
        ('leaving', 1, 'i/1', 'notice', '{"event":"instructions","instructions":3,"at":1}', 1);"#,
    );
    let settled = log.chat("settled").head().await.unwrap();
    let desired = |harness: &str, model: &str, instructions_version| Desired {
        harness: harness.into(),
        model: model.into(),
        effort: "high".into(),
        instructions_version,
        ..Desired::default()
    };
    assert_eq!(
        (settled.desired, settled.desired_gen),
        (desired("claude", "opus", 2), 1)
    );
    let applied = Applied {
        agent: "agent-1".into(),
        harness: "claude".into(),
        model: "opus".into(),
        effort: "high".into(),
        instructions_version: 2,
        instructed: true,
        desired_gen: 1,
        ..Applied::default()
    };
    assert_eq!(settled.applied, applied);
    let compacted = log.chat("compacted").head().await.unwrap().applied;
    assert_eq!(
        (compacted.instructed, compacted.instructions_version),
        (false, 1)
    );
    let leaving = log.chat("leaving").head().await.unwrap();
    assert_eq!(leaving.desired, desired("codex", "gpt-6.2-astra", 3));
}

#[tokio::test]
async fn a_chat_from_before_knows_which_instructions_its_session_was_opened_with() {
    let (_folder, log) = log_before(
        1797991695810989,
        r#"INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, out_seq, applied) VALUES
        ('in-session', 1, 's', '', '', 0, 0, '{"harness":"codex","instructions_version":7,"instructed":true,"instructions_in_session":true}'),
        ('in-prompt', 1, 's', '', '', 0, 0, '{"harness":"opencode","instructions_version":7,"instructed":true}'),
        ('new', 0, '', '', '', 0, 0, '');"#,
    );
    let told = |harness: &str| Applied {
        harness: harness.into(),
        instructions_version: 7,
        instructed: true,
        ..Applied::default()
    };
    let in_session = Applied {
        instructions_in_session: true,
        instructions_loaded: 7,
        ..told("codex")
    };
    for (id, want) in [
        ("in-session", in_session),
        ("in-prompt", told("opencode")),
        ("new", Applied::default()),
    ] {
        assert_eq!(log.chat(id).head().await.unwrap().applied, want, "{id}");
    }
}

#[tokio::test]
async fn what_attn_handed_a_chat_before_its_own_entry_kind_reads_as_attns() {
    let (_folder, log) = log_before(
        1797918457035873,
        r#"INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, out_seq) VALUES ('c', 3, 's', '', '', 0, 0);
        INSERT INTO entry (chat, seq, id, kind, data, changed) VALUES
        ('c', 1, 'u/1', 'user', '{"input":"1","author":{"id":"person:you","name":"You"},"text":"hello","at":1}', 1),
        ('c', 2, 'u/2', 'user', '{"input":"2","author":{"id":"attn","name":"attn"},"text":"you have mail","at":2}', 2);
        INSERT INTO input (chat, seq, id, author_id, author_name, text, turn, state) VALUES
        ('c', 1, '3', 'person:you', 'You', 'and now?', 'queue', 'stored'),
        ('c', 2, '4', 'attn', 'attn', 'more mail', 'queue', 'stored');"#,
    );
    let chat = log.chat("c");
    let read = chat.page(0, 10).await.unwrap().entries;
    let [Data::User(_), Data::Attn(mail)] = [&*read[0].data, &*read[1].data] else {
        panic!("the log holds {read:?}");
    };
    assert_eq!(
        (
            &mail.input[..],
            &mail.from.name[..],
            &mail.text[..],
            mail.at
        ),
        ("2", "attn", "you have mail", 2)
    );
    let stored = chat.stored().await.unwrap();
    let from: Vec<_> = stored
        .into_iter()
        .map(|input| input.from.map(|from| (from.kind, from.name)))
        .collect();
    assert_eq!(
        from,
        [
            None,
            Some((ChatFromKind::from("attn".to_string()), "attn".into()))
        ]
    );
}

fn session(id: &str) -> Batch {
    Batch {
        agent_session: id.into(),
        ..Batch::default()
    }
}

#[tokio::test]
async fn a_copy_of_a_log_holds_its_uncheckpointed_commits_and_leaves_it_as_it_was() {
    let (folder, live, log) = new_log();
    log.chat("c-1").commit(session("agent-1")).await.unwrap();
    let killed = folder.path().join("killed").join(FILE_NAME);
    fs::create_dir(killed.parent().unwrap()).unwrap();
    let with = |path: &Path, suffix: &str| PathBuf::from(format!("{}{suffix}", path.display()));
    for suffix in ["", "-wal"] {
        fs::copy(with(&live, suffix), with(&killed, suffix)).unwrap();
    }
    let (of_killed, of_open) = (
        folder.path().join("killed.db"),
        folder.path().join("open.db"),
    );
    here(|fs| snapshot(fs, killed.to_str().unwrap(), of_killed.to_str().unwrap())).unwrap();
    log.backup_to(of_open.to_str().unwrap()).await.unwrap();
    for suffix in ["", "-wal"] {
        let bytes = |path: &Path| fs::read(with(path, suffix)).unwrap();
        assert_eq!(
            bytes(&killed),
            bytes(&live),
            "the copy changed the log's {suffix:?} file"
        );
    }
    for copy in [of_killed, of_open] {
        let head = open(&copy).unwrap().chat("c-1").head().await.unwrap();
        assert_eq!(head.agent_session, "agent-1", "{copy:?}");
    }
}

#[tokio::test]
async fn a_reader_waits_until_the_chat_moves_or_is_removed_or_the_reader_leaves() {
    let (_folder, _, log) = new_log();
    let chat = log.chat("c");
    let ctx = CancelCtx::background();
    let first = chat.commit(session("a")).await.unwrap().position;
    assert_eq!(log.chat("c").wait(&ctx, first - 1).await.unwrap(), first);

    let (waited, moved) = tokio::join!(chat.wait(&ctx, first), chat.commit(session("b")));
    let position = moved.unwrap().position;
    assert_eq!(waited.unwrap(), position);
    assert!(position > first);

    let (leaving, guard) = ctx.with_cancel();
    let (waited, ()) = tokio::join!(chat.wait(&leaving, position), async { leaving.cancel() });
    assert_eq!(waited.unwrap_err().to_string(), "context canceled");
    drop(guard);

    let (waited, removed) = tokio::join!(chat.wait(&ctx, position), log.remove("c"));
    removed.unwrap();
    assert!(waited.unwrap_err().is::<Removed>());
    assert_eq!(log.chat("c").head().await.unwrap().position, 0);
}

#[tokio::test]
async fn a_chat_keeps_its_pictures_until_it_is_removed() {
    let (folder, _, log) = new_log();
    let chat = log.chat("c");
    let picture = |data: &str| SessionPlacePicture {
        id: "p1".into(),
        media_type: "image/png".into(),
        data_base64: data.into(),
        width: 2,
        height: 3,
    };
    let kept = chat
        .keep_pictures(vec![picture("aGVs\nbG8=")])
        .await
        .unwrap();
    assert_eq!(
        (
            &kept[0].id[..],
            &kept[0].media_type[..],
            kept[0].width,
            kept[0].height
        ),
        ("p1", "image/png", 2, 3)
    );
    chat.keep_pictures(vec![picture("b3RoZXI=")]).await.unwrap();
    assert_eq!(chat.read_picture("p1").await.unwrap(), "aGVsbG8=");
    let kept = folder.path().join("chat-pictures/c");
    assert_eq!(fs::read(kept.join("p1")).unwrap(), b"hello");
    let refused = chat
        .keep_pictures(vec![SessionPlacePicture {
            id: "p2".into(),
            ..picture("!!!!")
        }])
        .await;
    let refused = refused.unwrap_err().to_string();
    assert_eq!(
        refused,
        "keep the picture p2: illegal base64 data at input byte 0"
    );
    log.remove("c").await.unwrap();
    assert!(!kept.exists());
    assert_eq!(chatlog::pictures_dir("/d", "c"), "/d/chat-pictures/c");
}

fn call(name: &str, server: &str, title: &str, status: &str, input: &str) -> Call {
    Call {
        tool: ToolKind::OTHER,
        name: name.into(),
        server: server.into(),
        title: title.into(),
        status: status.to_string().into(),
        input: RawJson::new(input),
        started: 1,
        ..Call::default()
    }
}

fn read_file() -> Data {
    Data::Call(Box::new(Call {
        tool: ToolKind::READ,
        ..call("Read", "", "", "done", "{}")
    }))
}

fn say_call(status: &str) -> Call {
    call(
        "mcp__attn__say",
        "attn",
        "say",
        status,
        r#"{"markdown":"hello"}"#,
    )
}

fn text(text: &str, sent: bool) -> Data {
    let text = text.into();
    Data::Assistant(Assistant { text, sent, at: 1 })
}

/// A chat under sent whose agent did these things in answer to a message.
async fn run_of(log: &Log, id: &str, did: Vec<Data>, ended: bool) -> Chat {
    let chat = log.chat(id);
    let asked = Data::User(User {
        text: "hi".into(),
        at: 1,
        ..User::default()
    });
    let end = Data::End(End {
        outcome: Outcome::ANSWERED,
        shows: "sent".into(),
        at: 2,
        ..End::default()
    });
    let run = std::iter::once(asked)
        .chain(did)
        .chain(ended.then_some(end));
    let entries = run.enumerate().map(|(i, data)| {
        let id = format!("e/{i}");
        Change::Add(Add { id, data })
    });
    let batch = Batch {
        entries: entries.collect(),
        applied: Some(Applied {
            shows: "sent".into(),
            ..Applied::default()
        }),
        ..Batch::default()
    };
    chat.commit(batch).await.unwrap();
    chat
}

fn drawn(rows: impl IntoIterator<Item = Value>) -> String {
    let told = rows
        .into_iter()
        .map(|row| match row["_tag"].as_str().unwrap() {
            "assistant" => row["text"].as_str().unwrap().to_string(),
            "call" => {
                format!("{} {} {}", row["name"], row["status"], row["calls"]).replace('"', "")
            }
            "work" => format!("work {}", row["calls"]).replace('"', ""),
            tag => tag.into(),
        });
    told.collect::<Vec<_>>().join(", ")
}

async fn rows_of(chat: &Chat, query: Query) -> Vec<Value> {
    let page = read_rows(chat, query).await.unwrap();
    let rows = page.rows.iter();
    rows.map(|row| serde_json::from_str(row.json.get()).unwrap())
        .collect()
}

/// The rows of the whole chat, and then those of each of its work rows opened.
async fn seen(chat: &Chat) -> String {
    let rows = rows_of(chat, Query::default()).await;
    let mut seen = vec![drawn(rows.clone())];
    for work in rows.iter().filter(|row| row["_tag"] == "work") {
        let query = Query {
            from: work["from"].as_i64().unwrap(),
            to: work["to"].as_i64().unwrap(),
            work: work["id"].as_str().unwrap().into(),
            ..Query::default()
        };
        seen.push(drawn(rows_of(chat, query).await));
    }
    seen.join(" | ")
}

#[tokio::test]
async fn a_say_call_that_sent_draws_nothing_and_counts_nowhere() {
    let (_folder, _, log) = new_log();
    let call_data = |call: Call| Data::Call(Box::new(call));
    let say = |status: &str| call_data(say_call(status));
    let sent = || text("sent", true);
    let decided = |state: ApprovalState, status: &str| {
        let approval = Some(Approval {
            state,
            ..Approval::default()
        });
        call_data(Call {
            approval,
            ..say_call(status)
        })
    };
    let under = |parent: &str, call: Call| {
        let parent = parent.into();
        call_data(Call { parent, ..call })
    };
    let through = |input: &str| call_data(call("execute", "", "a title", "done", input));
    let task = || call_data(call("Task", "", "", "done", "{}"));
    let runs = [
        (
            "only say",
            vec![say("done"), sent()],
            true,
            "user, sent, turn",
        ),
        (
            "say and one other call",
            vec![read_file(), say("done"), sent()],
            true,
            "user, Read done null, sent, turn",
        ),
        (
            "say among several calls and a folded text",
            vec![
                read_file(),
                text("aside", false),
                say("done"),
                read_file(),
                sent(),
            ],
            true,
            "user, work {read:2}, sent, turn | Read done null, aside, Read done null",
        ),
        (
            "Codex's own form",
            vec![
                through(r#"{"server":"attn","tool":"say","arguments":{"markdown":"hello"}}"#),
                sent(),
            ],
            true,
            "user, sent, turn",
        ),
        (
            "agy's own form",
            vec![
                through(
                    r#"{"Arguments":{"markdown":"hello"},"ServerName":"attn","ToolName":"say"}"#,
                ),
                sent(),
            ],
            true,
            "user, sent, turn",
        ),
        (
            "a subagent's say",
            vec![
                task(),
                under("e/1", say_call("done")),
                under("e/1", call("Grep", "", "", "done", "{}")),
                sent(),
            ],
            true,
            "user, Task done {other:1}, sent, turn",
        ),
        ("a running say", vec![say("running")], false, "user"),
        (
            "a say that failed",
            vec![read_file(), say("failed"), text("done", false)],
            true,
            "user, work {other:1,read:1}, done, turn | Read done null, mcp__attn__say failed null",
        ),
        (
            "a say that the run's end cut off",
            vec![say("running"), text("done", false)],
            true,
            "user, mcp__attn__say interrupted null, done, turn",
        ),
        (
            "a say that waits for the person",
            vec![decided(ApprovalState::WAITING, "running")],
            false,
            "user, mcp__attn__say running null",
        ),
        (
            "a say that the person refused",
            vec![decided(ApprovalState::REFUSED, "done"), text("done", false)],
            true,
            "user, mcp__attn__say done null, done, turn",
        ),
        (
            "say of another server",
            vec![
                read_file(),
                call_data(call("mcp__other__say", "other", "say", "done", "{}")),
                through(
                    r#"{"server":"other","tool":"say","arguments":{"tool":"say","server":"attn"}}"#,
                ),
                sent(),
            ],
            true,
            "user, work {other:2,read:1}, sent, turn | Read done null, mcp__other__say done null, execute done null",
        ),
    ];
    for (name, did, ended, want) in runs {
        let chat = run_of(&log, name, did, ended).await;
        assert_eq!(seen(&chat).await, want, "{name}");
    }

    let steps = (0..80).flat_map(|_| [read_file(), say("done")]);
    let did = steps.chain([sent()]).collect();
    let chat = run_of(&log, "longer than the window", did, false).await;
    let mut watching = source(chat, "c", Harnesses::default());
    let load = watching(CancelCtx::background()).await.unwrap();
    let load: Value = serde_json::from_slice(&load.bytes).unwrap();
    let rows = load[0]["timeline"]["rows"].as_array().unwrap().clone();
    assert_eq!(
        drawn(rows),
        "work {read:24}, sent",
        "the window of a long run"
    );
}
