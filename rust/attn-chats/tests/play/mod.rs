//! Plays a chat with an agent program from outside: a daemon in a process of its own, a program that says what the play
//! says, a clock that the play moves, and the sessions of its chats on disk. After each step a play notes what the program read, what
//! the daemon was told, and which rows changed.

#![expect(
    clippy::print_stderr,
    reason = "play runner prints replay progress and failures to stderr"
)]

pub mod accounts;
pub mod attnx;
pub mod background;
pub mod closing;
pub mod compaction_failed;
pub mod daemon;
pub mod failed_start;
pub mod given_up;
pub mod harness_table;
pub mod in_doubt_steers;
pub mod late_press;
pub mod left;
pub mod program;
pub mod recorded;
pub mod silent;
pub mod stopping;
pub mod stops;
pub mod storm;
pub mod unkept;

#[path = "../../../attn-harness/tests/support/log_of_sessions.rs"]
mod log_of_sessions;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::os::unix::fs::{MetadataExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use self::daemon::LOGIN_ENV_ASKED;
use self::log_of_sessions::log_of_sessions;
use attn_adapters::chatdef::definitions;
use attn_harness::chatlog::UNUSED_SESSION_TIMER;
use attn_ptyhost::harnesshost::{Config as HostConfig, Hosts};
use attn_rt::{Lifetime as Life, golang};
use attn_test_programs::write_program;
use regex::Regex;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::{Child, Command};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const SESSION: &str = "chat";

/// Healthy waits take milliseconds. No play needs it to pass: it turns a wait for nothing into a step that differs.
const STUCK: Duration = Duration::from_secs(20);

/// How long nothing must happen before a play that prints new values takes a step as done.
const QUIET: Duration = Duration::from_millis(160);

/// The same for a step in which a program ends, as the chat hears of that from its host.
const ENDING: Duration = Duration::from_millis(500);

/// How long a play that prints new values waits for a chat to read a line that changes nothing.
const UNREAD_FOR: Duration = Duration::from_secs(3);

/// How far each step of a play and each new daemon move the clock: the least that the chat log tells apart.
const TICK: Duration = Duration::from_millis(1);

/// What came of one step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub did: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub gives: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub err: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub read: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub said: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub timers: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<String>,
    /// How much the program had read and the daemon had said each time that it died.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub died: Vec<(usize, usize)>,
    /// The position of the chat log and the offset in the program's journal.
    pub at: (i64, i64),
}

enum Event {
    Daemon(Value),
    DaemonGone,
    Started(usize, Value, OwnedWriteHalf),
    Program(usize, Value),
    ProgramGone(usize),
    Clock(usize, String),
    Paused(String, UnixStream),
}

/// The program that attn installs in a play. macOS checks each new file before its first start, one at a time, and a file
/// that attn unpacked is new in every run: 8.7 s behind 40 others (2026-12-27). So the play starts it once before attn
/// does, and waits for its end as long as that takes.
pub struct Installed {
    path: String,
    started: Option<u64>,
}

impl Installed {
    /// The only argument with which the program ends at once.
    pub const FIRST_START: &str = "first-start";

    pub fn at(path: String) -> Installed {
        let started = None;
        Installed { path, started }
    }

    async fn start_when_new(&mut self) {
        let file = std::fs::metadata(&self.path).ok().map(|file| file.ino());
        if file.is_some() && file != self.started {
            let ended = Command::new(&self.path).arg(Self::FIRST_START).status();
            assert!(ended.await.unwrap().success());
            self.started = file;
        }
    }
}

struct Program {
    host: i32,
    digits: i64,
    says: OwnedWriteHalf,
    /// Each line that it read, and how many of them the play has looked at.
    reads: Vec<String>,
    seen: usize,
    alive: bool,
    eof: bool,
    /// attn started it only to ask what it offers.
    is_asked: bool,
}

pub struct Stage {
    dir: TempDir,
    root: String,
    pub harness: String,
    world: Value,
    host: String,
    daemon: Option<(Child, OwnedWriteHalf)>,
    clock: Option<OwnedWriteHalf>,
    /// The number of the daemon whose clock this is.
    nth_clock: usize,
    /// The daemon has taken the last TICK.
    ticked: bool,
    /// The clock stands still between its steps, so what a play sees does not depend on how fast it is.
    began: SystemTime,
    /// How far each step moved the clock, with the machine's time then.
    moves: Vec<(SystemTime, Duration)>,
    events: UnboundedReceiver<Event>,
    daemons: UnboundedReceiver<OwnedWriteHalf>,
    clocks: UnboundedReceiver<(usize, OwnedWriteHalf)>,
    programs: Vec<Program>,
    installed: Option<Installed>,
    orders: i64,
    answers: HashMap<i64, Value>,
    waiting: Option<i64>,
    gone: bool,
    /// How many programs have ended whose end the daemon still handles.
    ends: usize,
    /// A program ends in this step.
    is_ending: bool,
    /// How long to wait for what Go did. A play that differs has little of it left.
    patience: Duration,
    left: Option<String>,
    is_attnx: bool,
    /// attn chose an id for Claude Code that is shorter than nearly all are, so the journal's offsets are not Go's.
    pub has_short_id: bool,
    pub log: Vec<String>,
    step: Step,
    armed: HashMap<String, String>,
    armed_before: HashSet<String>,
    rows: Vec<Row>,
    /// What to add to an offset in each journal.
    shifts: HashMap<String, i64>,
    /// What to add to an offset that a failure names. The chat shows it again when other programs have run since.
    uncommitted: HashMap<i64, i64>,
    names: Names,
    wants: Option<Vec<Step>>,
    pub steps: Vec<Step>,
    pub restarts: bool,
    /// Whoever gives an order stops waiting for it at once.
    pub callers_leave: bool,
    /// What Go did in this step, when nobody waited for the answer to its order. That answer is not compared.
    unheard: Option<Step>,
    dies_at: Option<&'static str>,
    /// The daemon gets past that point in this step.
    pub is_spared: bool,
    /// The play sees when the chat's loop has nothing left to do.
    pub sees_rests: bool,
    /// The position of the log at which the chat's loop began its newest pass, and whether that pass still goes on.
    passed_at: i64,
    is_passing: bool,
    /// At that point the daemon stops in order instead, and what waits there goes on once it has begun to.
    is_orderly: bool,
    /// The play stops this daemon or kills it.
    is_dying: bool,
    /// What waits at the point where the daemon dies or stops. It would go on if this closed before the daemon is gone,
    /// as a kill on a Mac takes a moment.
    paused: Option<UnixStream>,
    /// Keeps the daemon from handling the end of a program until the play lets it.
    pub holds_ends: bool,
    held_ends: Vec<UnixStream>,
    /// Keeps each step of the chat from storing what it did until the play lets it.
    holds_steps: bool,
    held_steps: Vec<UnixStream>,
    /// Subscribes to and optionally holds mode pick commits between reading head and committing.
    sees_mode_picks: bool,
    holds_mode_picks: bool,
    held_mode_picks: Vec<UnixStream>,
    /// What the daemon has in its environment beside what each play gives it.
    env: Vec<(&'static str, String)>,
    /// What a play compares of the log includes the places that the chat can go back to.
    compares_places: bool,
    /// Has the program answer a line by itself, with one message or a list, while an order waits for that.
    replies: Option<fn(&Value) -> Option<Value>>,
}

/// Gives what is new in each run a name by the order in which it came.
#[derive(Default)]
struct Names {
    of: BTreeMap<String, String>,
    counts: HashMap<&'static str, usize>,
}

impl Names {
    fn of(&mut self, kind: &'static str, text: &str) -> String {
        if let Some(name) = self.of.get(text) {
            return name.clone();
        }
        let count = self.counts.entry(kind).or_default();
        *count += 1;
        let name = format!("<{kind}{count}>");
        self.of.insert(text.into(), name.clone());
        name
    }
}

/// A chat waits until an instant, so what is left of a wait depends on how many steps the play took since.
fn rounded(after: &str) -> String {
    static PART: LazyLock<Regex> = LazyLock::new(|| regex(r"([0-9.]+)(h|ms|m|µs|ns|s)"));
    let seconds: f64 = PART
        .captures_iter(after)
        .map(|part| {
            let of: f64 = part[1].parse().unwrap();
            of * match &part[2] {
                "h" => 3600.0,
                "m" => 60.0,
                "s" => 1.0,
                "ms" => 1e-3,
                _ => 0.0,
            }
        })
        .sum();
    match seconds {
        short if short < 1.0 => format!("{}ms", (short * 1000.0).round()),
        short if short <= 5.0 => format!("{}s", short.round()),
        long => format!("about {}m", (long / 60.0).round().max(1.0)),
    }
}

/// A column that holds a document becomes one column for each of its values.
fn spread(name: &str, value: String, into: &mut Row) {
    match serde_json::from_str(&value) {
        Ok(Value::Object(all)) if !all.is_empty() => {
            for (key, value) in all {
                let value = match value {
                    Value::Array(all) if all.is_empty() => continue,
                    Value::String(text) => match serde_json::from_str(&text) {
                        Ok(Value::Object(_)) | Err(_) => text,
                        Ok(_) => format!("{text:?}"),
                    },
                    value => value.to_string(),
                };
                spread(&format!("{name}.{key}"), value, into);
            }
        }
        _ => into.push((name.into(), value)),
    }
}

struct Column {
    name: String,
    kind: String,
    /// What a row holds that says nothing of the column, as text.
    default: String,
}

fn columns(db: &Connection, table: &str) -> Vec<Column> {
    let mut read = db
        .prepare("SELECT name, type, coalesce(dflt_value, 'NULL') FROM pragma_table_info(?1)")
        .unwrap();
    let of = |row: &rusqlite::Row<'_>| {
        let default: String = row.get(2)?;
        Ok(Column {
            name: row.get(0)?,
            kind: row.get(1)?,
            default: default.trim_start_matches('X').trim_matches('\'').into(),
        })
    };
    let columns = read.query_map([table], of).unwrap();
    columns.map(Result::unwrap).collect()
}

/// The columns of a row, the first of which say which row it is.
type Row = Vec<(String, String)>;

fn key(row: &Row) -> Vec<&str> {
    let columns = match &row[0].1[..] {
        "chat" => 2,
        _ => 3,
    };
    row.iter()
        .take(columns)
        .map(|(_, value)| &value[..])
        .collect()
}

/// How many journals in the folder do not tell that their program ended.
fn open_journals(dir: PathBuf) -> usize {
    let within = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let open = within.map(|entry| match entry.path() {
        path if path.is_dir() => open_journals(path),
        path if path.ends_with("journal") => {
            let written = std::fs::read_to_string(path).unwrap_or_default();
            !written
                .lines()
                .last()
                .is_some_and(|line| line.starts_with("x ")) as usize
        }
        _ => 0,
    });
    open.sum()
}

/// A long text of one character, such as a message that fills a budget, becomes the character and its count.
fn with_counts(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let runs = chars.chunk_by(|a, b| a == b);
    runs.map(|run| match run.len() {
        1000.. => format!("<{} of {}>", run.len(), run[0]),
        _ => run.iter().collect(),
    })
    .collect()
}

/// The rows that are new, those that are gone, and of those that changed the columns that did.
fn changes(before: &[Row], after: &[Row]) -> Vec<String> {
    let mut changes = Vec::new();
    let said = |row: &[(String, String)]| {
        let columns = row.iter().map(|(name, value)| format!("{name}={value}"));
        columns.collect::<Vec<_>>().join(" | ")
    };
    for row in after {
        match before.iter().find(|old| key(old) == key(row)) {
            Some(old) if old == row => {}
            Some(old) => {
                let new = row.iter().filter(|column| !old.contains(column)).cloned();
                let names: Vec<&str> = row.iter().map(|(name, _)| &name[..]).collect();
                let cleared = old.iter().filter(|(name, _)| !names.contains(&&name[..]));
                let cleared = cleared.map(|(name, _)| (name.clone(), String::new()));
                let columns: Row = new.chain(cleared).collect();
                changes.push(format!("{}: {}", key(row).join(" "), said(&columns)));
            }
            None => changes.push(format!("new {}", said(row))),
        }
    }
    for old in before {
        if !after.iter().any(|row| key(row) == key(old)) {
            changes.push(format!("gone {}", key(old).join(" ")));
        }
    }
    changes
}

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap()
}

static NOTICE: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(model|mode|stop)/[0-9a-f]{16}\b"));
static DISCOVERY: LazyLock<Regex> =
    LazyLock::new(|| regex(r"attn-(model-discovery|acp-probe)-[0-9A-Za-z]+"));
/// The name of this machine can be a part of a word that an agent wrote: "oma" stands in "domain".
static MACHINE: LazyLock<Regex> = LazyLock::new(|| {
    let name = regex::escape(&attn_chats::chat::machine_name());
    regex(&format!(r"\b{name}\b"))
});
static HOST: LazyLock<Regex> = LazyLock::new(|| regex(r"\b[0-9a-f]{16}/<agent"));
static AGENT: LazyLock<Regex> = LazyLock::new(|| regex(r"\bchat-[0-9a-f]{8}\b"));
static OFFSET: LazyLock<Regex> = LazyLock::new(|| {
    regex(
        r"(?<before>(?<of>[a-z]+)?/?<agent(?<nth>[0-9]+)>/([a-z]+/)?)(?<offset>[0-9]+)\b(?<more>/[0-9]+)?",
    )
});
/// How a run that failed at a commit names the offset that it had read to.
static UNCOMMITTED: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b(?<before>commit journal to )(?<offset>[0-9]+)\b"));
static TOOK: LazyLock<Regex> = LazyLock::new(|| regex(r#"("ms":|startup\.left=)[0-9]+"#));
/// How each language words that a document is not what it should be.
static UNREAD: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"json: cannot unmarshal .*? of type [\]\[\w.*]+|invalid character .*? (looking for|after|in) [a-z :,]+",
        r"|unexpected end of JSON input|(invalid type: .*?|[A-Za-z` ]+) at line [0-9]+ column [0-9]+",
    ))
});
static FLOW: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(sign-(in|out)/)[0-9a-f]{16}\b"));
/// What a shell, macOS and the play put in the environment of a program.
const NOT_FROM_ATTN: [&str; 6] = [
    "_",
    "PWD",
    "SHLVL",
    "OLDPWD",
    "__CF_USER_TEXT_ENCODING",
    "ATTN_PLAY_PROGRAM",
];
const CHAT_RESTS: &str = "chat-rests";
const COMMITTING: [&str; 2] = ["chat-batch-committing", "stream-json-batch-committing"];
const CHAT_AGENT_ENDED: &str = "chat-agent-ended";
const CHAT_AGENT_END_HANDLED: &str = "chat-agent-end-handled";
const CHAT_MODE_PICK_COMMITTING: &str = "chat-mode-pick-committing";
static PLATFORM: LazyLock<Regex> = LazyLock::new(|| regex(r"\b(linux|darwin)-(amd64|arm64)\b"));
static PORT: LazyLock<Regex> = LazyLock::new(|| regex(r"\b127\.0\.0\.1:[0-9]{4,5}\b"));
static UUID: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b"));
static MILLIS: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b(1[789][0-9]{11}([0-9]{6})?|seed=[0-9]{5,})\b"));
static INSTANT: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b20[0-9]{2}-[0-9]{2}-[0-9]{2}T[0-9:.]+(Z|[+-][0-9:]+)"));
/// The length of the ids that claudesdk's requestID makes. One in 5,000 is shorter.
const REQUEST_ID: usize = 11;
static REQUEST: LazyLock<Regex> = LazyLock::new(|| regex(r#""request_id":"([^"]{6,})""#));

pub fn write(path: &Path, text: &str, mode: u32) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_program(path, text, mode);
}

/// Links `path` to one file that holds the script for every play on the machine and stays between runs. macOS checks each
/// new program before its first start, one at a time: up to 72 s while a landing starts its tests (2026-12-27). A script
/// that names a folder of one run does not belong here.
pub fn link_kept(path: &Path, script: &str) {
    let caches = match cfg!(target_os = "macos") {
        true => "Library/Caches",
        false => ".cache",
    };
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let programs = home.join(caches).join("attn/test-programs");
    let sum: String = Sha256::digest(script)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let kept = programs.join(sum).join(path.file_name().unwrap());
    if !kept.exists() {
        let folder = kept.parent().unwrap();
        std::fs::create_dir_all(folder).unwrap();
        let staging = tempfile::tempdir_in(folder).unwrap();
        let staged = staging.path().join("program");
        write_program(&staged, script, 0o555);
        std::fs::rename(staged, &kept).unwrap();
    }
    symlink(kept, path).unwrap();
}

/// The path of attn-pty-host, built from pty-host/ of this checkout.
fn pty_host() -> &'static str {
    static HOST: LazyLock<String> = LazyLock::new(|| {
        if let Ok(path) = std::env::var("ATTN_TEST_PTY_HOST") {
            return path;
        }
        let script = PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR")
                .unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
        )
        .join("../../scripts/lib/rust-build-store.sh");
        let mut build = std::process::Command::new("bash");
        build.arg(&script).args(["provide", "attn-pty-host"]);
        for (name, _) in std::env::vars().filter(|(name, _)| name.starts_with("CARGO_PKG_")) {
            build.env_remove(name);
        }
        let built = build.output().unwrap();
        let said = String::from_utf8_lossy(&built.stderr);
        assert!(built.status.success(), "build attn-pty-host: {said}");
        String::from_utf8(built.stdout).unwrap().trim().into()
    });
    &HOST
}

fn merge(into: &mut Value, new: &Value) {
    match (into, new) {
        (Value::Object(into), Value::Object(new)) => {
            for (key, value) in new {
                merge(into.entry(key).or_insert(Value::Null), value);
            }
        }
        (into, new) => *into = new.clone(),
    }
}

/// Go writes an empty list as null where it made none.
fn without_empties(value: Value) -> Value {
    match value {
        Value::Array(all) if all.is_empty() => Value::Null,
        Value::Array(all) => all.into_iter().map(without_empties).collect(),
        Value::Object(all) => {
            let all = all
                .into_iter()
                .map(|(key, value)| (key, without_empties(value)));
            Value::Object(all.filter(|(_, value)| !value.is_null()).collect())
        }
        value => value,
    }
}

fn serve(path: PathBuf, tells: UnboundedSender<Event>, daemons: UnboundedSender<OwnedWriteHalf>) {
    let listener = UnixListener::bind(path).unwrap();
    tokio::spawn(async move {
        let mut programs = 0;
        while let Ok((conn, _)) = listener.accept().await {
            let (reads, writes) = conn.into_split();
            let mut lines = BufReader::new(reads).lines();
            let Some(hello) = whole(&mut lines).await else {
                continue;
            };
            let tells = tells.clone();
            if hello.get("daemon").is_some() {
                let _ = daemons.send(writes);
                tokio::spawn(async move {
                    while let Some(said) = whole(&mut lines).await {
                        let _ = tells.send(Event::Daemon(said));
                    }
                    let _ = tells.send(Event::DaemonGone);
                });
                continue;
            }
            let id = programs;
            programs += 1;
            let _ = tells.send(Event::Started(id, hello, writes));
            tokio::spawn(async move {
                while let Some(line) = whole(&mut lines).await {
                    let _ = tells.send(Event::Program(id, line));
                }
                let _ = tells.send(Event::ProgramGone(id));
            });
        }
    });
}

/// The next line, and None at the end, which can cut a line when the process was killed.
async fn whole(lines: &mut Lines<BufReader<OwnedReadHalf>>) -> Option<Value> {
    let line = lines.next_line().await.ok()??;
    serde_json::from_str(&line).ok()
}

impl Stage {
    /// A chat of the harness that has not started.
    pub fn new(harness: &str, wants: Option<Vec<Step>>) -> Stage {
        // The journal holds the path of the root, and offsets in it are compared. macOS resolves /tmp to /private/tmp.
        let prefix = match std::fs::canonicalize("/tmp").unwrap() == Path::new("/tmp") {
            true => "play-of-attn",
            false => "play",
        };
        let dir = tempfile::Builder::new()
            .prefix(prefix)
            .tempdir_in("/tmp")
            .unwrap();
        let root = dir.path().canonicalize().unwrap();
        for made in ["home", "data", "work", "tmp"] {
            std::fs::create_dir(root.join(made)).unwrap();
        }
        let name = root.to_str().unwrap().to_string();
        program::install(&root);
        write(&root.join("attn/attn"), "#!/bin/sh\n", 0o755);
        let mut settings = json!({"chat_agents_enabled": "true", "your_name": "Ada"});
        for def in definitions() {
            if let Some(feature) = def.feature {
                settings[&*feature.key] = "true".into();
            }
        }
        let world = json!({
            "agent": harness,
            "dir": format!("{name}/work"),
            "state": "idle",
            "executable": format!("{name}/bin/agent"),
            "settings": settings,
            "secrets": {},
            "instructions": "You run inside attn.",
            "instructionsVersion": 1,
            "tools": true,
            "plugins": [],
            "loginEnv": ["PATH=/usr/bin:/bin", format!("HOME={name}/home"), "USER=ada", "TOKEN=plugin-secret"],
            "binaries": {},
            "rules": [],
            "botNotes": [],
            "refusesStart": "",
        });
        let (tells, events) = unbounded_channel();
        let (new_daemon, daemons) = unbounded_channel();
        let (new_clock, clocks) = unbounded_channel();
        serve(root.join("play.sock"), tells.clone(), new_daemon);
        let clock = UnixListener::bind(root.join("clock.sock")).unwrap();
        let from_clock = tells.clone();
        tokio::spawn(async move {
            let mut nth = 0;
            while let Ok((conn, _)) = clock.accept().await {
                nth += 1;
                let (reads, writes) = conn.into_split();
                let _ = new_clock.send((nth, writes));
                let mut lines = BufReader::new(reads).lines();
                let tells = from_clock.clone();
                tokio::spawn(async move {
                    while let Ok(Some(line)) = lines.next_line().await {
                        let _ = tells.send(Event::Clock(nth, line));
                    }
                });
            }
        });
        let pauses = UnixListener::bind(root.join("pause.sock")).unwrap();
        let from_pauses = tells.clone();
        tokio::spawn(async move {
            while let Ok((mut conn, _)) = pauses.accept().await {
                let mut line = String::new();
                let _ = BufReader::new(&mut conn).read_line(&mut line).await;
                let point = line.split(' ').next().unwrap_or_default().to_string();
                let _ = from_pauses.send(Event::Paused(point, conn));
            }
        });
        Stage {
            dir,
            root: name,
            harness: harness.into(),
            world,
            host: pty_host().into(),
            daemon: None,
            clock: None,
            nth_clock: 0,
            ticked: false,
            began: SystemTime::now(),
            moves: Vec::new(),
            events,
            daemons,
            clocks,
            programs: Vec::new(),
            installed: None,
            orders: 0,
            answers: HashMap::new(),
            waiting: None,
            gone: false,
            ends: 0,
            is_ending: false,
            patience: STUCK,
            left: None,
            is_attnx: harness == "attnx",
            has_short_id: false,
            log: Vec::new(),
            step: Step::default(),
            armed: HashMap::new(),
            armed_before: HashSet::new(),
            rows: Vec::new(),
            shifts: HashMap::new(),
            uncommitted: HashMap::new(),
            names: Names::default(),
            wants,
            steps: Vec::new(),
            restarts: false,
            callers_leave: false,
            unheard: None,
            dies_at: None,
            is_spared: false,
            sees_rests: false,
            passed_at: -1,
            is_passing: false,
            is_orderly: false,
            is_dying: false,
            paused: None,
            holds_ends: false,
            held_ends: Vec::new(),
            holds_steps: false,
            held_steps: Vec::new(),
            sees_mode_picks: false,
            holds_mode_picks: false,
            held_mode_picks: Vec::new(),
            env: Vec::new(),
            compares_places: false,
            replies: None,
        }
    }

    /// Has the daemon die in each step that gets there. The one started after it gets past.
    pub fn dies_at(&mut self, point: &'static str) {
        self.dies_at = Some(point);
    }

    /// Compares where the chat can go back to. The other plays were recorded without those places.
    pub fn with_places(&mut self) {
        self.compares_places = true;
    }

    /// Has the daemon stop in order in each step that gets there.
    pub fn stops_at(&mut self, point: &'static str) {
        self.dies_at(point);
        self.is_orderly = true;
    }

    /// The harness hosts of the play's daemons.
    fn hosts(&self) -> Hosts {
        let config = HostConfig {
            data_root: format!("{}/data", self.root),
            daemon_instance_id: daemon::INSTANCE.into(),
        };
        let starts_none = || Box::pin(async { Err("the play starts no host".into()) }) as _;
        Hosts::new(config, std::sync::Arc::new(starts_none), Life::new())
    }

    fn stop(&mut self) {
        let (child, _) = self.daemon.as_ref().unwrap();
        unsafe { libc::kill(child.id().unwrap() as i32, libc::SIGTERM) };
    }

    async fn lets_steps_go(&mut self) {
        self.holds_steps = false;
        for mut held in std::mem::take(&mut self.held_steps) {
            held.write_all(b"go\n").await.unwrap();
        }
    }

    async fn lets_mode_picks_go(&mut self) {
        self.holds_mode_picks = false;
        for mut held in std::mem::take(&mut self.held_mode_picks) {
            held.write_all(b"go\n").await.unwrap();
        }
    }

    pub fn change_world(&mut self, new: &Value) {
        merge(&mut self.world, new);
    }

    async fn spawn(&mut self) {
        let config = json!({
            "socket": format!("{}/play.sock", self.root),
            "data": format!("{}/data", self.root),
            "log": self.root,
            "host": self.host,
            "session": SESSION,
            "world": self.world,
            "callers_leave": self.callers_leave,
        });
        let path = format!("{}/daemon.json", self.root);
        std::fs::write(&path, config.to_string()).unwrap();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "daemon", "--nocapture"]);
        let errors = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(format!("{}/daemon.err", self.root));
        command
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap())
            .env("HOME", format!("{}/home", self.root))
            .env("TMPDIR", format!("{}/tmp", self.root))
            .env("USER", "ada")
            .env("ATTN_WRAPPER_PATH", format!("{}/attn/attn", self.root))
            .env("ATTN_PLAY", path)
            .env("ATTN_STEP_CLOCK_SOCK", format!("{}/clock.sock", self.root))
            .env("ATTN_ATTNX_LATEST_RELEASE", "http://127.0.0.1:1/attnx.json")
            .envs(std::env::vars().filter(|(name, _)| name == "LLVM_PROFILE_FILE"))
            .envs(self.env.iter().map(|(name, value)| (name, value)))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(errors.unwrap())
            .kill_on_drop(true);
        let points = [
            Some(CHAT_AGENT_ENDED),
            Some(CHAT_AGENT_END_HANDLED),
            self.sees_mode_picks.then_some(CHAT_MODE_PICK_COMMITTING),
            self.installed.as_ref().map(|_| LOGIN_ENV_ASKED),
            self.dies_at,
        ];
        let mut points: Vec<&str> = points.into_iter().flatten().collect();
        if self.dies_at.is_some() || self.restarts || self.sees_rests {
            points.push(CHAT_RESTS);
            points.extend(COMMITTING);
        }
        let points: Vec<String> = points.iter().map(|at| format!("{at}*")).collect();
        command.env("ATTN_PAUSE_AT", points.join(","));
        command.env("ATTN_PAUSE_SOCK", format!("{}/pause.sock", self.root));
        let mut child = command.spawn().unwrap();
        let (nth_clock, mut clock) = tokio::select! {
            clock = self.clocks.recv() => clock.unwrap(),
            ended = child.wait() => {
                let errors = std::fs::read_to_string(format!("{}/daemon.err", self.root));
                panic!("the daemon ended with {ended:?}: {}", errors.unwrap());
            }
        };
        self.moves.push((SystemTime::now(), TICK));
        let began = golang::rfc3339_nano(self.began);
        let steps = self.moves.iter().map(|(at, by)| {
            let by = i64::try_from(by.as_nanos()).unwrap();
            json!({"At": golang::rfc3339_nano(*at), "By": by})
        });
        let greeting = format!("stands {began} {}\n", Value::from_iter(steps));
        clock.write_all(greeting.as_bytes()).await.unwrap();
        self.waiting = None;
        self.gone = false;
        self.ends = 0;
        self.is_dying = false;
        self.paused = None;
        (self.passed_at, self.is_passing) = (-1, false);
        self.clock = Some(clock);
        self.nth_clock = nth_clock;
        self.armed.clear();
        let conn = self.daemons.recv().await.unwrap();
        self.daemon = Some((child, conn));
    }

    async fn kill(&mut self) {
        if let Some((mut child, _)) = self.daemon.take() {
            child.kill().await.unwrap();
            while !self.gone {
                let event = self.events.recv().await.unwrap();
                self.take(event).await;
            }
        }
    }

    /// Kills the daemon and starts the next one on what it left.
    async fn again(&mut self, state: Option<&str>) {
        self.kill().await;
        if let Some(state) = state {
            self.put_state(state);
        }
        self.spawn().await;
        let harness = self.harness.clone();
        self.tell(json!({"do": "start", "harness": harness})).await;
        self.tell(json!({"do": "recover", "harness": harness}))
            .await;
    }

    pub async fn start(&mut self) {
        self.again(None).await;
        self.settle("start".into()).await;
    }

    pub async fn restart(&mut self) {
        self.again(None).await;
        self.settle("restart".into()).await;
    }

    /// Restarts as after a newer attn, which kept a state of the program that this one does not know.
    pub async fn restart_with(&mut self, state: &str) {
        self.again(Some(state)).await;
        self.settle(format!("restart with {state}")).await;
    }

    async fn send(&mut self, mut order: Value) -> i64 {
        self.orders += 1;
        order["id"] = self.orders.into();
        let line = format!("{order}\n");
        if let Some((_, conn)) = &mut self.daemon {
            let _ = conn.write_all(line.as_bytes()).await;
        }
        self.orders
    }

    /// Gives an order and its answer, or None when the daemon died on it.
    async fn tell(&mut self, order: Value) -> Option<Value> {
        let id = self.send(order.clone()).await;
        self.answer_to(id, &order).await
    }

    async fn answer_to(&mut self, id: i64, order: &Value) -> Option<Value> {
        loop {
            if let Some(answer) = self.answers.remove(&id) {
                return Some(answer);
            }
            if self.gone {
                return None;
            }
            match tokio::time::timeout(self.patience, self.events.recv()).await {
                Ok(event) => {
                    self.take(event.unwrap()).await;
                }
                Err(_) => return Some(json!({"err": format!("nothing answered {order}")})),
            }
        }
    }

    /// Waits until the daemon waits for the time by this name, for the order that began last.
    async fn arms(&mut self, timer: &str) {
        while !self
            .armed
            .iter()
            .any(|(id, armed)| armed.starts_with(timer) && !self.armed_before.contains(id))
        {
            let event = tokio::time::timeout(self.patience, self.events.recv()).await;
            let Ok(event) = event else { return };
            self.take(event.unwrap()).await;
        }
    }

    /// Notes what happened, and says whether the daemon died. A switch can be told of twice in a step, by the person's order
    /// and by the end of the program, in either language.
    async fn take(&mut self, event: Event) -> bool {
        match event {
            Event::Daemon(said) => {
                if let Some(id) = said["answer"].as_i64() {
                    self.waiting.take_if(|waiting| *waiting == id);
                    self.answers.insert(id, said);
                } else if said["stopping"] == true {
                    if let Some(mut paused) = self.paused.take() {
                        let _ = paused.write_all(b"go\n").await;
                    }
                } else if let Some(line) = said["log"].as_str() {
                    self.log.push(line.into());
                } else {
                    let text = without_empties(said["said"].clone()).to_string();
                    match said["said"][0].as_str() {
                        Some("keep") => self.keep(&said["said"]),
                        Some("left") => {
                            self.left = said["said"][2]["harness"].as_str().map(Into::into);
                            if self.step.said.contains(&text) {
                                return false;
                            }
                        }
                        _ => {}
                    }
                    self.step.said.push(text);
                }
            }
            Event::DaemonGone => {
                self.log.push("the daemon ended".into());
                self.gone = true;
                return true;
            }
            Event::Started(id, hello, says) => {
                assert_eq!(id, self.programs.len());
                let mut env: Vec<&str> = hello["env"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .collect();
                self.programs.push(Program {
                    digits: hello["program"].to_string().len() as i64,
                    host: hello["host"].as_i64().unwrap() as i32,
                    says,
                    reads: Vec::new(),
                    seen: 0,
                    alive: true,
                    eof: false,
                    is_asked: !env
                        .iter()
                        .any(|entry| entry.starts_with("ATTN_TERMINAL_ID=")),
                });
                env.retain(|entry| {
                    let name = entry.split('=').next().unwrap();
                    !name.starts_with("ATTN_PAUSE_") && !NOT_FROM_ATTN.contains(&name)
                });
                env.sort_unstable();
                self.step.read.push(format!(
                    "start {} in {} with {}",
                    hello["argv"],
                    hello["cwd"],
                    env.join(" ")
                ));
            }
            Event::Program(id, line) => {
                let program = &mut self.programs[id];
                if let Some(read) = line["read"].as_str() {
                    let asked = REQUEST
                        .captures(read)
                        .filter(|_| read.contains("control_request"));
                    self.has_short_id |= asked.is_some_and(|id| id[1].len() < REQUEST_ID);
                    program.reads.push(read.into());
                    self.step.read.push(read.into());
                    let replies = self.replies.or(program.is_asked.then_some(accounts::ready));
                    let answer =
                        replies.and_then(|replies| replies(&serde_json::from_str(read).ok()?));
                    if let Some(answer) = answer {
                        let lines = answer.as_array().cloned().unwrap_or_else(|| vec![answer]);
                        let lines: String = lines.iter().map(|line| format!("{line}\n")).collect();
                        let says = format!("{}\n", json!({"write": lines}));
                        let _ = program.says.write_all(says.as_bytes()).await;
                    }
                } else {
                    program.eof = true;
                    self.is_ending = true;
                    let _ = program.says.write_all(b"{\"exit\":0}\n").await;
                }
            }
            Event::ProgramGone(id) => {
                self.programs[id].alive = false;
                self.is_ending = true;
                self.step.read.push("ended".into());
            }
            Event::Clock(nth, _) if nth != self.nth_clock => {}
            Event::Clock(_, line) => match line.split(' ').collect::<Vec<_>>()[..] {
                ["armed", _, UNUSED_SESSION_TIMER, _] => {}
                ["armed", id, name, after] => {
                    self.armed
                        .insert(id.into(), format!("{name} {}", rounded(after)));
                }
                ["advanced", "1ms"] => self.ticked = true,
                ["disarmed", id] => {
                    self.armed.remove(id);
                }
                _ => {}
            },
            Event::Paused(point, mut conn) => {
                if let Some(installed) = &mut self.installed
                    && point == LOGIN_ENV_ASKED
                {
                    installed.start_when_new().await;
                    let _ = conn.write_all(b"go\n").await;
                    return false;
                }
                if self.holds_ends && point == CHAT_AGENT_ENDED {
                    self.ends += 1;
                    self.is_passing = false;
                    self.held_ends.push(conn);
                    return false;
                }
                match &point[..] {
                    CHAT_AGENT_ENDED => {
                        self.ends += 1;
                        self.is_passing = false;
                    }
                    CHAT_AGENT_END_HANDLED => self.ends = self.ends.saturating_sub(1),
                    CHAT_RESTS => self.is_passing = false,
                    pass if COMMITTING.contains(&pass) => {
                        (self.passed_at, self.is_passing) = (self.position(), true);
                    }
                    _ => {}
                }
                if self.holds_steps && COMMITTING.contains(&&point[..]) {
                    self.held_steps.push(conn);
                    return false;
                }
                if self.holds_mode_picks && point == CHAT_MODE_PICK_COMMITTING {
                    self.held_mode_picks.push(conn);
                    return false;
                }
                let is_there = self.dies_at == Some(&point[..]) && !self.is_spared;
                if !is_there || !self.step.died.is_empty() {
                    let _ = conn.write_all(b"go\n").await;
                    return false;
                }
                let want = self.wants.as_ref().map(|wants| {
                    let step = wants.get(self.steps.len());
                    step.and_then(|step| step.died.first())
                        .copied()
                        .unwrap_or_default()
                });
                match want {
                    Some(want) => Box::pin(self.told(want)).await,
                    None => self.quiet().await,
                }
                self.step
                    .died
                    .push((self.step.read.len(), self.step.said.len()));
                self.is_dying = true;
                if self.is_orderly {
                    self.paused = Some(conn);
                    self.stop();
                } else {
                    let (child, _) = self.daemon.as_mut().unwrap();
                    child.start_kill().unwrap();
                    self.paused = Some(conn);
                }
            }
        }
        false
    }

    fn keep(&mut self, said: &Value) {
        let rules = self.world["rules"].as_array_mut().unwrap();
        for pattern in said[4].as_array().unwrap() {
            let id = format!("rule-{}", rules.len());
            rules.push(json!({"id": id, "made_at": "", "made_in": said[1], "pattern": pattern, "scope": said[2], "tool": said[3]}));
        }
    }

    fn lull(&self) -> Duration {
        match self.is_ending {
            true => ENDING,
            false => QUIET,
        }
    }

    /// Waits until nothing has happened for a while. Only a play that prints new values does so.
    async fn quiet(&mut self) {
        while let Ok(event) = tokio::time::timeout(self.lull(), self.events.recv()).await {
            let event = event.unwrap();
            if Box::pin(self.take(event)).await {
                return;
            }
        }
    }

    /// The journal names the process of its program, so an offset in it depends on how long that id is.
    fn shift(&self, agent: usize) -> i64 {
        let program = agent.checked_sub(1).and_then(|n| self.agents().nth(n));
        program.map_or(0, |program| 7 - program.digits)
    }

    /// Gives each stored offset as it is when a process id has seven digits. Two offsets compare only then, because the ids
    /// of two programs in a play can differ in length.
    fn align_offsets(&mut self, rows: &mut [Row]) {
        let newest = self.shift(self.agents().count());
        for row in rows {
            let Some((_, journal)) = row.iter().find(|(name, _)| name == "journal_host") else {
                continue;
            };
            let shift = *self.shifts.entry(journal.clone()).or_insert(newest);
            if let Some((_, offset)) = row.iter_mut().find(|(name, _)| name == "journal_offset") {
                *offset = (offset.parse::<i64>().unwrap() + shift).to_string();
            }
        }
    }

    /// Waits until the program has read and the daemon has said this much.
    async fn told(&mut self, (read, said): (usize, usize)) {
        while self.step.read.len() < read || self.step.said.len() < said {
            match tokio::time::timeout(self.patience, self.events.recv()).await {
                Ok(event) => self.take(event.unwrap()).await,
                Err(_) => return,
            };
        }
    }

    async fn at(&mut self) -> Option<(i64, i64, i64)> {
        let at = self.tell(json!({"do": "at"})).await?;
        let of = |i: usize| at["gives"][i].as_i64().unwrap_or(-1);
        let offset = match of(1) {
            named @ 1.. => {
                let known = at["gives"][3].as_str().and_then(|of| self.shifts.get(of));
                let newest = || self.shift(self.agents().count());
                named + known.copied().unwrap_or_else(newest)
            }
            none => none,
        };
        Some((of(0), offset, of(2)))
    }

    /// Waits until the step has come as far as it did when its values were printed. False when the daemon died.
    async fn caught_up(&mut self, want: &Step) -> bool {
        let asked = tokio::time::Instant::now();
        loop {
            let Some((position, offset, _)) = self.at().await else {
                return false;
            };
            let step = &self.step;
            let is_there = position == want.at.0
                && offset == want.at.1
                && step.read.len() >= want.read.len()
                && step.said.len() >= want.said.len()
                && step.died.len() >= want.died.len()
                && self.timers() == want.timers;
            if is_there {
                if self.is_dying {
                    while !self.gone {
                        let event = self.events.recv().await.unwrap();
                        self.take(event).await;
                    }
                    return false;
                }
                if !self.comes_to_rest(position).await {
                    return false;
                }
                if !self.ends_handled().await {
                    return false;
                }
                self.step.timers.clone_from(&want.timers);
                return true;
            }
            let is_removed = want.at.0 == 0 && position > 0;
            if is_removed && asked.elapsed() < self.patience {
                continue;
            }
            if self.waiting.is_none() && position >= 0 {
                let wait = json!({"do": "wait", "position": position, "later": true});
                self.waiting = Some(self.send(wait).await);
            }
            match tokio::time::timeout(self.patience, self.events.recv()).await {
                Ok(event) => {
                    if self.take(event.unwrap()).await {
                        return false;
                    }
                }
                Err(_) => {
                    self.step.timers = self.timers();
                    self.step.err += " (it never came as far as Go)";
                    self.patience = QUIET;
                    return true;
                }
            }
        }
    }

    /// Waits for the chat to rest in a play that ends daemons, whose next one can take longer to go on than the play is
    /// quiet. False when the daemon died.
    async fn comes_to_rest(&mut self, position: i64) -> bool {
        let ends_daemons = self.dies_at.is_some() || self.restarts;
        !ends_daemons || self.rests(position).await
    }

    /// Waits until the chat's loop has nothing left to do. After each batch it makes one more pass, which gets to the points
    /// at which a play kills the daemon as well. The pass that keeps the end of the agent gets to such a point after its rows
    /// show. False when the daemon died.
    async fn rests(&mut self, position: i64) -> bool {
        if self.gone {
            return false;
        }
        while self.is_passing
            || self.ends > 0
            || (!self.has_agent() && self.has_open_journal())
            || (self.has_agent() && self.passed_at < position)
        {
            match tokio::time::timeout(self.patience, self.events.recv()).await {
                Ok(event) => {
                    if self.take(event.unwrap()).await {
                        return false;
                    }
                }
                Err(_) => {
                    self.step.err += " (its chat never came to rest)";
                    self.patience = QUIET;
                    return true;
                }
            }
        }
        true
    }

    /// Waits until the daemon has done all it does when a program ends. Its rows go before that, in either language. False
    /// when the daemon died.
    async fn ends_handled(&mut self) -> bool {
        while self.ends > 0 {
            match tokio::time::timeout(self.patience, self.events.recv()).await {
                Ok(event) => {
                    if self.take(event.unwrap()).await {
                        return false;
                    }
                }
                Err(_) => {
                    self.step.err += " (it never handled an end)";
                    return true;
                }
            }
        }
        true
    }

    /// Waits until the host has written down the end of each program that ended. Else the next daemon reads of it at once
    /// or a little later, in either language.
    async fn ends_written(&self) {
        let alive = self.agents().filter(|program| program.alive).count();
        let asked = tokio::time::Instant::now();
        while open_journals(format!("{}/data", self.root).into()) > alive
            && asked.elapsed() < self.patience
        {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    /// For new values, waits until the chat has read what the program wrote. Some lines change nothing, so this gives up.
    /// False when the daemon died.
    async fn reads(&mut self) -> bool {
        let before = self.steps.last().map(|step| step.at);
        let asked = tokio::time::Instant::now();
        while asked.elapsed() < UNREAD_FOR {
            let Some((position, offset, _)) = self.at().await else {
                return false;
            };
            if Some((position, offset)) != before {
                break;
            }
            self.quiet().await;
        }
        true
    }

    async fn settle(&mut self, did: String) {
        let want = self
            .wants
            .as_ref()
            .map(|wants| wants.get(self.steps.len()).cloned());
        loop {
            let lives = match &want {
                Some(want) => self.caught_up(&want.clone().unwrap_or_default()).await,
                None => loop {
                    if did.starts_with("write ") && !self.reads().await {
                        break false;
                    }
                    let Some(before) = self.at().await else {
                        break false;
                    };
                    if !self.comes_to_rest(before.0).await {
                        break false;
                    }
                    self.quiet().await;
                    if self.at().await == Some(before) {
                        self.step.timers = self.timers();
                        break true;
                    }
                },
            };
            if lives {
                break;
            }
            if !self.is_dying {
                let errors = std::fs::read_to_string(format!("{}/daemon.err", self.root));
                panic!("the daemon ended by itself: {}", errors.unwrap());
            }
            self.daemon = None;
            self.ends_written().await;
            self.spawn().await;
            let harness = self.harness.clone();
            self.step.said.push("the daemon died".into());
            self.tell(json!({"do": "start", "harness": harness})).await;
            self.tell(json!({"do": "recover", "harness": harness}))
                .await;
        }
        let at = self.at().await.unwrap_or_default();
        let mut rows = self.dump();
        self.align_offsets(&mut rows);
        let mut changed = changes(&self.rows, &rows);
        self.rows = rows;
        self.is_ending = false;
        let mut step = std::mem::take(&mut self.step);
        step.did = self.masked(&did).chars().take(160).collect();
        if !step.died.is_empty() && !self.is_orderly {
            (step.gives, step.err) = Default::default();
        }
        step.at = (at.0, at.1);

        for of in [&mut step.read, &mut step.said, &mut changed] {
            for text in of.iter_mut() {
                *text = self.masked(text);
            }
        }
        step.rows = changed;
        step.err = self.masked(&step.err);
        step.gives = self.masked(&step.gives);
        if let Some(want) = self.unheard.take() {
            step.gives = want.gives;
            step.err.insert_str(0, &want.err);
        }
        if std::env::var("ATTN_PLAY_KEEPS").is_ok() {
            eprintln!("{} {} {did}", self.root, self.steps.len());
        }
        self.steps.push(step);
        self.tick().await;
    }

    /// The host stamps a line with the millisecond that it falls in, so the one of the tick is over before the next line.
    async fn tick(&mut self) {
        self.pass(TICK).await;
        while !self.ticked && !self.gone {
            let event = self.events.recv().await.unwrap();
            self.take(event).await;
        }
        self.ticked = false;
        tokio::time::sleep(TICK).await;
    }

    fn timers(&self) -> Vec<String> {
        let mut timers: Vec<String> = self.armed.values().cloned().collect();
        timers.sort();
        timers
    }

    fn masked(&mut self, text: &str) -> String {
        let mut text = MACHINE.replace_all(text, "<machine>").into_owned();
        text = PLATFORM.replace_all(&text, "<platform>").into_owned();
        text = text.replace(&self.root, "<root>");
        let slug = self.root.replace('/', "-");
        text = text.replace(&slug, "<root-slug>");
        for asked in REQUEST.captures_iter(&text) {
            let id = &asked[1];
            if !id.starts_with('<') && UUID.find(id).is_none() {
                self.names.of("request", id);
            }
        }
        for (pattern, kind) in [(&*AGENT, "agent"), (&*UUID, "uuid")] {
            let names = &mut self.names;
            text = pattern
                .replace_all(&text, |found: &regex::Captures<'_>| {
                    names.of(kind, &found[0])
                })
                .into_owned();
        }
        for (literal, name) in &self.names.of {
            if name.starts_with("<request") {
                text = text.replace(literal, name);
            }
        }
        for found in NOTICE.find_iter(&text.clone()) {
            let name = self.names.of("notice", found.as_str());
            text = text.replace(found.as_str(), &name);
        }
        text = DISCOVERY.replace_all(&text, "attn-$1").into_owned();
        text = HOST.replace_all(&text, "<host>/<agent").into_owned();
        text = OFFSET
            .replace_all(&text, |found: &regex::Captures<'_>| {
                let offset: i64 = found["offset"].parse().unwrap();
                let of = found.name("of").map_or("", |of| of.as_str());
                let more = found.name("more").map_or("", |more| more.as_str());
                let names_offset = match self.is_attnx {
                    true => ["cmds", "own", "problem", "retry"].contains(&of),
                    false => match of {
                        "c" | "mode" | "refused" => false,
                        "m" => true,
                        _ => more.is_empty(),
                    },
                };
                let shift = match names_offset {
                    true => self.shift(found["nth"].parse().unwrap()),
                    false => 0,
                };
                format!("{}{}{more}", &found["before"], offset + shift)
            })
            .into_owned();
        let newest = self.shift(self.agents().count());
        let uncommitted = &mut self.uncommitted;
        text = UNCOMMITTED
            .replace_all(&text, |found: &regex::Captures<'_>| {
                let offset: i64 = found["offset"].parse().unwrap();
                let shift = *uncommitted.entry(offset).or_insert(newest);
                format!("{}{}", &found["before"], offset + shift)
            })
            .into_owned();
        text = UNREAD.replace_all(&text, "<unread>").into_owned();
        text = FLOW.replace_all(&text, "$1<flow>").into_owned();
        text = PORT.replace_all(&text, "127.0.0.1:<port>").into_owned();
        text = TOOK.replace_all(&text, "$1<took>").into_owned();
        text = MILLIS
            .replace_all(&text, |found: &regex::Captures<'_>| self.time(&found[0]))
            .into_owned();
        with_counts(&INSTANT.replace_all(&text, |found: &regex::Captures<'_>| {
            match found[1].starts_with('Z') {
                true => "<time>".to_string(),
                false => "<local time>".to_string(),
            }
        }))
    }

    /// An instant that is past differs in each run. Of one to come, such as the end of a cache, the play knows how far it
    /// is.
    fn time(&self, stored: &str) -> String {
        let moved: Duration = self.moves.iter().map(|(_, by)| by).sum();
        let now = self.began.duration_since(UNIX_EPOCH).unwrap() + moved;
        let after = match stored.parse::<u128>() {
            Ok(millis) if stored.len() == 13 => millis.saturating_sub(now.as_millis()),
            Ok(nanos) => nanos.saturating_sub(now.as_nanos()) / 1_000_000,
            Err(_) => 0,
        };
        let far = match after / 60_000 {
            0..2 => return "<time>".into(),
            2..30 => "minutes",
            30..600 => "an hour",
            _ => "long",
        };
        format!("<time after {far}>")
    }

    /// What the daemon stored of the chat, as a chat log. None before it stored anything.
    fn stored(&self) -> Option<Connection> {
        let path = PathBuf::from(format!("{}/copy-of-sessions.db", self.root));
        if !log_of_sessions(Path::new(&self.root), &path) {
            return None;
        }
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
        db.busy_timeout(STUCK).unwrap();
        Some(db)
    }

    /// Runs SQL on the session of the chat.
    fn on_store(&self, sql: &str) {
        let db = Connection::open(format!("{}/chat-sessions/{SESSION}.db", self.root)).unwrap();
        db.busy_timeout(STUCK).unwrap();
        db.execute_batch(sql).unwrap();
    }

    fn put_state(&self, state: &str) {
        let quoted = |text: &str| format!("'{}'", text.replace('\'', "''"));
        let kept = json!({"kept": state}).to_string();
        let of = "document = (SELECT id FROM documents WHERE kind = 'chat.mapper')";
        let sql = format!(
            "DELETE FROM document_contents WHERE {of} AND is_base = 0;
             UPDATE document_contents SET content = {} WHERE {of}",
            quoted(&kept)
        );
        self.on_store(&sql);
    }

    /// What the daemon stored. Where a chat can go back to is session_mark and the newest message in the state of a Claude
    /// chat.
    fn dump(&self) -> Vec<Row> {
        let Some(db) = self.stored() else {
            return Vec::new();
        };
        let mut tables = db
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT IN ('schema_migrations', 'sqlite_sequence') ORDER BY name")
            .unwrap();
        let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap();
        let mut all = Vec::new();
        for table in tables.map(Result::unwrap) {
            if table == "session_mark" && !self.compares_places {
                continue;
            }
            let mut read = db
                .prepare(&format!("SELECT * FROM {table} ORDER BY 1, 2"))
                .unwrap();
            let columns = columns(&db, &table);
            let mut rows = read.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let mut line = vec![("table".to_string(), table.clone())];
                for (i, column) in columns.iter().enumerate() {
                    let stored = row.get_ref(i).unwrap();
                    let (kind, value) = match stored {
                        ValueRef::Null => (&column.kind[..], "NULL".into()),
                        ValueRef::Integer(value) => ("INTEGER", value.to_string()),
                        ValueRef::Real(value) => ("REAL", value.to_string()),
                        ValueRef::Text(text) => ("TEXT", String::from_utf8_lossy(text).into()),
                        ValueRef::Blob(blob) => ("BLOB", String::from_utf8_lossy(blob).into()),
                    };
                    if value == column.default {
                        continue;
                    }
                    let name = match kind == column.kind {
                        true => column.name.clone(),
                        false => format!("{} as {kind}", column.name),
                    };
                    spread(&name, value, &mut line);
                }
                line.retain(|(name, _)| self.compares_places || name != "journal_state.newest");
                all.push(line);
            }
        }
        all
    }

    async fn stepped(&mut self, did: String) {
        self.settle(did).await;
        if self.restarts {
            Box::pin(self.restart()).await;
        }
    }

    /// Gives the daemon an order, and what it answered.
    pub async fn order(&mut self, order: Value) -> Value {
        let did = order.to_string();
        let mut order = order;
        if order.get("harness").is_none() {
            order["harness"] = self.harness.clone().into();
        }
        self.is_ending = ["end", "leave", "launch"].contains(&order["do"].as_str().unwrap());
        let id = self.send(order.clone()).await;
        self.answered(did, id, &order).await
    }

    /// Gives an order whose answer the play waits for later.
    async fn begin(&mut self, mut order: Value) -> i64 {
        order["harness"] = self.harness.clone().into();
        order["later"] = true.into();
        self.armed_before = self.armed.keys().cloned().collect();
        self.send(order).await
    }

    /// Keeps the answer until the play asks for it.
    async fn hears(&mut self, id: i64) {
        if let Some(answer) = self.answer_to(id, &id.into()).await {
            self.answers.insert(id, answer);
        }
    }

    async fn ended(&mut self, did: &str, id: i64) -> Value {
        self.answered(did.into(), id, &did.into()).await
    }

    async fn answered(&mut self, did: String, id: i64, order: &Value) -> Value {
        let died = || json!({"err": "the daemon died"});
        let answer = self.answer_to(id, order).await.unwrap_or_else(died);
        let gives = without_empties(answer["gives"].clone());
        if !gives.is_null() {
            self.step.gives = gives.to_string();
        }
        self.step.err = answer["err"].as_str().unwrap_or_default().into();
        self.unheard = match answer["left"] == true {
            true => self
                .wants
                .as_ref()
                .and_then(|wants| wants.get(self.steps.len()).cloned()),
            false => None,
        };
        let gives = match &self.unheard {
            Some(want) => serde_json::from_str(&want.gives).unwrap_or_default(),
            None => gives,
        };
        self.stepped(did).await;
        gives
    }

    /// Changes what the daemon's other parts answer.
    pub async fn put(&mut self, new: Value) {
        self.tell_world(&new).await;
        self.stepped(format!("put {new}")).await;
    }

    /// After each batch the chat of a running program compares once more what it should run with. The world changes after
    /// that, so that no step sees the change before the order that brings it.
    async fn tell_world(&mut self, new: &Value) {
        self.change_world(new);
        let (world, running) = (self.world.clone(), self.runs());
        let harness = self.harness.clone();
        self.tell(json!({"do": "put", "world": world, "running": running, "harness": harness}))
            .await;
    }

    pub async fn set(&mut self, key: &str, value: &str) {
        self.tell_world(&json!({"settings": {key: value}})).await;
        self.order(json!({"do": "setting", "key": key})).await;
    }

    /// Opens the chat on the harness that it left for, as the daemon does.
    pub async fn follow(&mut self) {
        if let Some(to) = self.left.take() {
            self.harness.clone_from(&to);
            self.put(json!({"agent": to})).await;
            self.order(json!({"do": "launch", "reason": "start"})).await;
        }
    }

    fn running(&mut self) -> Option<&mut Program> {
        self.programs
            .last_mut()
            .filter(|program| program.alive && !program.eof)
    }

    /// The programs that ran the chat, without those that attn started only to ask something of them.
    fn agents(&self) -> impl DoubleEndedIterator<Item = &Program> {
        self.programs.iter().filter(|program| !program.is_asked)
    }

    fn has_agent(&self) -> bool {
        let agent = self.agents().next_back();
        agent.is_some_and(|agent| agent.alive && !agent.eof)
    }

    pub fn runs(&self) -> bool {
        self.programs
            .last()
            .is_some_and(|program| program.alive && !program.eof)
    }

    pub fn started(&self) -> usize {
        self.programs.len()
    }

    /// Each line that the newest program read and no call has given yet.
    pub fn new_reads(&mut self) -> Vec<Value> {
        let Some(program) = self.programs.last_mut() else {
            return Vec::new();
        };
        let new = program.reads[program.seen..].iter();
        let new = new
            .map(|line| serde_json::from_str(line).unwrap_or_default())
            .collect();
        program.seen = program.reads.len();
        new
    }

    /// Has the program write the line.
    pub async fn write(&mut self, line: &str) {
        self.write_raw(&format!("{line}\n")).await;
    }

    pub async fn write_raw(&mut self, text: &str) {
        let said = format!("{}\n", json!({"write": text}));
        if let Some(program) = self.running() {
            let _ = program.says.write_all(said.as_bytes()).await;
        }
        self.stepped(format!("write {}", text.trim_end())).await;
    }

    pub async fn exit(&mut self, code: i32, stderr: &str) {
        self.is_ending = true;
        let said = format!("{}\n{}\n", json!({"stderr": stderr}), json!({"exit": code}));
        if let Some(program) = self.running() {
            let _ = program.says.write_all(said.as_bytes()).await;
        }
        self.stepped(format!("exit {code} {stderr}")).await;
    }

    pub async fn advance(&mut self, by: Duration) {
        self.pass(by).await;
        self.stepped(format!("advance {}s", by.as_secs())).await;
    }

    /// Moves the clock while an order waits for that.
    async fn pass(&mut self, by: Duration) {
        self.moves.push((SystemTime::now(), by));
        let line = format!("advance {}ms\n", by.as_millis());
        self.clock
            .as_mut()
            .unwrap()
            .write_all(line.as_bytes())
            .await
            .unwrap();
    }

    fn has_open_journal(&self) -> bool {
        let Some(db) = self.stored() else {
            return false;
        };
        db.query_row(
            "SELECT journal_host != '' AND journal_host != journal_ended FROM chat",
            [],
            |row| row.get(0),
        )
        .unwrap_or(false)
    }

    fn position(&self) -> i64 {
        let db = self.stored().unwrap();
        db.query_row("SELECT position FROM chat", [], |row| row.get(0))
            .unwrap()
    }

    /// The calls that wait for the person, in the order of the log.
    pub fn cards(&self) -> Vec<String> {
        let db = self.stored().unwrap();
        let mut read = db
            .prepare("SELECT id, data FROM entry ORDER BY seq")
            .unwrap();
        let rows = read
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap();
        let waiting = rows.map(Result::unwrap).filter(|(_, data)| {
            let data: Value = serde_json::from_str(data).unwrap_or_default();
            data["approval"]["state"] == "waiting"
        });
        waiting.map(|(id, _)| id).collect()
    }

    pub fn db(&self) -> Connection {
        self.stored().unwrap()
    }

    /// The newest entry of that kind in the chat log.
    pub fn newest(&self, kind: &str) -> Value {
        let newest =
            "SELECT CAST(data AS TEXT) FROM entry WHERE kind = ? ORDER BY seq DESC LIMIT 1";
        let data: String = (self.db())
            .query_row(newest, [kind], |row| row.get(0))
            .unwrap();
        serde_json::from_str(&data).unwrap()
    }

    /// Ends the daemon, the hosts and their programs, and gives the steps.
    pub async fn end(mut self) -> Vec<Step> {
        self.dies_at = None;
        self.settle("nothing more".into()).await;
        self.tell(json!({"do": "reap"})).await;
        if let Some((mut child, _)) = self.daemon.take() {
            child.kill().await.unwrap();
        }
        let errors = std::fs::read_to_string(format!("{}/daemon.err", self.root)).unwrap();
        if std::env::var("ATTN_PLAY_KEEPS").is_ok() {
            eprintln!(
                "{} {}\n{}",
                self.harness,
                self.dir.path().display(),
                self.log.join("\n")
            );
            eprintln!("{errors}");
        }
        assert!(
            !errors.contains("panicked at"),
            "the daemon panicked: {errors}"
        );
        std::mem::take(&mut self.steps)
    }
}

/// A play that fails leaves no host behind. The host of a program that still runs is alive.
impl Drop for Stage {
    fn drop(&mut self) {
        let programs = self.programs.iter().enumerate();
        let alive = programs.filter(|(_, program)| program.alive);
        let mut hosts: HashMap<usize, i32> =
            alive.map(|(id, program)| (id, program.host)).collect();
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Started(id, hello, _) => {
                    hosts.insert(id, hello["host"].as_i64().unwrap() as i32);
                }
                Event::ProgramGone(id) => {
                    hosts.remove(&id);
                }
                _ => {}
            }
        }
        for host in hosts.into_values() {
            unsafe { libc::kill(host, libc::SIGTERM) };
        }
    }
}
