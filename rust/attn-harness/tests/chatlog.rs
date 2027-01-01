//! What a chat from a build before reads as, and what a chat's readers wait for.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::path::Path;
use std::sync::Arc;

use attn_foundation::launchmodel::LaunchModel;
use attn_harness::cause;
use attn_harness::chat_commands::{EffortAvailability, builtin_chat_commands};
use attn_harness::chatlog::{
    self, Add, AdmitRequest, Applied, Approval, ApprovalState, Assistant, Attn, Author, Batch,
    Call, CallInput, Change, Chat, CompactTrigger, Compaction, Conflict, Data, Desired, End,
    Ending, FILE_NAME, Failure, FailureKind, Hold, Input, InputChange, InputState, Log, Mark, Move,
    Notice, NoticeEvent, Outcome, Reasoning, Removed, RequestCommand, RequestStatus, SlashCommand,
    SlashCommands, ToolKind, User, migrations,
};
use attn_harness::timeline::{Harnesses, Query, read_rows, source};
use attn_protocol::{ChatFromKind, SessionPlacePicture};
use attn_rt::CancelCtx;
use attn_rt::files::here;
use rusqlite::Connection;
use serde_json::Value;
use tempfile::TempDir;

fn open(folder: &Path) -> Result<Log, attn_harness::Error> {
    here(|fs| Log::open(fs, folder.to_str().unwrap(), Arc::new(|_| {})))
}

fn new_log() -> (TempDir, Log) {
    let folder = tempfile::tempdir().unwrap();
    let log = open(folder.path()).unwrap();
    (folder, log)
}

/// Go's migrations, as their folder has them.
fn go_migrations() -> Vec<(i64, String)> {
    let folder = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/chatlog/migrations");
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
fn file_before(version: i64, rows: &str) -> TempDir {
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
    folder
}

fn log_before(version: i64, rows: &str) -> (TempDir, Log) {
    let folder = file_before(version, rows);
    let log = open(folder.path()).unwrap();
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
    let newer = "INSERT INTO schema_migrations (version) VALUES (9007199254740991)";
    let folder = file_before(i64::MAX, newer);
    let refused = open(folder.path()).err().unwrap().to_string();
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
        model: LaunchModel::recorded(model),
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
    assert_eq!(from, [None, Some((ChatFromKind::Attn, "attn".into()))]);
}

#[tokio::test]
async fn the_ends_of_a_log_from_before_the_failure_record_read_with_a_kind() {
    let (_folder, log) = log_before(
        1798411668213407,
        r#"INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, out_seq) VALUES ('c', 9, 's', '', '', 0, 0);
        INSERT INTO entry (chat, seq, id, kind, data, changed) VALUES
        ('c', 1, 'e/1', 'end', '{"outcome":"failed","message":"Please run /login","reason":"signed_out","at":1}', 1),
        ('c', 2, 'e/2', 'end', '{"outcome":"failed","message":"You hit your limit","reason":"rate_limited","rate_limit":{"name":"5-hour limit","resets_at":1784600000},"at":2}', 2),
        ('c', 3, 'e/3', 'end', '{"outcome":"failed","message":"no such model","reason":"not_offered","at":3}', 3),
        ('c', 4, 'e/4', 'end', '{"outcome":"failed","message":"no key","reason":"key_refused","at":4}', 4),
        ('c', 5, 'e/5', 'end', CAST('{"outcome":"failed","message":"exited with code 1","not_started":true,"stop_reason":"unsent","at":5}' AS BLOB), 5),
        ('c', 6, 'e/6', 'end', '{"outcome":"cut_short","calls":["t/1"],"at":6}', 6),
        ('c', 7, 'e/7', 'end', '{"outcome":"failed","message":"something broke","at":7}', 7),
        ('c', 8, 'e/8', 'end', '{"outcome":"interrupted","at":8}', 8),
        ('c', 9, 'e/9', 'end', '{"outcome":"answered","at":9}', 9);"#,
    );
    let limited = Failure {
        limit: "5-hour limit".into(),
        resets_at: 1784600000,
        ..Failure::new(FailureKind::RateLimited, "You hit your limit")
    };
    let read = log.chat("c").page(0, 20).await.unwrap().entries;
    let ends = read.iter().map(|entry| match &*entry.data {
        Data::End(end) => end,
        other => panic!("the log holds {other:?}"),
    });
    let failures: Vec<_> = ends.clone().map(|end| end.failure.clone()).collect();
    let of = |kind, details: &str| Some(Failure::new(kind, details));
    assert_eq!(
        failures,
        [
            of(FailureKind::SignedOut, "Please run /login"),
            Some(limited),
            of(FailureKind::ModelNotOffered, "no such model"),
            of(FailureKind::KeyRefused, "no key"),
            of(FailureKind::NotStarted, "exited with code 1"),
            of(FailureKind::AgentExited, ""),
            of(FailureKind::Unknown, "something broke"),
            None,
            None,
        ]
    );
    let kept: Vec<_> = ends.map(|end| (end.at, end.calls.len())).collect();
    assert_eq!(kept[4..6], [(5, 0), (6, 1)]);
}

fn session(id: &str) -> Batch {
    Batch {
        agent_session: id.into(),
        ..Batch::default()
    }
}

#[tokio::test]
async fn a_reader_waits_until_the_chat_moves_or_is_removed_or_the_reader_leaves() {
    let (_folder, log) = new_log();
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
    let (folder, log) = new_log();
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
        input: CallInput::new(input),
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

fn text(text: &str, sent: bool) -> Data {
    let text = text.into();
    Data::Assistant(Assistant { text, sent, at: 1 })
}

/// A chat, a bot's own or not, whose agent did these things in answer to a message.
async fn run_of(log: &Log, id: &str, bot: bool, did: Vec<Data>, ended: Option<Outcome>) -> Chat {
    let chat = log.chat(id);
    let asked = Data::User(User {
        text: "hi".into(),
        at: 1,
        ..User::default()
    });
    let end = ended.map(|outcome| {
        Data::End(End {
            outcome,
            at: 2,
            ..End::default()
        })
    });
    let run = std::iter::once(asked).chain(did).chain(end);
    let entries = run.enumerate().map(|(i, data)| {
        let id = format!("e/{i}");
        Change::Add(Add { id, data })
    });
    let batch = Batch {
        entries: entries.collect(),
        desired: Some(Desired {
            bot,
            ..Desired::default()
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
async fn a_bots_own_chat_shows_what_was_said_and_none_of_the_work() {
    let (_folder, log) = new_log();
    let of = |call: Call| Data::Call(Box::new(call));
    let run = |status: &str| call("Bash", "", "", status, "{}");
    let waits = || Call {
        approval: Some(Approval {
            state: ApprovalState::WAITING,
            ..Approval::default()
        }),
        ..run("running")
    };
    let under = |parent: &str, call: Call| {
        let parent = parent.into();
        of(Call { parent, ..call })
    };
    let notice = |event: NoticeEvent, by: Option<&str>| {
        let author = by.map(|name| Author {
            name: name.into(),
            ..Author::default()
        });
        Data::Notice(Notice {
            event,
            author,
            text: "words".into(),
            at: 1,
            ..Notice::default()
        })
    };
    let own_work = || {
        Data::Notice(Notice {
            event: NoticeEvent::INFO,
            text: "Asking the model again".into(),
            own_work: true,
            at: 1,
            ..Notice::default()
        })
    };
    let switched = || {
        Data::Notice(Notice {
            event: NoticeEvent::INFO,
            text: "Switched to Opus 5.".into(),
            model: Some(chatlog::Model::default()),
            at: 1,
            ..Notice::default()
        })
    };
    let thought = || {
        let text = "Let me look".into();
        Data::Reasoning(Reasoning { text, at: 1 })
    };
    let handed = || {
        Data::Attn(Attn {
            text: "You have mail.".into(),
            at: 1,
            ..Attn::default()
        })
    };
    let answered = || Some(Outcome::ANSWERED);
    let say = || call("mcp__attn__say", "attn", "say", "done", "{}");
    let runs = [
        (
            "calls, a thought and a text it did not send",
            vec![
                thought(),
                read_file(),
                text("aside", false),
                of(say()),
                text("sent", true),
                of(run("done")),
            ],
            answered(),
            "user, sent, turn",
        ),
        (
            "a script around the call that sent",
            vec![of(run("done")), under("e/1", say()), text("sent", true)],
            answered(),
            "user, sent, turn",
        ),
        (
            "nothing sent",
            vec![text("aside", false), read_file(), text("done", false)],
            answered(),
            "user, done, turn",
        ),
        (
            "still at work",
            vec![thought(), of(run("running")), text("aside", false)],
            None,
            "user",
        ),
        (
            "a call that waits for the person",
            vec![read_file(), of(waits())],
            None,
            "user, Bash running null",
        ),
        (
            "a subagent's call that waits for the person",
            vec![of(run("running")), under("e/1", waits())],
            None,
            "user, Bash running {other:1}",
        ),
        (
            "a run that failed",
            vec![read_file()],
            Some(Outcome::FAILED),
            "user, end",
        ),
        (
            "what attn handed it, and lines about its own work",
            vec![
                handed(),
                own_work(),
                notice(NoticeEvent::BACKGROUND, None),
                notice(NoticeEvent::COMPACTED, None),
                text("sent", true),
            ],
            answered(),
            "user, sent, turn",
        ),
        (
            "a refusal or a failure that attn tells of",
            vec![notice(NoticeEvent::INFO, None), text("sent", true)],
            answered(),
            "user, notice, sent, turn",
        ),
        (
            "a model that the harness changed by itself",
            vec![
                switched(),
                notice(NoticeEvent::MODEL, None),
                text("sent", true),
            ],
            answered(),
            "user, sent, turn",
        ),
        (
            "what a person changed beside the model, and a start without its history",
            vec![
                notice(NoticeEvent::INFO, Some("Ana")),
                notice(NoticeEvent::MODEL, Some("Ana")),
                notice(NoticeEvent::RESET, None),
                text("sent", true),
            ],
            answered(),
            "user, notice, notice, sent, turn",
        ),
    ];
    for (name, did, ended, want) in runs {
        let chat = run_of(&log, name, true, did, ended).await;
        assert_eq!(seen(&chat).await, want, "{name}");
    }

    for (name, bot, by, want) in [
        ("a person's switch", true, Some("Ana"), "user, turn"),
        ("the agent's refusal", true, None, "user, turn, notice"),
        ("no bot's", false, Some("Ana"), "user, turn, notice"),
    ] {
        let chat = run_of(&log, &format!("mode, {name}"), bot, vec![], answered()).await;
        let data = notice(NoticeEvent::INFO, by);
        let id = "mode/1".into();
        let batch = Batch {
            entries: vec![Change::Add(Add { id, data })],
            ..Batch::default()
        };
        chat.commit(batch).await.unwrap();
        assert_eq!(seen(&chat).await, want, "the permission mode: {name}");
        let failed =
            (rows_of(&chat, Query::default()).await.iter()).any(|row| row["failed"] == true);
        assert_eq!(failed, by.is_none(), "the permission mode: {name}");
    }

    let did = vec![read_file(), of(run("done")), text("done", false)];
    let chat = run_of(&log, "no bot's", false, did, answered()).await;
    assert_eq!(
        seen(&chat).await,
        "user, work {other:1,read:1}, done, turn | Read done null, Bash done null",
        "a chat that is no bot's own"
    );
}

#[tokio::test]
async fn a_page_of_a_bots_own_chat_reads_on_past_work_to_what_was_said() {
    let (_folder, log) = new_log();
    let mut did = vec![text("first", true)];
    did.extend((0..600).map(|_| read_file()));
    did.push(text("last", true));
    let chat = run_of(&log, "long", true, did, Some(Outcome::ANSWERED)).await;
    let query = Query {
        limit: 2,
        ..Query::default()
    };
    assert_eq!(
        drawn(rows_of(&chat, query).await),
        "user, first, last, turn"
    );
    let mut watching = source(chat, "c", Harnesses::default());
    let load = watching(CancelCtx::background()).await.unwrap();
    let load: Value = serde_json::from_slice(&load.bytes).unwrap();
    let timeline = &load[0]["timeline"];
    let rows = timeline["rows"].as_array().unwrap().clone();
    assert_eq!(drawn(rows), "last, turn", "the window of a long run");
    assert_eq!(timeline["state"]["bot"], true);
}

#[tokio::test]
async fn a_bots_own_chat_offers_no_command_that_changes_its_model() {
    let (_folder, log) = new_log();
    let chat = run_of(&log, "commands", true, vec![], Some(Outcome::ANSWERED)).await;
    let harnesses = Harnesses {
        builtin_commands: Some(Arc::new(|_, _| {
            builtin_chat_commands(true, EffortAvailability::Unknown)
        })),
        ..Harnesses::default()
    };
    let mut watching = source(chat, "c", harnesses);
    let load = watching(CancelCtx::background()).await.unwrap();
    let load: Value = serde_json::from_slice(&load.bytes).unwrap();
    let commands = load[0]["timeline"]["state"]["commands"].as_array().unwrap();
    let names: Vec<_> = commands.iter().map(|command| &command["name"]).collect();
    assert_eq!(names, ["compact"]);
}

#[tokio::test]
async fn timeline_projects_builtin_commands_deduplicates_and_stays_quiet_while_idle() {
    let (_folder, log) = new_log();
    let chat = log.chat("cmds");
    chat.commit(Batch {
        desired: Some(Desired {
            harness: "alpha".into(),
            model: LaunchModel::recorded("alpha-pro"),
            ..Desired::default()
        }),
        ..Batch::default()
    })
    .await
    .unwrap();

    let pro_levels = vec!["low".to_string(), "high".to_string()];
    let harnesses = Harnesses {
        builtin_commands: Some(Arc::new(move |harness, model| match (harness, model) {
            ("alpha", "alpha-pro") => {
                builtin_chat_commands(true, EffortAvailability::Levels(&pro_levels))
            }
            ("alpha", "alpha-lite") => builtin_chat_commands(true, EffortAvailability::Unavailable),
            ("beta", _) => builtin_chat_commands(true, EffortAvailability::Unknown),
            _ => builtin_chat_commands(false, EffortAvailability::Unavailable),
        })),
        ..Harnesses::default()
    };

    let mut watching = source(chat.clone(), "cmds", harnesses);
    let initial = watching(CancelCtx::background()).await.unwrap();
    let initial: Value = serde_json::from_slice(&initial.bytes).unwrap();
    let names_and_hints = |commands: &Value| -> Vec<(String, String)> {
        commands
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["name"].as_str().unwrap().to_string(),
                    c["hint"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    };
    assert_eq!(
        names_and_hints(&initial[0]["timeline"]["state"]["commands"]),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[low|high]".into()),
            ("model".into(), "[id]".into()),
        ]
    );

    let harness_cmd = |name: &str, hint: &str| SlashCommand {
        name: name.into(),
        kind: attn_protocol::ChatSlashCommandKind::Command,
        description: format!("{name} from harness"),
        hint: hint.into(),
    };
    chat.commit(Batch {
        entries: vec![Change::Add(Add {
            id: "cmds/1".into(),
            data: Data::Notice(Notice {
                event: NoticeEvent::COMMANDS,
                commands: Some(SlashCommands {
                    harness: "alpha".into(),
                    items: vec![
                        harness_cmd("compact", "<instructions>"),
                        harness_cmd("clear", "[name]"),
                        harness_cmd("effort", "<harness-levels>"),
                        harness_cmd("model", "<harness-model>"),
                    ],
                }),
                at: 2,
                ..Notice::default()
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();

    let find_commands_op = |frame: &Value| -> Option<Value> {
        frame[0]["ops"].as_array().unwrap().iter().find_map(|op| {
            let arr = op.as_array()?;
            let path = arr.get(1)?.as_array()?;
            if path.len() == 2 && path[0] == "state" && path[1] == "commands" {
                arr.get(2).cloned()
            } else {
                None
            }
        })
    };

    let after_harness = watching(CancelCtx::background()).await.unwrap();
    assert!(!after_harness.fresh);
    let ops: Value = serde_json::from_slice(&after_harness.bytes).unwrap();
    let cmds = find_commands_op(&ops)
        .unwrap_or_else(|| panic!("expected state.commands diff when harness adds /clear: {ops}"));
    assert_eq!(
        names_and_hints(&cmds),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[low|high]".into()),
            ("model".into(), "[id]".into()),
            ("clear".into(), "[name]".into()),
        ]
    );

    chat.commit(Batch {
        entries: vec![Change::Add(Add {
            id: "u/1".into(),
            data: Data::User(User {
                text: "hello".into(),
                at: 3,
                ..User::default()
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();
    let unrelated = watching(CancelCtx::background()).await.unwrap();
    let unrelated_ops: Value = serde_json::from_slice(&unrelated.bytes).unwrap();
    assert!(
        find_commands_op(&unrelated_ops).is_none(),
        "idle/unrelated update emitted unexpected commands diff: {unrelated_ops}"
    );

    chat.commit(Batch {
        desired: Some(Desired {
            harness: "alpha".into(),
            model: LaunchModel::recorded("alpha-lite"),
            ..Desired::default()
        }),
        ..Batch::default()
    })
    .await
    .unwrap();
    let lite = watching(CancelCtx::background()).await.unwrap();
    let lite_ops: Value = serde_json::from_slice(&lite.bytes).unwrap();
    let lite_cmds = find_commands_op(&lite_ops).unwrap_or_else(|| {
        panic!("expected state.commands diff when effort becomes unavailable: {lite_ops}")
    });
    assert_eq!(
        names_and_hints(&lite_cmds),
        vec![
            ("compact".into(), "".into()),
            ("model".into(), "[id]".into()),
            ("clear".into(), "[name]".into()),
        ]
    );

    chat.commit(Batch {
        desired: Some(Desired {
            harness: "beta".into(),
            model: LaunchModel::recorded("beta-1"),
            ..Desired::default()
        }),
        ..Batch::default()
    })
    .await
    .unwrap();
    let switched = watching(CancelCtx::background()).await.unwrap();
    let switched_ops: Value = serde_json::from_slice(&switched.bytes).unwrap();
    let switched_cmds = find_commands_op(&switched_ops).unwrap_or_else(|| {
        panic!("expected state.commands diff on harness switch: {switched_ops}")
    });
    assert_eq!(
        names_and_hints(&switched_cmds),
        vec![
            ("compact".into(), "".into()),
            ("effort".into(), "[level]".into()),
            ("model".into(), "[id]".into()),
        ]
    );

    chat.commit(Batch {
        desired: Some(Desired {
            harness: "alpha".into(),
            model: LaunchModel::recorded("alpha-lite"),
            effort: String::new(),
            ..Desired::default()
        }),
        applied: Some(Applied {
            harness: "alpha".into(),
            model: "alpha-pro".into(),
            effort: "high".into(),
            ..Applied::default()
        }),
        ..Batch::default()
    })
    .await
    .unwrap();
    let cleared = watching(CancelCtx::background()).await.unwrap();
    let cleared_ops: Value = serde_json::from_slice(&cleared.bytes).unwrap();
    let ops = cleared_ops[0]["ops"].as_array().unwrap();
    let has_model_alpha_lite = ops.iter().any(|op| {
        op.as_array().is_some_and(|arr| {
            arr.get(1) == Some(&serde_json::json!(["state", "model", "model"]))
                && arr.get(2) == Some(&serde_json::json!("alpha-lite"))
        })
    });
    assert!(
        has_model_alpha_lite,
        "expected state.model.model=alpha-lite: {cleared_ops}"
    );
    let sets_effort = ops.iter().any(|op| {
        op.as_array()
            .and_then(|arr| arr.get(1))
            .is_some_and(|path| path == &serde_json::json!(["state", "model", "effort"]))
    });
    assert!(
        !sets_effort,
        "cleared effort must not fall back to stale applied.effort: {cleared_ops}"
    );
}

#[tokio::test]
async fn idle_compaction_commits_only_when_idle_and_typed_compact_replaces_it() {
    let (_folder, log) = new_log();
    let chat = log.chat("c");

    let idle_input = |id: &str| Input {
        id: id.into(),
        compact: CompactTrigger::IDLE,
        ..Input::default()
    };

    chat.commit(Batch {
        entries: vec![Change::Add(Add {
            id: "u1".into(),
            data: Data::User(User {
                text: "hi".into(),
                at: 1,
                ..User::default()
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert!(!chat.is_at_rest().await.unwrap());
    let err = chat
        .commit(Batch {
            inputs: vec![InputChange::Take(Box::new(idle_input("idle/open")))],
            only_when_idle_at: Some(0),
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(cause::<Conflict>(&*err).is_some(), "{err}");
    assert!(chat.stored().await.unwrap().is_empty());

    chat.commit(Batch {
        entries: vec![
            Change::Add(Add {
                id: "e1".into(),
                data: Data::End(End {
                    outcome: Outcome::ANSWERED,
                    at: 2,
                    ..End::default()
                }),
            }),
            Change::Add(Add {
                id: "n/c1".into(),
                data: Data::Notice(Notice {
                    event: NoticeEvent::COMPACTING,
                    compaction: Some(Compaction {
                        trigger: CompactTrigger::REQUEST,
                        ..Compaction::default()
                    }),
                    at: 3,
                    ..Notice::default()
                }),
            }),
        ],
        ..Batch::default()
    })
    .await
    .unwrap();
    let end1 = chat.last_end().await.unwrap();
    assert!(!chat.is_at_rest().await.unwrap());
    let err = chat
        .commit(Batch {
            inputs: vec![InputChange::Take(Box::new(idle_input("idle/compacting")))],
            only_when_idle_at: Some(end1),
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(cause::<Conflict>(&*err).is_some(), "{err}");

    chat.commit(Batch {
        entries: vec![Change::Set {
            id: "n/c1".into(),
            data: Data::Notice(Notice {
                event: NoticeEvent::COMPACTED,
                compaction: Some(Compaction {
                    trigger: CompactTrigger::REQUEST,
                    ..Compaction::default()
                }),
                at: 4,
                ..Notice::default()
            }),
        }],
        hold: vec![Hold {
            call: "call-1".into(),
            ..Hold::default()
        }],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert!(!chat.is_at_rest().await.unwrap());
    let err = chat
        .commit(Batch {
            inputs: vec![InputChange::Take(Box::new(idle_input("idle/held")))],
            only_when_idle_at: Some(end1),
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(cause::<Conflict>(&*err).is_some(), "{err}");

    chat.commit(Batch {
        released: vec!["call-1".into()],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert!(chat.is_at_rest().await.unwrap());
    let err = chat
        .commit(Batch {
            inputs: vec![InputChange::Take(Box::new(idle_input("idle/stale")))],
            only_when_idle_at: Some(end1 - 1),
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(cause::<Conflict>(&*err).is_some(), "{err}");

    chat.commit(Batch {
        inputs: vec![InputChange::Take(Box::new(Input {
            id: "req-compact-sent".into(),
            compact: CompactTrigger::REQUEST,
            ..Input::default()
        }))],
        ..Batch::default()
    })
    .await
    .unwrap();
    chat.commit(Batch {
        journal: Some(Mark {
            host: "h/c1".into(),
            offset: 0,
        }),
        inputs: vec![InputChange::Move(Move {
            id: "req-compact-sent".into(),
            to: InputState::SENT,
            ..Move::default()
        })],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert!(!chat.is_at_rest().await.unwrap());
    let err = chat
        .commit(Batch {
            inputs: vec![InputChange::Take(Box::new(idle_input("idle/during-sent")))],
            only_when_idle_at: Some(end1),
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(cause::<Conflict>(&*err).is_some(), "{err}");

    let (_, stop_sent) = chat
        .commit_request(Batch {
            request: Some(AdmitRequest::pending("stop-sent", RequestCommand::Stop)),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(stop_sent.request().status, RequestStatus::Pending);

    chat.commit(Batch {
        entries: vec![Change::Add(Add {
            id: "e2".into(),
            data: Data::End(End {
                outcome: Outcome::ANSWERED,
                at: 5,
                ..End::default()
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert!(chat.is_at_rest().await.unwrap());
    assert_eq!(
        chat.request("stop-sent").await.unwrap().unwrap().status,
        RequestStatus::Done
    );
    let end2 = chat.last_end().await.unwrap();
    assert!(chat.is_at_rest().await.unwrap());

    chat.commit(Batch {
        inputs: vec![InputChange::Take(Box::new(idle_input("idle/1")))],
        only_when_idle_at: Some(end2),
        ..Batch::default()
    })
    .await
    .unwrap();

    let err = chat
        .commit(Batch {
            inputs: vec![InputChange::Take(Box::new(idle_input("idle/2")))],
            only_when_idle_at: Some(end2),
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(cause::<Conflict>(&*err).is_some(), "{err}");

    chat.commit(Batch {
        inputs: vec![InputChange::Take(Box::new(Input {
            id: "msg-1".into(),
            text: "hello".into(),
            ..Input::default()
        }))],
        ..Batch::default()
    })
    .await
    .unwrap();
    let ids: Vec<_> = chat
        .stored()
        .await
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(ids, vec!["idle/1", "msg-1"]);

    chat.commit(Batch {
        inputs: vec![InputChange::TakeFirst(vec![Input {
            id: "req-compact".into(),
            compact: CompactTrigger::REQUEST,
            ..Input::default()
        }])],
        drop_idle_compact: true,
        ..Batch::default()
    })
    .await
    .unwrap();
    let ids: Vec<_> = chat
        .stored()
        .await
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(ids, vec!["msg-1", "req-compact"]);

    chat.commit(Batch {
        inputs: vec![
            InputChange::Move(Move {
                id: "msg-1".into(),
                to: InputState::WITHDRAWN,
                ..Move::default()
            }),
            InputChange::Move(Move {
                id: "req-compact".into(),
                to: InputState::WITHDRAWN,
                ..Move::default()
            }),
        ],
        entries: vec![Change::Add(Add {
            id: "e3".into(),
            data: Data::End(End {
                at: 6,
                ..End::failed(Failure::new(FailureKind::Unknown, "boom"))
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();
    let end3 = chat.last_end().await.unwrap();
    assert!(!chat.is_at_rest().await.unwrap());
    let err = chat
        .commit(Batch {
            inputs: vec![InputChange::Take(Box::new(idle_input("idle/after-fail")))],
            only_when_idle_at: Some(end3),
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(cause::<Conflict>(&*err).is_some(), "{err}");

    chat.commit(Batch {
        inputs: vec![
            InputChange::Take(Box::new(idle_input("idle/queued-after-fail"))),
            InputChange::Take(Box::new(Input {
                id: "req-after-fail".into(),
                compact: CompactTrigger::REQUEST,
                ..Input::default()
            })),
        ],
        ..Batch::default()
    })
    .await
    .unwrap();
    let due_ids: Vec<_> = chat
        .due()
        .await
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    assert_eq!(due_ids, vec!["req-after-fail"]);
}

#[tokio::test]
async fn stored_requests_dedupe_settle_stops_and_outlive_the_settled_window() {
    let (folder, log) = new_log();
    let chat = log.chat("c");

    let (_, first) = chat
        .commit_request(Batch {
            inputs: vec![InputChange::Take(Box::new(Input {
                id: "req-send".into(),
                text: "hello".into(),
                ..Input::default()
            }))],
            request: Some(AdmitRequest::done("req-send", RequestCommand::Send)),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(!first.is_existing());
    assert_eq!(first.request().status, RequestStatus::Done);
    let pos_after_first = chat.head().await.unwrap().position;

    let (_, dup) = chat
        .commit_request(Batch {
            inputs: vec![InputChange::Take(Box::new(Input {
                id: "req-send-dup-side-effect".into(),
                text: "should not be added".into(),
                ..Input::default()
            }))],
            request: Some(AdmitRequest::done("req-send", RequestCommand::Send)),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(dup.is_existing());
    assert_eq!(dup.request().status, RequestStatus::Done);
    assert_eq!(chat.head().await.unwrap().position, pos_after_first);
    assert_eq!(chat.stored().await.unwrap().len(), 1);

    let refused = chat
        .record_request(AdmitRequest::refused(
            "req-refused",
            RequestCommand::Model,
            Failure::new(FailureKind::ModelNotOffered, "no such model"),
        ))
        .await
        .unwrap();
    assert_eq!(refused.status, RequestStatus::Refused);
    assert_eq!(
        refused.failure.as_ref().unwrap().kind,
        FailureKind::ModelNotOffered
    );

    let mut watching = source(chat.clone(), "c", Harnesses::default());
    let initial = watching(CancelCtx::background()).await.unwrap();
    let initial_json: Value = serde_json::from_slice(&initial.bytes).unwrap();
    assert!(
        initial_json[0]["timeline"]["state"]
            .get("requests")
            .is_none(),
        "requests must stay off the wire: {initial_json}"
    );

    chat.commit_request(Batch {
        journal: Some(Mark {
            host: "h/a0".into(),
            offset: 0,
        }),
        entries: vec![
            Change::Add(Add {
                id: "u1".into(),
                data: Data::User(User {
                    text: "work".into(),
                    at: 1,
                    ..User::default()
                }),
            }),
            Change::Add(Add {
                id: "a1".into(),
                data: Data::Assistant(Assistant {
                    text: "hel".into(),
                    at: 1,
                    ..Assistant::default()
                }),
            }),
        ],
        request: Some(AdmitRequest::pending("req-stop-ok", RequestCommand::Stop)),
        ..Batch::default()
    })
    .await
    .unwrap();
    assert_eq!(
        chat.request("req-stop-ok").await.unwrap().unwrap().status,
        RequestStatus::Pending
    );
    let _ = watching(CancelCtx::background()).await.unwrap();

    chat.commit(Batch {
        entries: vec![Change::Append {
            id: "a1".into(),
            text: "lo".into(),
        }],
        ..Batch::default()
    })
    .await
    .unwrap();
    let _ = watching(CancelCtx::background()).await.unwrap();

    for i in 0..=34 {
        chat.record_request(AdmitRequest::done(
            format!("req-while-stop-{i}"),
            RequestCommand::DismissFailure,
        ))
        .await
        .unwrap();
    }
    assert_eq!(
        chat.request("req-stop-ok").await.unwrap().unwrap().status,
        RequestStatus::Pending
    );

    chat.commit(Batch {
        entries: vec![Change::Add(Add {
            id: "e1".into(),
            data: Data::End(End {
                outcome: Outcome::INTERRUPTED,
                at: 2,
                ..End::default()
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert_eq!(
        chat.request("req-stop-ok").await.unwrap().unwrap().status,
        RequestStatus::Done
    );

    chat.commit_request(Batch {
        journal: Some(Mark {
            host: "h/a1".into(),
            offset: 0,
        }),
        entries: vec![Change::Add(Add {
            id: "u2".into(),
            data: Data::User(User {
                text: "restart-then-fail".into(),
                at: 3,
                ..User::default()
            }),
        })],
        request: Some(AdmitRequest::pending(
            "req-stop-restart",
            RequestCommand::Stop,
        )),
        ..Batch::default()
    })
    .await
    .unwrap();
    chat.commit(Batch {
        journal_ended: "h/a1".into(),
        ending: Some(Ending { again: true, at: 0 }),
        ..Batch::default()
    })
    .await
    .unwrap();
    assert_eq!(
        chat.request("req-stop-restart")
            .await
            .unwrap()
            .unwrap()
            .status,
        RequestStatus::Pending,
        "journal_ended with ending.again must not prematurely settle pending stop"
    );
    let (_, stop_while_restarting) = chat
        .commit_request(Batch {
            request: Some(AdmitRequest::pending(
                "req-stop-while-restarting",
                RequestCommand::Stop,
            )),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        stop_while_restarting.request().status,
        RequestStatus::Pending
    );
    chat.commit(Batch {
        entries: vec![Change::Add(Add {
            id: "e2".into(),
            data: Data::End(End {
                outcome: Outcome::CUT_SHORT,
                not_started: true,
                failure: Some(Failure::new(FailureKind::NotStarted, "replacement failed")),
                at: 4,
                ..End::default()
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();
    assert_eq!(
        chat.request("req-stop-restart")
            .await
            .unwrap()
            .unwrap()
            .status,
        RequestStatus::Failed
    );
    assert_eq!(
        chat.request("req-stop-while-restarting")
            .await
            .unwrap()
            .unwrap()
            .status,
        RequestStatus::Failed
    );

    chat.commit_request(Batch {
        journal: Some(Mark {
            host: "h/a2".into(),
            offset: 0,
        }),
        entries: vec![Change::Add(Add {
            id: "u3".into(),
            data: Data::User(User {
                text: "lost-journal".into(),
                at: 5,
                ..User::default()
            }),
        })],
        request: Some(AdmitRequest::pending("req-stop-lost", RequestCommand::Stop)),
        ..Batch::default()
    })
    .await
    .unwrap();
    chat.commit(Batch {
        journal_ended: "h/a2".into(),
        ..Batch::default()
    })
    .await
    .unwrap();
    let lost_stop = chat.request("req-stop-lost").await.unwrap().unwrap();
    assert_eq!(lost_stop.status, RequestStatus::Failed);
    assert_eq!(
        lost_stop.failure.as_ref().unwrap().kind,
        FailureKind::AgentExited
    );
    let (_, stop_no_agent) = chat
        .commit_request(Batch {
            request: Some(AdmitRequest::pending(
                "req-stop-no-agent",
                RequestCommand::Stop,
            )),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        stop_no_agent.request().status,
        RequestStatus::Done,
        "stop on open run with no open journal and no ending.again settles Done at once"
    );

    chat.commit(Batch {
        entries: vec![Change::Add(Add {
            id: "e3".into(),
            data: Data::End(End {
                at: 6,
                ..End::failed(Failure::new(FailureKind::AgentSilent, "stopped responding"))
            }),
        })],
        ..Batch::default()
    })
    .await
    .unwrap();

    for i in 0..=37 {
        chat.record_request(AdmitRequest::done(
            format!("req-fill-{i}"),
            RequestCommand::DismissFailure,
        ))
        .await
        .unwrap();
    }
    let legacy: attn_harness::chatlog::StoredRequest = serde_json::from_str(
        r#"{"id":"req-v20","command":"model","status":"failed","seq":7,"submission_id":9}"#,
    )
    .unwrap();
    assert_eq!(legacy.id, "req-v20");
    assert_eq!(legacy.status, RequestStatus::Failed);

    drop(watching);
    drop(chat);
    drop(log);
    let reopened = open(folder.path()).unwrap();
    let chat = reopened.chat("c");
    let old_send = chat.request("req-send").await.unwrap().unwrap();
    assert_eq!(old_send.status, RequestStatus::Done);
    let old_refused = chat.request("req-refused").await.unwrap().unwrap();
    assert_eq!(old_refused.status, RequestStatus::Refused);
    assert_eq!(
        old_refused.failure.as_ref().unwrap().kind,
        FailureKind::ModelNotOffered
    );
    let (_, retry_past_window) = chat
        .commit_request(Batch {
            inputs: vec![InputChange::Take(Box::new(Input {
                id: "should-not-run".into(),
                text: "nope".into(),
                ..Input::default()
            }))],
            request: Some(AdmitRequest::done("req-refused", RequestCommand::Model)),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(retry_past_window.is_existing());
    assert_eq!(retry_past_window.request().status, RequestStatus::Refused);
    assert_eq!(
        retry_past_window.request().failure.as_ref().unwrap().kind,
        FailureKind::ModelNotOffered
    );
    assert_eq!(chat.stored().await.unwrap().len(), 1);
}

#[tokio::test]
async fn stored_requests_settle_cross_harness_switch_and_go_back() {
    use attn_harness::chatlog::{GoBack, stays, unswitched};
    use attn_harness::harness::Choice;

    let folder = tempfile::tempdir().unwrap();
    let log = open(folder.path()).unwrap();
    let chat = log.chat("s");

    let (_, sw_admit) = chat
        .commit_request(Batch {
            leaving: Some(Choice {
                harness: "opencode".into(),
                model: "m1".into(),
                effort: String::new(),
            }),
            request: Some(AdmitRequest::done("req-sw-1", RequestCommand::Model)),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(sw_admit.request().status, RequestStatus::Done);
    assert_eq!(
        chat.request("req-sw-1").await.unwrap().unwrap().status,
        RequestStatus::Done
    );

    assert!(chat.hold("opencode").await.unwrap().is_some());

    chat.commit_request(Batch {
        leaving: Some(Choice {
            harness: "codex".into(),
            model: String::new(),
            effort: String::new(),
        }),
        request: Some(AdmitRequest::done("req-sw-fail", RequestCommand::Model)),
        ..Batch::default()
    })
    .await
    .unwrap();
    let head = chat.head().await.unwrap();
    chat.commit(unswitched(&head, "opencode", "switch timed out".into(), 10))
        .await
        .unwrap();
    let failed_sw = chat.request("req-sw-fail").await.unwrap().unwrap();
    assert_eq!(failed_sw.status, RequestStatus::Done);
    assert!(failed_sw.failure.is_none());
    assert_eq!(
        chat.head()
            .await
            .unwrap()
            .pick_failure
            .as_ref()
            .map(|f| f.kind),
        Some(FailureKind::SwitchFailed)
    );

    let (_, no_go_back) = chat
        .commit_request(Batch {
            request: Some(AdmitRequest::pending("req-gb-none", RequestCommand::Send)),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(no_go_back.request().status, RequestStatus::Done);

    chat.commit(Batch {
        agent_session: "sess-1".into(),
        entries: vec![
            Change::Add(Add {
                id: "u1".into(),
                data: Data::User(User {
                    text: "first".into(),
                    at: 11,
                    ..User::default()
                }),
            }),
            Change::Add(Add {
                id: "e1".into(),
                data: Data::End(End {
                    outcome: Outcome::ANSWERED,
                    at: 12,
                    ..End::default()
                }),
            }),
        ],
        places: vec![attn_harness::chatlog::Place {
            entry: "e1".into(),
            at: "mark-1".into(),
            before_instructions: false,
        }],
        ..Batch::default()
    })
    .await
    .unwrap();
    chat.commit(Batch {
        entries: vec![
            Change::Add(Add {
                id: "u2".into(),
                data: Data::User(User {
                    text: "second".into(),
                    at: 13,
                    ..User::default()
                }),
            }),
            Change::Add(Add {
                id: "e2".into(),
                data: Data::End(End {
                    outcome: Outcome::ANSWERED,
                    at: 14,
                    ..End::default()
                }),
            }),
        ],
        ..Batch::default()
    })
    .await
    .unwrap();
    let first_place = chat.tree().await.unwrap()[0].entry;
    let gb_input = Input {
        id: "user-conversation:req-gb-fail".into(),
        text: "branch".into(),
        go_back: Some(GoBack {
            to: first_place,
            request_id: "req-gb-fail".into(),
            ..GoBack::default()
        }),
        ..Input::default()
    };
    chat.commit_request(Batch {
        inputs: vec![InputChange::Take(Box::new(gb_input.clone()))],
        request: Some(AdmitRequest::pending("req-gb-fail", RequestCommand::Send)),
        ..Batch::default()
    })
    .await
    .unwrap();
    assert_eq!(
        chat.request("req-gb-fail").await.unwrap().unwrap().status,
        RequestStatus::Pending
    );
    chat.commit(stays(&gb_input, "could not restore files", 15))
        .await
        .unwrap();
    let failed_gb = chat.request("req-gb-fail").await.unwrap().unwrap();
    assert_eq!(failed_gb.status, RequestStatus::Failed);
    assert_eq!(
        failed_gb.failure.as_ref().unwrap().kind,
        FailureKind::AttnFailed
    );
    assert!(
        failed_gb
            .failure
            .as_ref()
            .unwrap()
            .details
            .contains("could not restore files"),
        "{failed_gb:?}"
    );

    let settled_again = Input {
        id: "user-conversation:req-gb-settled-again".into(),
        text: "branch again".into(),
        go_back: Some(GoBack {
            to: first_place,
            request_id: "req-gb-fail".into(),
            ..GoBack::default()
        }),
        ..Input::default()
    };
    chat.commit(Batch {
        inputs: vec![InputChange::Take(Box::new(settled_again.clone()))],
        ..Batch::default()
    })
    .await
    .unwrap();
    chat.commit(stays(&settled_again, "a later reason", 16))
        .await
        .unwrap();
    let unchanged_gb = chat.request("req-gb-fail").await.unwrap().unwrap();
    assert_eq!(unchanged_gb.status, RequestStatus::Failed);
    assert!(
        unchanged_gb
            .failure
            .as_ref()
            .unwrap()
            .details
            .contains("could not restore files"),
        "{unchanged_gb:?}"
    );
}

#[tokio::test]
async fn pick_guards_reject_stale_refusals_and_close_on_convergence_or_hold() {
    use attn_harness::chatlog::{PickChange, SettleModel};
    use attn_harness::harness::Choice;
    use attn_protocol::ChatPermissionMode;
    let (_folder, log) = new_log();
    let chat = log.chat("c");
    chat.hold("claude").await.unwrap();

    let head = chat
        .commit(Batch {
            desired: Some(Desired {
                harness: "claude".into(),
                model: LaunchModel::recorded("m2"),
                effort: "high".into(),
                permission_mode: ChatPermissionMode::AcceptEdits,
                ..Desired::default()
            }),
            applied: Some(Applied {
                harness: "claude".into(),
                model: "m1".into(),
                effort: "low".into(),
                mode_tried_gen: Some(0),
                ..Applied::default()
            }),
            picks: vec![PickChange::OpenModel(Some("model/1".into()))],
            ..Batch::default()
        })
        .await
        .unwrap();
    let gen1 = head.model_pick.generation;
    assert!(head.model_pick.open);

    let head = chat
        .commit(Batch {
            picks: vec![PickChange::OpenModel(Some("model/2".into()))],
            ..Batch::default()
        })
        .await
        .unwrap();
    let head = chat
        .commit(Batch {
            settle_model: Some(SettleModel {
                expected_gen: head.desired_gen,
                harness: "claude".into(),
                model: LaunchModel::recorded("m1"),
                effort: "low".into(),
                notice: None,
                failed: Some((gen1, "stale model err".into())),
            }),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        head.pick_failure.is_none() && head.model_pick.open,
        "stale settle_model gen must be ignored: {head:?}"
    );

    let head = chat
        .commit(Batch {
            applied: Some(Applied {
                harness: "claude".into(),
                model: "m2".into(),
                effort: "high".into(),
                mode_tried_gen: Some(0),
                ..Applied::default()
            }),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        !head.model_pick.open,
        "converging applied model/effort must close model_pick: {head:?}"
    );
    let head = chat
        .commit(Batch {
            settle_model: Some(SettleModel {
                expected_gen: head.desired_gen,
                harness: "claude".into(),
                model: LaunchModel::recorded("m1"),
                effort: "low".into(),
                notice: None,
                failed: Some((head.model_pick.generation, "drift after close".into())),
            }),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        head.pick_failure.is_none(),
        "closed model_pick must reject failure settle: {head:?}"
    );

    let head = chat
        .commit(Batch {
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/1".into()),
                before: ChatPermissionMode::AcceptEdits,
                expected: Some(head.mode_pick.clone()),
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    let mode_gen1 = head.mode_pick.generation;
    assert_eq!(head.mode_pick.before, ChatPermissionMode::AcceptEdits);
    assert_ne!(
        head.applied.mode_tried_gen,
        Some(mode_gen1),
        "OpenMode must advance mode_pick generation past prior mode_tried_gen: {head:?}"
    );
    let head = chat
        .commit(Batch {
            applied: Some(Applied {
                harness: "claude".into(),
                model: "m2".into(),
                effort: "high".into(),
                desired_gen: head.desired_gen,
                mode_tried_gen: Some(0),
                ..Applied::default()
            }),
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        head.mode_pick.before,
        ChatPermissionMode::AcceptEdits,
        "stale batch.applied must not overwrite mode_pick.before: {head:?}"
    );
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::ConfirmMode {
                pick_gen: mode_gen1,
                mode: ChatPermissionMode::Auto,
                final_step: false,
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        head.mode_pick.open && head.mode_pick.before == ChatPermissionMode::AcceptEdits,
        "non-final ConfirmMode for current generation must keep mode_pick open and before unchanged: {head:?}"
    );
    let stale_before_open = head.mode_pick.clone();
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/2".into()),
                before: ChatPermissionMode::Auto,
                expected: Some(head.mode_pick.clone()),
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        head.mode_pick.before,
        ChatPermissionMode::AcceptEdits,
        "second OpenMode while open must keep the original confirmed before: {head:?}"
    );
    let err = chat
        .commit(Batch {
            desired: Some(Desired {
                harness: "claude".into(),
                permission_mode: ChatPermissionMode::Yolo,
                ..Desired::default()
            }),
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/stale-gen".into()),
                before: ChatPermissionMode::AcceptEdits,
                expected: Some(stale_before_open),
            }],
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(
        cause::<Conflict>(&*err).is_some(),
        "OpenMode with stale generation must return Conflict: {err}"
    );
    let before_older_confirm = chat.head().await.unwrap().mode_pick;
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::ConfirmMode {
                pick_gen: mode_gen1,
                mode: ChatPermissionMode::Auto,
                final_step: true,
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        head.mode_pick.open && head.mode_pick.before == ChatPermissionMode::Auto,
        "ConfirmMode for older generation must update mode_pick.before without closing: {head:?}"
    );
    let err = chat
        .commit(Batch {
            desired: Some(Desired {
                harness: "claude".into(),
                permission_mode: ChatPermissionMode::Yolo,
                ..Desired::default()
            }),
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/stale-before".into()),
                before: ChatPermissionMode::AcceptEdits,
                expected: Some(before_older_confirm),
            }],
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(
        cause::<Conflict>(&*err).is_some(),
        "OpenMode with stale before must return Conflict: {err}"
    );
    let after_conflict = chat.head().await.unwrap();
    assert_ne!(
        after_conflict.desired.permission_mode,
        ChatPermissionMode::Yolo,
        "Conflict in OpenMode must roll back desired mutation: {after_conflict:?}"
    );
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::RefuseMode {
                pick_gen: mode_gen1,
                actual: None,
                reason: "stale mode err".into(),
                text: "stale".into(),
                at: 10,
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        head.pick_failure.is_none() && head.mode_pick.open,
        "stale RefuseMode gen must be ignored: {head:?}"
    );
    let open_before_close = head.mode_pick.clone();
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::ConfirmMode {
                pick_gen: head.mode_pick.generation,
                mode: ChatPermissionMode::Yolo,
                final_step: true,
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        !head.mode_pick.open && head.mode_pick.before.is_empty(),
        "final ConfirmMode for current generation must close mode_pick: {head:?}"
    );
    let err = chat
        .commit(Batch {
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/stale-open".into()),
                before: ChatPermissionMode::Auto,
                expected: Some(open_before_close),
            }],
            ..Batch::default()
        })
        .await
        .unwrap_err();
    assert!(
        cause::<Conflict>(&*err).is_some(),
        "OpenMode with stale open=true after ConfirmMode close must return Conflict: {err}"
    );
    let head = chat
        .commit(Batch {
            desired: Some(Desired {
                harness: "claude".into(),
                permission_mode: ChatPermissionMode::AcceptEdits,
                ..Desired::default()
            }),
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/same-step-1".into()),
                before: ChatPermissionMode::Yolo,
                expected: Some(head.mode_pick.clone()),
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    let same_step_gen1 = head.mode_pick.generation;
    let head = chat
        .commit(Batch {
            desired: Some(Desired {
                harness: "claude".into(),
                permission_mode: ChatPermissionMode::Yolo,
                ..Desired::default()
            }),
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/same-step-2".into()),
                before: ChatPermissionMode::Yolo,
                expected: Some(head.mode_pick.clone()),
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    let same_step_gen2 = head.mode_pick.generation;
    let head = chat
        .commit(Batch {
            picks: vec![
                PickChange::ConfirmMode {
                    pick_gen: same_step_gen1,
                    mode: ChatPermissionMode::AcceptEdits,
                    final_step: false,
                },
                PickChange::RefuseMode {
                    pick_gen: same_step_gen2,
                    actual: None,
                    reason: "unoffered in same step".into(),
                    text: "unoffered".into(),
                    at: 15,
                },
            ],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        head.desired.permission_mode,
        ChatPermissionMode::AcceptEdits,
        "ConfirmMode + RefuseMode in one batch must update before first and revert to accept_edits: {head:?}"
    );
    assert!(!head.mode_pick.open);

    let head = chat
        .commit(Batch {
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/reopen".into()),
                before: ChatPermissionMode::Auto,
                expected: Some(head.mode_pick.clone()),
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    let race_gen1 = head.mode_pick.generation;
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/reopen-2".into()),
                before: ChatPermissionMode::Auto,
                expected: Some(head.mode_pick.clone()),
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    let race_gen2 = head.mode_pick.generation;
    chat.commit(Batch {
        picks: vec![PickChange::OpenMode {
            notice: Some("mode/reopen-3".into()),
            before: ChatPermissionMode::Auto,
            expected: Some(head.mode_pick.clone()),
        }],
        ..Batch::default()
    })
    .await
    .unwrap();
    let head = chat
        .commit(Batch {
            picks: vec![
                PickChange::ConfirmMode {
                    pick_gen: race_gen1,
                    mode: ChatPermissionMode::AcceptEdits,
                    final_step: false,
                },
                PickChange::RefuseMode {
                    pick_gen: race_gen2,
                    actual: None,
                    reason: "stale in same step".into(),
                    text: "stale".into(),
                    at: 16,
                },
            ],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert!(
        head.mode_pick.open && head.mode_pick.before == ChatPermissionMode::AcceptEdits,
        "ConfirmMode + stale RefuseMode in one batch must still update before for concurrent gen3: {head:?}"
    );

    chat.commit(Batch {
        leaving: Some(Choice {
            harness: "opencode".into(),
            model: "m1".into(),
            effort: String::new(),
        }),
        ..Batch::default()
    })
    .await
    .unwrap();
    chat.park("claude").await.unwrap();
    chat.hold("opencode").await.unwrap();
    let held = chat.head().await.unwrap();
    assert!(
        !held.mode_pick.open && held.mode_pick.before.is_empty(),
        "cross-harness hold must close mode_pick and clear before: {held:?}"
    );

    let head = chat
        .commit(Batch {
            desired: Some(Desired {
                harness: "opencode".into(),
                permission_mode: ChatPermissionMode::AcceptEdits,
                ..Desired::default()
            }),
            picks: vec![PickChange::OpenMode {
                notice: Some("mode/empty-before".into()),
                before: ChatPermissionMode::default(),
                expected: None,
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    let empty_gen = head.mode_pick.generation;
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::RefuseMode {
                pick_gen: empty_gen,
                actual: None,
                reason: "refused with empty before".into(),
                text: "refused".into(),
                at: 20,
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        head.desired.permission_mode,
        ChatPermissionMode::AcceptEdits,
        "RefuseMode with empty before must not clear desired.permission_mode: {head:?}"
    );

    let closed_gen = head.mode_pick.generation;
    let head = chat
        .commit(Batch {
            picks: vec![PickChange::RefuseMode {
                pick_gen: closed_gen,
                actual: Some(ChatPermissionMode::Yolo),
                reason: "closed restore denied".into(),
                text: "Claude Code did not switch to Auto: closed restore denied".into(),
                at: 21,
            }],
            ..Batch::default()
        })
        .await
        .unwrap();
    assert_eq!(
        head.desired.permission_mode,
        ChatPermissionMode::Yolo,
        "closed-pick RefuseMode with actual must update desired to actual: {head:?}"
    );
    assert_eq!(
        head.pick_failure.as_ref().map(|f| f.kind),
        Some(FailureKind::ModeFailed),
        "{head:?}"
    );
}

#[tokio::test]
async fn paged_timeline_rows_preserve_run_shapes_across_restart_and_page_sizes() {
    use attn_harness::chatlog::{
        Approval, ApprovalState, Attn, CallStatus, Card, Context, Diff, Failure, FailureKind,
        Notice, NoticeEvent, Reasoning, SlashCommand, SlashCommands, Usage,
    };

    let (folder, log) = new_log();
    let chat = log.chat("complex");

    let mut entries = Vec::new();
    let mut push = |id: &str, data: Data| {
        entries.push(Change::Add(Add {
            id: id.into(),
            data,
        }));
    };

    // Run 1: commands notice, user, reasoning, 3 calls (2 edits on same file + 1 read), assistant, card, answered end.
    push(
        "n/cmds",
        Data::Notice(Notice {
            event: NoticeEvent::COMMANDS,
            commands: Some(SlashCommands {
                harness: "claude".into(),
                items: vec![SlashCommand {
                    name: "review".into(),
                    ..SlashCommand::default()
                }],
            }),
            at: 100,
            ..Notice::default()
        }),
    );
    push(
        "u/1",
        Data::User(User {
            text: "fix bug".into(),
            at: 1000,
            ..User::default()
        }),
    );
    push(
        "r/1",
        Data::Reasoning(Reasoning {
            text: "checking".into(),
            at: 1100,
        }),
    );
    push(
        "c/1",
        Data::Call(Box::new(Call {
            tool: ToolKind::EDIT,
            name: "Edit".into(),
            subject: "src/a.rs".into(),
            status: CallStatus::DONE,
            diff: Some(Diff {
                added: 4,
                removed: 1,
                patch: "+a".into(),
                truncated: false,
            }),
            started: 1200,
            ended: 1300,
            ..Call::default()
        })),
    );
    push(
        "c/2",
        Data::Call(Box::new(Call {
            tool: ToolKind::EDIT,
            name: "Edit".into(),
            subject: "src/a.rs".into(),
            status: CallStatus::DONE,
            started: 1400,
            ended: 1500,
            ..Call::default()
        })),
    );
    push(
        "c/3",
        Data::Call(Box::new(Call {
            tool: ToolKind::READ,
            name: "Read".into(),
            subject: "src/b.rs".into(),
            status: CallStatus::DONE,
            started: 1600,
            ended: 1700,
            ..Call::default()
        })),
    );
    push(
        "card/1",
        Data::Card(Card {
            module: "mod".into(),
            screen: "scr".into(),
            text: "card 1".into(),
            run: "u/1".into(),
            at: 1750,
            by_agent: true,
            ..Card::default()
        }),
    );
    push(
        "a/1",
        Data::Assistant(Assistant {
            text: "Fixed it.".into(),
            at: 1800,
            ..Assistant::default()
        }),
    );
    push(
        "e/1",
        Data::End(End {
            outcome: Outcome::ANSWERED,
            harness: "claude".into(),
            model: "opus".into(),
            usage: Some(Usage {
                input: 100,
                output: 50,
                ..Usage::default()
            }),
            context: Some(Context {
                used: 150,
                size: 200_000,
            }),
            at: 1900,
            ..End::default()
        }),
    );

    // Run 2: silent NO_REPLY run with a card, a non-quiet notice, and a subagent call tree with a waiting child.
    push(
        "attn/2",
        Data::Attn(Attn {
            text: "check inbox".into(),
            at: 2000,
            ..Attn::default()
        }),
    );
    push(
        "c/2/parent",
        Data::Call(Box::new(Call {
            tool: ToolKind::AGENT,
            name: "Agent".into(),
            subject: "sub".into(),
            status: CallStatus::DONE,
            started: 2100,
            ended: 2300,
            ..Call::default()
        })),
    );
    push(
        "c/2/child",
        Data::Call(Box::new(Call {
            tool: ToolKind::EXECUTE,
            name: "Bash".into(),
            subject: "rm -rf".into(),
            status: CallStatus::RUNNING,
            parent: "c/2/parent".into(),
            approval: Some(Approval {
                state: ApprovalState::WAITING,
                ..Approval::default()
            }),
            started: 2150,
            ..Call::default()
        })),
    );
    push(
        "n/2/info",
        Data::Notice(Notice {
            event: NoticeEvent::INFO,
            text: "info note".into(),
            at: 2200,
            ..Notice::default()
        }),
    );
    push(
        "card/2",
        Data::Card(Card {
            module: "mod".into(),
            screen: "scr".into(),
            text: "silent card".into(),
            run: "attn/2".into(),
            at: 2250,
            ..Card::default()
        }),
    );
    push(
        "e/2",
        Data::End(End {
            outcome: Outcome::NO_REPLY,
            at: 2400,
            ..End::default()
        }),
    );

    // Run 3: lone non-folded call, taken-back reasoning, subagent parent + child, failed end.
    push(
        "u/3",
        Data::User(User {
            text: "next".into(),
            at: 3000,
            ..User::default()
        }),
    );
    push(
        "r/3/empty",
        Data::Reasoning(Reasoning {
            text: String::new(),
            at: 3050,
        }),
    );
    push(
        "c/3/lone",
        Data::Call(Box::new(Call {
            tool: ToolKind::SEARCH,
            name: "Grep".into(),
            subject: "foo".into(),
            status: CallStatus::DONE,
            started: 3100,
            ended: 3150,
            ..Call::default()
        })),
    );
    push(
        "c/3/parent",
        Data::Call(Box::new(Call {
            tool: ToolKind::AGENT,
            name: "Agent".into(),
            subject: "helper".into(),
            status: CallStatus::DONE,
            started: 3200,
            ended: 3400,
            ..Call::default()
        })),
    );
    push(
        "c/3/child",
        Data::Call(Box::new(Call {
            tool: ToolKind::READ,
            name: "Read".into(),
            subject: "lib.rs".into(),
            status: CallStatus::DONE,
            parent: "c/3/parent".into(),
            started: 3250,
            ended: 3300,
            ..Call::default()
        })),
    );
    push(
        "e/3",
        Data::End(End {
            outcome: Outcome::FAILED,
            failure: Some(Failure::new(FailureKind::AttnFailed, "boom")),
            at: 3500,
            ..End::default()
        }),
    );

    // Run 4: open tail run with a running call (must stay unfolded!).
    push(
        "u/4",
        Data::User(User {
            text: "still running".into(),
            at: 4000,
            ..User::default()
        }),
    );
    push(
        "c/4/1",
        Data::Call(Box::new(Call {
            tool: ToolKind::READ,
            name: "Read".into(),
            subject: "x.rs".into(),
            status: CallStatus::DONE,
            started: 4100,
            ended: 4150,
            ..Call::default()
        })),
    );
    push(
        "c/4/2",
        Data::Call(Box::new(Call {
            tool: ToolKind::EXECUTE,
            name: "Bash".into(),
            subject: "cargo test".into(),
            status: CallStatus::RUNNING,
            started: 4200,
            ..Call::default()
        })),
    );

    chat.commit(Batch {
        entries,
        desired: Some(Desired {
            harness: "claude".into(),
            ..Desired::default()
        }),
        ..Batch::default()
    })
    .await
    .unwrap();

    let before_restart = rows_of(
        &chat,
        Query {
            limit: 40,
            ..Query::default()
        },
    )
    .await;
    log.close().await;

    let log = open(folder.path()).unwrap();
    let chat = log.chat("complex");
    let full = rows_of(
        &chat,
        Query {
            limit: 40,
            ..Query::default()
        },
    )
    .await;
    assert_eq!(full, before_restart);

    let summary: Vec<(&str, &str)> = full
        .iter()
        .map(|row| (row["_tag"].as_str().unwrap(), row["id"].as_str().unwrap()))
        .collect();
    assert_eq!(
        summary,
        [
            ("user", "u/1"),
            ("work", "w3"),
            ("assistant", "a/1"),
            ("turn", "e/1"),
            ("card", "card/1"),
            ("call", "c/2/parent"),
            ("notice", "n/2/info"),
            ("card", "card/2"),
            ("user", "u/3"),
            ("call", "c/3/lone"),
            ("call", "c/3/parent"),
            ("end", "e/3"),
            ("user", "u/4"),
            ("call", "c/4/1"),
            ("call", "c/4/2"),
        ]
    );

    let work = &full[1];
    assert_eq!(work["calls"], serde_json::json!({ "edit": 2, "read": 1 }));
    assert_eq!(work["files"], 1);
    assert_eq!(work["ms"], 500);
    assert_eq!(full[3]["ms"], 900);
    assert_eq!(full[3]["at"], 1900);
    assert_eq!(full[5]["waiting"], 1);
    assert_eq!(full[5]["calls"], serde_json::json!({ "execute": 1 }));
    assert_eq!(full[10]["calls"], serde_json::json!({ "read": 1 }));
    assert_eq!(full[11]["outcome"], "failed");
    assert_eq!(full[14]["status"], "running");

    for (limit, expected_pages) in [(1, 4), (5, 2), (40, 1)] {
        let mut collected: Vec<Value> = Vec::new();
        let mut to = 0;
        let mut pages = 0;
        loop {
            let page = read_rows(
                &chat,
                Query {
                    to,
                    limit,
                    ..Query::default()
                },
            )
            .await
            .unwrap();
            pages += 1;
            let mut parsed: Vec<Value> = page
                .rows
                .into_iter()
                .map(|row| serde_json::from_str(row.json.get()).unwrap())
                .collect();
            parsed.append(&mut collected);
            collected = parsed;
            if page.before == 0 {
                break;
            }
            to = page.before;
        }
        assert_eq!(pages, expected_pages, "page count for limit={limit}");
        assert_eq!(collected, full, "paged rows differed at limit={limit}");
    }

    let unfolded = rows_of(
        &chat,
        Query {
            from: work["from"].as_i64().unwrap(),
            to: work["to"].as_i64().unwrap(),
            work: work["id"].as_str().unwrap().into(),
            ..Query::default()
        },
    )
    .await;
    let unfolded_ids: Vec<&str> = unfolded
        .iter()
        .map(|row| row["id"].as_str().unwrap())
        .collect();
    assert_eq!(unfolded_ids, ["r/1", "c/1", "c/2", "c/3"]);
    log.close().await;
}
