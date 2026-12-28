//! Plays a chat that Go wrote down against the chat log and its timeline, and says what each step answered.

#[path = "../support/log_of_sessions.rs"]
mod log_of_sessions;

use std::path::Path;
use std::sync::Arc;

use attn_harness::RawJson;
use attn_harness::chatlog::{
    Add, Answer, Applied, ApprovalChoice, Assistant, Attn, Author, BackgroundTask, Batch, Call,
    Card, Change, Chat, CompactTrigger, Data, Desired, End, Entry, Hold, Input, InputChange,
    InputState, Kind, Log, Mark, Move, NEWEST, Notice, Read, Reasoning, SettleModel, Speech, User,
    Wait,
};
use attn_harness::harness::{BotTold, Choice, TurnUse};
use attn_harness::timeline::{self, Harnesses, Query, read_rows};
use attn_machine::courier::Source;
use attn_protocol::{ApprovalRule, ChatFrom, ChatPermission, ChatPicture, InboxRingRecord};
use attn_rt::CancelCtx;
use attn_rt::files::here;
use attn_rt::golang::json;
use log_of_sessions::log_of_sessions;
use serde::Deserialize;

#[derive(Deserialize)]
struct DataAsked {
    id: String,
    kind: String,
    data: RawJson,
}

impl DataAsked {
    fn data(&self) -> Data {
        fn read<T: serde::de::DeserializeOwned>(from: &RawJson) -> T {
            serde_json::from_str(from.text()).unwrap()
        }
        let from = &self.data;
        match <Kind as attn_harness::Named>::read(&self.kind).unwrap() {
            Kind::User => Data::User(read::<User>(from)),
            Kind::Assistant => Data::Assistant(read::<Assistant>(from)),
            Kind::Reasoning => Data::Reasoning(read::<Reasoning>(from)),
            Kind::Call => Data::Call(read::<Box<Call>>(from)),
            Kind::Notice => Data::Notice(read::<Notice>(from)),
            Kind::End => Data::End(read::<End>(from)),
            Kind::Card => Data::Card(read::<Card>(from)),
            Kind::Attn => Data::Attn(read::<Attn>(from)),
        }
    }

    fn add(self) -> Add {
        Add {
            data: self.data(),
            id: self.id,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ChangeAsked {
    Add(DataAsked),
    Set(DataAsked),
    Place(DataAsked),
    Note(DataAsked),
    Append(String, String),
}

#[derive(Deserialize)]
struct InputAsked {
    id: String,
    author: Author,
    text: String,
    #[serde(default)]
    pictures: Vec<ChatPicture>,
    turn: u8,
    ring: Option<InboxRingRecord>,
    compact: CompactTrigger,
    from: Option<ChatFrom>,
    instructions: Option<i64>,
    ask: String,
    shown: String,
}

#[derive(Deserialize)]
struct MoveAsked {
    id: String,
    to: InputState,
    prompt: String,
    instructions: Option<i64>,
    routines: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum InputChangeAsked {
    Take(Box<InputAsked>),
    Move(MoveAsked),
    Unsent(String),
    Settle(String),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HoldAsked {
    call: String,
    request: RawJson,
    choice: ApprovalChoice,
    words: String,
    rule: Option<ApprovalRule>,
}

#[derive(Deserialize)]
struct SettleAsked {
    r#gen: i64,
    model: Choice,
    notice: Option<DataAsked>,
}

#[derive(Deserialize)]
struct WaitAsked {
    rpc: i64,
    method: String,
    input: String,
}

#[derive(Deserialize)]
struct MarkAsked {
    host: String,
    offset: i64,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct BatchAsked {
    entries: Vec<ChangeAsked>,
    inputs: Vec<InputChangeAsked>,
    journal: Option<MarkAsked>,
    journal_ended: String,
    out: Vec<String>,
    passed: i64,
    waits: Vec<WaitAsked>,
    answered: Vec<i64>,
    session: String,
    forget_session: bool,
    config: String,
    leaving: Option<Choice>,
    stays: bool,
    caught_up: bool,
    state: Option<String>,
    hold: Vec<HoldAsked>,
    answers: Vec<HoldAsked>,
    cancel_holds: bool,
    released: Vec<String>,
    desired: Option<Desired>,
    expected_gen: Option<i64>,
    applied: Option<Applied>,
    settle: Option<SettleAsked>,
    stopped_at: Option<i64>,
    background: Option<Vec<BackgroundTask>>,
    running: Option<i64>,
}

fn change(asked: ChangeAsked) -> Change {
    match asked {
        ChangeAsked::Add(entry) => Change::Add(entry.add()),
        ChangeAsked::Set(entry) => Change::Set {
            data: entry.data(),
            id: entry.id,
        },
        ChangeAsked::Place(entry) => match entry.data() {
            Data::Card(card) => Change::Place { id: entry.id, card },
            data => panic!("{data:?} is no card"),
        },
        ChangeAsked::Note(entry) => match entry.data() {
            Data::Notice(notice) => Change::Note(notice),
            data => panic!("{data:?} is no notice"),
        },
        ChangeAsked::Append(id, text) => Change::Append { id, text },
    }
}

fn input_change(asked: InputChangeAsked) -> InputChange {
    match asked {
        InputChangeAsked::Take(input) => InputChange::Take(Box::new(Input {
            id: input.id,
            author: input.author,
            text: input.text,
            pictures: input.pictures,
            turn: match input.turn {
                0 => TurnUse::Queue,
                1 => TurnUse::Steer,
                _ => TurnUse::Interrupt,
            },
            state: InputState::default(),
            ring: input.ring,
            compact: input.compact,
            from: input.from,
            bot_instructions: input.instructions,
            ask: input.ask,
            shown: input.shown,
            go_back: None,
            branch: None,
        })),
        InputChangeAsked::Move(to) => InputChange::Move(Move {
            id: to.id,
            to: to.to,
            prompt: to.prompt,
            bot_told: BotTold {
                instructions: to.instructions,
                routine_changes: to.routines,
            },
        }),
        InputChangeAsked::Unsent(id) => InputChange::MarkUnsent(id),
        InputChangeAsked::Settle(id) => InputChange::SettleRing(id),
    }
}

impl BatchAsked {
    fn batch(self) -> Batch {
        Batch {
            entries: self.entries.into_iter().map(change).collect(),
            inputs: self.inputs.into_iter().map(input_change).collect(),
            journal: self.journal.map(|mark| Mark {
                host: mark.host,
                offset: mark.offset,
            }),
            journal_ended: self.journal_ended,
            out: self.out,
            passed: self.passed,
            places: Vec::new(),
            waits: self
                .waits
                .into_iter()
                .map(|wait| Wait {
                    rpc: wait.rpc,
                    method: wait.method,
                    input: wait.input,
                })
                .collect(),
            answered: self.answered,
            agent_session: self.session,
            forget_agent_session: self.forget_session,
            agent_config: self.config,
            leaving: self.leaving,
            stays: self.stays,
            caught_up: self.caught_up,
            state: self.state.map(String::into_bytes),
            hold: self
                .hold
                .into_iter()
                .map(|hold| Hold {
                    call: hold.call,
                    request: hold.request,
                    answer: Answer::default(),
                })
                .collect(),
            answers: self
                .answers
                .into_iter()
                .map(|answer| Answer {
                    call: answer.call,
                    choice: answer.choice,
                    words: answer.words,
                    rule: answer.rule,
                })
                .collect(),
            cancel_holds: self.cancel_holds,
            released: self.released,
            desired: self.desired,
            desired_expected_gen: self.expected_gen,
            applied: self.applied,
            settle_model: self.settle.map(|settle| SettleModel {
                expected_gen: settle.r#gen,
                harness: settle.model.harness,
                model: settle.model.model,
                effort: settle.model.effort,
                notice: settle.notice.map(DataAsked::add),
            }),
            stopped_at: self.stopped_at,
            background: self.background,
            running: self.running,
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RowsAsked {
    from: i64,
    to: i64,
    limit: i64,
    work: String,
    waiting: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Step {
    Commit(Box<BatchAsked>),
    Hold(String),
    Park(String),
    Pull(serde::de::IgnoredAny),
    Reopen(serde::de::IgnoredAny),
    Rows(RowsAsked),
    Read(i64),
}

type Answered<T> = Result<T, attn_harness::Error>;

fn or<T: ToString>(answer: Answered<T>) -> String {
    match answer {
        Ok(value) => value.to_string(),
        Err(err) => format!("error: {err}"),
    }
}

fn screen(chat: &Chat) -> Source {
    let harnesses = Harnesses {
        goes_back: None,
        shows_branches: None,
        compact_threshold: Some(Arc::new(|id, model, size| {
            size - (id.len() + model.len()) as i64
        })),
        permission: Some(Arc::new(|id, picked| {
            (id == "claude").then(|| ChatPermission {
                mode: picked.into(),
                modes: vec!["accept_edits".into(), "auto".into()],
            })
        })),
    };
    timeline::source(chat.clone(), "c", harnesses)
}

/// Fails at the first line that differs from what Go answered.
/// Plays the scenario with the chat in the log, and with it in a session.
pub async fn agrees(scenario: &str, want: &str) {
    for in_sessions in [false, true] {
        agrees_in(scenario, want, in_sessions).await;
    }
}

async fn agrees_in(scenario: &str, want: &str, in_sessions: bool) {
    let got = play(scenario, in_sessions).await;
    let mut lines = got.lines().zip(want.lines()).enumerate();
    if let Some((line, (got, want))) = lines.find(|(_, (got, want))| got != want) {
        let apart = got
            .bytes()
            .zip(want.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let near = |text: &str| {
            String::from_utf8_lossy(
                &text.as_bytes()[apart.saturating_sub(200)..text.len().min(apart + 300)],
            )
            .into_owned()
        };
        panic!(
            "line {line}, in sessions: {in_sessions}, of {:.300}\nRust: {}\n  Go: {}",
            scenario,
            near(got),
            near(want)
        );
    }
    assert_eq!(
        got.lines().count(),
        want.lines().count(),
        "the lines of {scenario:.300}"
    );
}

async fn play(scenario: &str, in_sessions: bool) -> String {
    let ctx = CancelCtx::background();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("chatlog.db");
    let open = match in_sessions {
        true => Log::open_in_sessions,
        false => Log::open,
    };
    let log = here(|fs| open(fs, path.to_str().unwrap(), Arc::new(|_| {}))).unwrap();
    let chat = log.chat("c");
    let mut watching = screen(&chat);
    let mut said = Vec::new();
    let steps: Vec<Step> = serde_json::from_str(scenario).unwrap();
    for (i, step) in steps.into_iter().enumerate() {
        said.push(match step {
            Step::Commit(batch) => or(chat.commit(batch.batch()).await.map(|head| head.position)),
            Step::Hold(harness) => or(chat.hold(&harness).await.map(|left| {
                let held = left.is_some();
                let left = left.unwrap_or_default();
                format!("{} {} {held}", left.host, left.offset)
            })),
            Step::Park(harness) => or(chat
                .park(&harness)
                .await
                .map(|(left, to)| format!("{} {} {}", left.host, left.offset, json(&to).unwrap()))),
            step @ (Step::Pull(_) | Step::Reopen(_)) => {
                if let Step::Reopen(_) = step {
                    watching = screen(&chat);
                }
                let mark = BackgroundTask {
                    id: "pull".into(),
                    kind: "other".to_string().into(),
                    started: i as i64 + 1,
                    ..BackgroundTask::default()
                };
                let mark = Batch {
                    background: Some(vec![mark]),
                    ..Batch::default()
                };
                chat.commit(mark).await.unwrap();
                match watching(ctx.clone()).await {
                    Ok(load) => {
                        format!("{} {}", load.fresh, String::from_utf8(load.bytes).unwrap())
                    }
                    Err(err) => format!("error: {err}"),
                }
            }
            Step::Rows(asked) => {
                let query = Query {
                    goes_back: None,
                    from: asked.from,
                    to: asked.to,
                    limit: asked.limit,
                    work: asked.work,
                    waiting: asked.waiting,
                    branches: false,
                };
                or(read_rows(&chat, query)
                    .await
                    .map(|page| json(&page).unwrap()))
            }
            Step::Read(at) => reads(&log, &chat, at).await,
        });
    }
    let stored = match in_sessions {
        true => {
            assert!(!path.exists(), "the chat log was opened");
            let copy = folder.path().join("copy.db");
            assert!(log_of_sessions(&path, &copy));
            copy
        }
        false => path,
    };
    let shown = said.join("\n") + "\n" + &chat_dump(&stored);
    log.close().await;
    shown
}

/// A list of values that differ in type.
macro_rules! list {
    ($($item:expr),* $(,)?) => {
        format!("[{}]", [$(json(&$item).unwrap()),*].join(","))
    };
}

fn seqs(read: Read) -> String {
    let entries = read.entries.iter().map(|entry| entry.seq);
    json(
        &std::iter::once(read.position)
            .chain(entries)
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

fn one(entry: Option<Entry>) -> String {
    match entry {
        Some(entry) => list![true, entry.seq, entry.id, entry.changed],
        None => list![false, 0, "", 0],
    }
}

fn inputs(all: Vec<Input>) -> String {
    let shown = all.into_iter().map(|input| {
        list![
            input.id,
            input.author,
            input.text,
            input.pictures.len(),
            input.turn as u8,
            input.state,
            input.ring,
            input.compact,
            input.from,
            input.bot_instructions,
            input.ask,
            input.shown,
        ]
    });
    format!("[{}]", shown.collect::<Vec<_>>().join(","))
}

fn told(told: BotTold) -> String {
    list![told.instructions, told.routine_changes]
}

fn speech(speech: Speech) -> String {
    list![
        speech.by_attn(),
        speech.holds_words(),
        speech.waits(),
        speech.unseen()
    ]
}

async fn reads(log: &Log, chat: &Chat, at: i64) -> String {
    let step = chat.read_step().await.unwrap();
    let head = step.head;
    let shown_head = list![
        head.position,
        head.agent_session,
        head.agent_config,
        head.journal.host,
        head.journal.offset,
        head.journal_ended,
        head.out_seq,
        head.harness,
        head.leaving_for,
        head.owed,
        head.desired,
        head.desired_gen,
        head.applied,
        head.stopped_at,
        head.background,
        head.taken_from("claude"),
        head.taken_from("codex"),
    ];
    let waiting = step
        .waiting
        .into_iter()
        .map(|wait| list![wait.rpc, wait.method, wait.input]);
    let held = step.held.into_iter().map(|hold| {
        let answer = hold.answer;
        list![
            hold.call,
            hold.request.text(),
            answer.call,
            answer.choice,
            answer.words,
            answer.rule
        ]
    });
    let owed = chat.outbox().await.unwrap();
    let owed = owed.into_iter().map(|line| list![line.seq, line.text]);
    let state = chat
        .state()
        .await
        .map(|state| json(&String::from_utf8(state).unwrap()).unwrap());
    let began = chat
        .run_before(at)
        .await
        .map(|entry| json(&entry.into_iter().map(|entry| entry.seq).collect::<Vec<_>>()).unwrap());
    let texts = |texts: Vec<String>| json(&texts).unwrap();
    [
        ("head", Ok(shown_head)),
        (
            "waiting",
            Ok(format!("[{}]", waiting.collect::<Vec<_>>().join(","))),
        ),
        (
            "held",
            Ok(format!("[{}]", held.collect::<Vec<_>>().join(","))),
        ),
        ("stored", Ok(inputs(step.stored))),
        ("state", state),
        (
            "count",
            chat.count(at, NEWEST, &[Kind::Call, Kind::User])
                .await
                .map(|count| count.to_string()),
        ),
        ("first", chat.first(at, Kind::End).await.map(one)),
        ("changed", chat.changed(at).await.map(seqs)),
        ("page", chat.page(at, 3).await.map(seqs)),
        ("from", chat.from(at, 3).await.map(seqs)),
        ("entry", chat.entry("u/i1").await.map(one)),
        ("prefix", chat.entries_with_prefix("u/").await.map(seqs)),
        ("prefix_empty", chat.entries_with_prefix("").await.map(seqs)),
        ("speech", chat.speech().await.map(speech)),
        ("speech_before", chat.speech_before(at).await.map(speech)),
        ("marks", chat.marks(at).await.map(seqs)),
        ("ends", chat.ends(at).await.map(seqs)),
        (
            "entry_before",
            chat.entry_before(at, "card/").await.map(one),
        ),
        ("inputs", chat.inputs_with_prefix("i").await.map(inputs)),
        (
            "inputs_empty",
            chat.inputs_with_prefix("").await.map(inputs),
        ),
        ("told", chat.bot_told(None).await.map(told)),
        ("told_until", chat.bot_told(Some(at)).await.map(told)),
        (
            "ends_after",
            chat.ends_after(at).await.map(|yes| yes.to_string()),
        ),
        ("last_end", chat.last_end().await.map(|seq| seq.to_string())),
        (
            "shown_end_after",
            chat.shown_end_after(at).await.map(|yes| yes.to_string()),
        ),
        ("run_before", began),
        ("carried", chat.carried_by("i1").await.map(texts)),
        ("unsettled", chat.unsettled_rings().await.map(inputs)),
        (
            "outbox",
            Ok(format!("[{}]", owed.collect::<Vec<_>>().join(","))),
        ),
        (
            "last_said",
            chat.last_said(|key| key == "speaks").await.map(one),
        ),
        ("holding", log.holding("s1").await.map(texts)),
    ]
    .map(|(name, answer)| format!("{name} {}", or(answer)))
    .join("\n")
}

fn dumped(path: &Path, query: &str) -> Vec<String> {
    let db = rusqlite::Connection::open(path).unwrap();
    let mut query = db.prepare(query).unwrap();
    let lines = query.query_map([], |row| {
        use rusqlite::types::ValueRef;
        Ok(match row.get_ref(0)? {
            ValueRef::Integer(n) => n.to_string(),
            other => other.as_str()?.to_string(),
        })
    });
    lines.unwrap().map(Result::unwrap).collect()
}

fn chat_dump(path: &Path) -> String {
    let tables = [
        "chat",
        "entry",
        "input",
        "outbox",
        "waiting",
        "held",
        "harness_session",
    ];
    let rows = tables.iter().flat_map(|table| {
        let columns = dumped(
            path,
            &format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid"),
        );
        let columns: Vec<_> = columns
            .iter()
            .map(|column| format!("quote({column})"))
            .collect();
        let columns = columns.join(" || ',' || ");
        dumped(
            path,
            &format!("SELECT '{table} ' || {columns} FROM {table} ORDER BY 1"),
        )
    });
    rows.collect::<Vec<_>>().join("\n")
}

/// The tables and the versions of a new log.
pub fn schema() -> String {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("chatlog.db");
    let log = here(|fs| Log::open(fs, path.to_str().unwrap(), Arc::new(|_| {}))).unwrap();
    let made = [
        "SELECT name || ' ' || sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name",
        "SELECT version FROM schema_migrations ORDER BY 1",
        "PRAGMA journal_mode",
    ];
    let made = made
        .iter()
        .flat_map(|query| dumped(&path, query))
        .collect::<Vec<_>>();
    drop(log);
    made.join("\n")
}
