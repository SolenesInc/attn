//! Replays recorded calls on the crate's store, and answers in the shape of the recorded answers.
#![expect(
    clippy::disallowed_methods,
    reason = "test replay exercises filesystem and runtime primitives directly"
)]
#![expect(
    dead_code,
    reason = "shared store replay module includes helpers used only by some test targets"
)]

mod activity;
mod asks;
mod automations;
mod bus;
mod crew;
mod delegations;
mod documents;
mod files;
mod ledger;
mod live_docs;
mod machines;
mod notifications;
mod profile_features;
mod profiles;
mod sessions;
mod succession;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::files::here;
use attn_rt::{CancelCtx, clock, db, golang};
use attn_store::{Fence, Opened, Options, Result, Store, TerminalBinding, TurnStamps};
use parking_lot::Mutex;
use rusqlite::Connection;
use rusqlite::types::ValueRef;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

/// What the hooks heard.
type Heard = Arc<Mutex<Vec<Value>>>;
pub type Rows = BTreeMap<String, Vec<Value>>;

const FILES: [&str; 3] = ["home", "machine", "mirror"];

fn path(dir: &Path, file: &str) -> PathBuf {
    dir.join(format!("{file}.db"))
}

fn exists(path: &Path) -> bool {
    here(|fs| fs.metadata(path).is_ok())
}

fn home_setting(key: &str) -> std::result::Result<bool, String> {
    use attn_foundation::setting::{Class, class_of};
    Ok(class_of(key) == Class::Home)
}

fn connect(path: &Path) -> Connection {
    here(|fs| db::connect(fs, path, home_setting)).unwrap()
}

pub fn execute(path: &Path, statements: &[String]) {
    let conn = connect(path);
    for statement in statements {
        conn.execute_batch(statement)
            .unwrap_or_else(|err| panic!("{statement}: {err}"));
    }
}

const SCHEMA_IMAGE: &[u8] = include_bytes!("../../../../internal/store/schema.sqlite.gz");
/// The scenes of each group of files. The first also has the statements that make a machine.db and a mirror.db.
pub const VALUES: [&str; 17] = [
    include_str!("../../testdata/store.json"),
    include_str!("../../testdata/store_bus.json"),
    include_str!("../../testdata/store_activity.json"),
    include_str!("../../testdata/store_asks.json"),
    include_str!("../../testdata/store_automations.json"),
    include_str!("../../testdata/store_crew.json"),
    include_str!("../../testdata/store_delegations.json"),
    include_str!("../../testdata/store_machines.json"),
    include_str!("../../testdata/store_documents.json"),
    include_str!("../../testdata/store_live_docs.json"),
    include_str!("../../testdata/store_files.json"),
    include_str!("../../testdata/store_sessions.json"),
    include_str!("../../testdata/store_profiles.json"),
    include_str!("../../testdata/store_notifications.json"),
    include_str!("../../testdata/store_ledger.json"),
    include_str!("../../testdata/store_succession.json"),
    include_str!("../../testdata/store_profile_features.json"),
];

#[derive(serde::Deserialize)]
struct Statements {
    machine: Vec<String>,
    mirror: Vec<String>,
}

#[derive(serde::Deserialize)]
pub struct Seed {
    pub file: String,
    pub sql: String,
}

/// A home and a machine as Go makes them. The answer are the statements that make an empty mirror.db.
pub fn new_folder(dir: &Path, seeds: &[Seed]) -> Vec<String> {
    static NEW: LazyLock<(Vec<u8>, Statements)> = LazyLock::new(|| {
        let mut home = Vec::new();
        let mut image = flate2::read::GzDecoder::new(SCHEMA_IMAGE);
        std::io::Read::read_to_end(&mut image, &mut home).unwrap();
        (home, serde_json::from_str(VALUES[0]).unwrap())
    });
    let (home, statements) = &*NEW;
    here(|fs| fs.write(path(dir, "home"), home, 0o600)).unwrap();
    execute(&path(dir, "machine"), &statements.machine);
    for seed in seeds {
        execute(&path(dir, &seed.file), std::slice::from_ref(&seed.sql));
    }
    statements.mirror.clone()
}

pub struct World {
    dir: PathBuf,
    mirror: Vec<String>,
    pub store: Store,
    heard: Heard,
    fences: Vec<Fence>,
    profiles: profiles::Around,
    before: Rows,
}

fn open(dir: &Path, mirror: &[String]) -> Store {
    let opened = Opened {
        path: path(dir, "home"),
        home: connect(&path(dir, "home")),
        machine: connect(&path(dir, "machine")),
        mirror: Some(path(dir, "mirror"))
            .filter(|path| exists(path))
            .map(|path| connect(&path)),
    };
    let statements = mirror.to_vec();
    let options = Options {
        clock: clock::process(),
        logf: Arc::new(|_| {}),
        open_mirror: Box::new(move |_, path| {
            execute(path, &statements);
            Ok(connect(path))
        }),
    };
    here(|_| Store::over(opened, options)).unwrap()
}

/// What a call is given, taken from the front.
struct Given<'a>(std::slice::Iter<'a, Value>);

impl Given<'_> {
    fn take<T: DeserializeOwned>(&mut self) -> T {
        let value = self.0.next().expect("the call is given too little");
        serde_json::from_value(value.clone()).unwrap_or_else(|err| panic!("{value}: {err}"))
    }

    fn text(&mut self) -> String {
        self.take()
    }

    fn time(&mut self) -> Option<SystemTime> {
        let text = self.text();
        (!text.is_empty()).then(|| golang::parse_rfc3339(&text).expect("a time"))
    }

    fn facts(&mut self) -> Vec<Event> {
        self.0.by_ref().map(event).collect()
    }

    fn event(&mut self) -> Event {
        event(self.0.next().expect("the call is given too little"))
    }

    fn events(&mut self) -> Vec<Event> {
        self.take::<Vec<Value>>().iter().map(event).collect()
    }

    fn hook(&mut self) {
        self.0.next().expect("the call is given too little");
    }
}

fn event(given: &Value) -> Event {
    let text = |name| given[name].as_str().unwrap_or_default().to_string();
    Event {
        payload: text("payload"),
        source: text("source"),
        created_at: golang::parse_rfc3339(&text("CreatedAt")),
        ..Event::new(&text("name"), &text("subject"))
    }
}

fn told<T: serde::Serialize>(value: T) -> Result<Value> {
    Ok(serde_json::to_value(value)?)
}

fn time(at: Option<SystemTime>) -> Value {
    at.map_or(Value::Null, |at| golang::sortable(at).into())
}

fn stamps(stamps: TurnStamps) -> Value {
    json!({
        "opened_at": time(stamps.opened_at), "settled_at": time(stamps.settled_at),
        "snoozed_until": time(stamps.snoozed_until), "agent_at": time(stamps.agent_at),
        "requested_at": time(stamps.requested_at), "capture_at": time(stamps.capture_at),
    })
}

fn binding(b: TerminalBinding) -> Value {
    json!({
        "terminal_id": b.terminal_id, "session_id": b.session_id, "copied": b.copied,
        "ask_id": b.ask_id, "move_check": b.move_check, "chat_sign_in": b.chat_sign_in,
    })
}

fn totals(totals: attn_transcript::sessioncost::Totals) -> Value {
    json!({
        "usage_unavailable": totals.usage_unavailable,
        "measurement_incomplete": totals.measurement_incomplete, "ledger": totals.ledger,
    })
}

impl World {
    /// `mirror` are the statements that make an empty mirror.db.
    pub fn open(dir: &Path, mirror: &[String]) -> World {
        let heard = Arc::<Mutex<Vec<Value>>>::default();
        World {
            dir: dir.into(),
            mirror: mirror.into(),
            store: open(dir, mirror),
            profiles: profiles::Around {
                heard: heard.clone(),
                ..profiles::Around::default()
            },
            heard,
            fences: Vec::new(),
            before: read_rows(dir),
        }
    }

    pub async fn close(&self) {
        self.store.close().await.unwrap();
    }

    /// The answer, and what a hook heard meanwhile.
    pub async fn play(&mut self, op: &str, args: &[Value]) -> (Value, Vec<Value>) {
        let args: Vec<Value> = args.iter().map(|arg| self.placed(arg.clone())).collect();
        let mut given = Given(args.iter());
        let answer = self.answer(op, &mut given).await;
        assert!(given.0.next().is_none(), "{op} is given too much");
        let answer = answer.unwrap_or_else(|err| json!({"error": err.to_string()}));
        let heard = std::mem::take(&mut *self.heard.lock());
        let folder = self.dir.to_str().unwrap();
        let answer = same(replaced(answer, folder, FOLDER));
        (answer, heard.into_iter().map(same).collect())
    }

    fn placed(&self, given: Value) -> Value {
        replaced(given, FOLDER, self.dir.to_str().unwrap())
    }

    async fn answer(&mut self, op: &str, given: &mut Given<'_>) -> Result<Value> {
        let store = self.store.clone();
        let (home, machine, mirror) = (store.home(), store.machine(), store.mirror());
        match op {
            "Reopen" => {
                store.close().await?;
                self.store = open(&self.dir, &self.mirror);
                self.profiles.cursors.clear();
                self.profiles.stores.clear();
                Ok(Value::Null)
            }
            "Rows" => told(rows_in(&self.dir, &given.text())),
            "Lift" => {
                self.fences.clear();
                Ok(Value::Null)
            }
            "Home.Fence" => {
                self.fences.push(home.fence());
                Ok(Value::Null)
            }
            "Home.Fenced" => told(home.fenced()),
            "Home.GetSetting" => told(home.setting(&given.text())),
            "Home.AllSettings" => told(home.all_settings()),
            "Home.SetSettingChecked" => {
                let (key, value) = (given.text(), given.text());
                told(home.set_setting(&key, &value, given.facts()).await?)
            }
            "Home.RememberGitHubHost" => told(home.remember_github_host(&given.text()).await?),
            "Home.IsGitHubHost" => told(home.is_github_host(&given.text()).await),
            "Machine.GetSetting" => {
                let found = machine.setting(&given.text());
                told((found.clone().unwrap_or_default(), found.is_some()))
            }
            "Machine.SetSetting" => told(machine.set_setting(&given.text(), &given.text()).await?),
            "Machine.DeleteSetting" => told(machine.delete_setting(&given.text()).await?),
            "Machine.AllSettings" => told(machine.all_settings()),
            "Mirror.Active" => told(mirror.active()),
            "Mirror.HomeID" => told(mirror.home_id()),
            "Mirror.HasSession" => told(mirror.has_session(&given.text())),
            "Mirror.HasRuntime" => told(mirror.has_runtime(&given.text())),
            "MachineID" => told(store.machine_id()),
            "GetSetting" => told(store.setting(&given.text())),
            "GetAllSettings" => told(store.all_settings()),
            "SetSettingChecked" => {
                let (key, value) = (given.text(), given.text());
                told(store.set_setting(&key, &value, given.facts()).await?)
            }
            "DeleteSetting" => told(store.delete_setting(&given.text(), Vec::new()).await?),
            "CopiedSetting" => told(store.copied_setting(&given.text(), &given.text())),
            "CopiedSettings" => told(store.copied_settings(&given.text())),
            "OutboxBatch" => {
                let batch = home.outbox_batch(&given.text(), given.take()).await?;
                Ok(json!({"ids": batch.ids, "rows": batch.rows}))
            }
            "AckOutbox" => told(home.ack_outbox(given.take()).await?),
            "SessionCopy" => told(home.session_copy(&given.text()).await?),
            "LaunchCopy" => told(home.launch_copy(&given.text(), &given.text()).await?),
            "RequeueOutpostCopy" => told(home.requeue_outpost_copy(&given.text()).await?),
            "ApplyCopy" => {
                let ctx = CancelCtx::background();
                told(mirror.apply_copy(&ctx, &given.text(), given.take()).await?)
            }
            "StartCopyOrder" => told(mirror.start_copy_order().await?),
            "DropCopyNotFrom" => told(mirror.drop_copy_not_from(&given.text()).await?),
            "AdoptCopySource" => told(
                mirror
                    .adopt_copy_source(&given.text(), &given.text())
                    .await?,
            ),
            "SessionHost" => {
                let found = store.session_host(&given.text()).await;
                let known = found.is_some();
                let (host, copied) = found.unwrap_or_default();
                told((host, copied, known))
            }
            "OnTerminalBindings" => {
                given.hook();
                let heard = self.heard.clone();
                let hear = move |bindings: Vec<TerminalBinding>| {
                    let bindings = bindings.into_iter().map(binding).collect();
                    heard.lock().push(Value::Array(bindings));
                };
                told(store.on_terminal_bindings(hear).await?)
            }
            "TurnStamps" => Ok(stamps(store.turn_stamps(&given.text()).await)),
            "SetTurn" => told(
                store
                    .set_turn(&given.text(), given.time(), given.time())
                    .await,
            ),
            "SetSessionPriority" => told(
                store
                    .across_profiles("play")
                    .set_session_priority(&given.text(), given.take())
                    .await,
            ),
            "SnoozedSessions" => {
                let snoozed = store.snoozed_sessions().await.into_iter();
                Ok(snoozed
                    .map(|(id, at)| (id.into_inner(), time(Some(at))))
                    .collect())
            }
            "SessionCost" => Ok(totals(store.session_cost(&given.text()).await?)),
            "SessionCostCheckpoint" => told(store.session_cost_checkpoint(&given.text()).await?),
            "SessionMainLoopModel" => told(store.session_main_loop_model(&given.text()).await?),
            "SessionCostUsages" => {
                let usages = store.session_cost_usages(given.take()).await?;
                let usages = usages
                    .into_iter()
                    .map(|(id, usage)| (id.into_inner(), totals(usage)));
                Ok(usages.collect())
            }
            "ApplySessionCostSnapshot" => {
                let (id, state) = (given.text(), given.take());
                let applied = store.apply_session_cost_snapshot(&id, state, given.take());
                told(applied.await?)
            }
            op => {
                if let Some(answer) = bus::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) = activity::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) = asks::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) = automations::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) = crew::answer(&store, &self.heard, op, given).await {
                    return answer;
                }
                if let Some(answer) = delegations::answer(&store, op, given, &self.heard).await {
                    return answer;
                }
                if let Some(answer) = machines::answer(&store, &self.heard, op, given).await {
                    return answer;
                }
                if let Some(answer) = documents::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) = live_docs::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) = notifications::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) = files::answer(self, op, given).await {
                    return answer;
                }
                if let Some(answer) = sessions::answer(&store, op, given, &self.heard).await {
                    return answer;
                }
                if let Some(answer) = profiles::answer(&store, op, given, &mut self.profiles).await
                {
                    return answer;
                }
                if let Some(answer) = ledger::answer(&store, op, given).await {
                    return answer;
                }
                if let Some(answer) =
                    succession::answer(&store, op, given, &mut self.profiles).await
                {
                    return answer;
                }
                if let Some(answer) = profile_features::answer(&store, op, given).await {
                    return answer;
                }
                panic!("the crate's player has no call {op}")
            }
        }
    }

    /// The rows of the tables that hold something else than when the folder was opened.
    pub fn changed(&self) -> Rows {
        let mut after = read_rows(&self.dir);
        after.retain(|table, rows| self.before.get(table) != Some(rows));
        after
    }
}

/// The machine's zone, in which Go's values were printed.
pub const ZONE: &str = "XST-5:30";
/// Stands for the world's folder in what is given and answered.
const FOLDER: &str = "{folder}";

fn replaced(value: Value, old: &str, new: &str) -> Value {
    match value {
        Value::String(text) => text.replace(old, new).into(),
        Value::Array(values) => values.into_iter().map(|v| replaced(v, old, new)).collect(),
        Value::Object(fields) => {
            let field = |(name, value): (String, Value)| {
                (name.replace(old, new), replaced(value, old, new))
            };
            Value::Object(fields.into_iter().map(field).collect())
        }
        other => other,
    }
}

/// Go's Same: "nowT.Z" for each moment from 2026 on, with the marks of its format, "now" for one in a file's name with
/// its number, "id" for each random id, and "newest" for the schema of this build, which each migration moves.
pub fn same(value: Value) -> Value {
    match value {
        Value::String(text) => Value::String(same_text(&text)),
        Value::Array(values) => values.into_iter().map(same).collect(),
        Value::Object(fields) => {
            let field = |(name, value): (String, Value)| {
                let value = match value.as_f64() {
                    Some(score) if name == "score" => json!((score * 100.0).round() / 100.0),
                    _ => value,
                };
                (same_text(&name), same(value))
            };
            Value::Object(fields.into_iter().map(field).collect::<Map<_, _>>())
        }
        Value::Number(number) => match number.as_f64() {
            Some(float) if number.is_f64() && float.fract() == 0.0 => json!(float as i64),
            _ => Value::Number(number),
        },
        other => other,
    }
}

fn same_text(text: &str) -> String {
    static MOMENT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"20(2[6-9]|[3-9]\d)-\d\d-\d\d[T ]\d\d:\d\d:\d\d(\.\d+)?Z?").unwrap()
    });
    static STAMP: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"20(2[6-9]|[3-9]\d)\d{4}-\d{6}(-\d+)?").unwrap()
    });
    static ID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap()
    });
    static RULE_ID: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"rule-[0-9a-hjkmnp-tv-z]{6}").unwrap());
    let shape = |moment: &regex::Captures| {
        let fraction = if moment[0].contains('.') { "." } else { "" };
        let zone = if moment[0].ends_with('Z') { "Z" } else { "" };
        format!("now{}{fraction}{zone}", &moment[0][10..11])
    };
    static BUILD_SCHEMA: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"this machine's build at \d+").unwrap());
    let text = MOMENT.replace_all(text, shape);
    let text = STAMP.replace_all(&text, "now");
    let named = |id: &regex::Captures| match &id[0] {
        nobody @ "00000000-0000-0000-0000-000000000000" => nobody.to_string(),
        _ => "id".to_string(),
    };
    let text = ID.replace_all(&text, named);
    let text = RULE_ID.replace_all(&text, "rule-id");
    BUILD_SCHEMA
        .replace_all(&text, "this machine's build at newest")
        .into_owned()
}

pub fn read_rows(dir: &Path) -> Rows {
    let there = FILES.iter().filter(|file| exists(&path(dir, file)));
    there.flat_map(|file| read_file(dir, file)).collect()
}

/// The rows of one table, "home.sessions" for one, in any database of the folder.
fn rows_in(dir: &Path, table: &str) -> Option<Vec<Value>> {
    let (file, _) = table.split_once('.').unwrap();
    read_file(dir, file).remove(table)
}

fn read_file(dir: &Path, file: &str) -> Rows {
    let conn = here(|fs| db::connect_read_only(fs, &path(dir, file))).unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .and_then(|mut listed| listed.query_map([], |row| row.get(0))?.collect())
        .unwrap();
    let of = |table: String| {
        let rows = rows_of(&conn, &table).unwrap_or_else(|err| panic!("{table}: {err}"));
        (format!("{file}.{table}"), rows)
    };
    tables.into_iter().map(of).collect()
}

fn rows_of(conn: &Connection, table: &str) -> rusqlite::Result<Vec<Value>> {
    let mut query = conn.prepare(&format!("SELECT * FROM \"{table}\""))?;
    let names: Vec<String> = query.column_names().map(String::from).collect();
    let row = |row: &rusqlite::Row| {
        let field = |(at, name): (usize, &String)| {
            let value = match row.get_ref(at)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(number) => number.into(),
                ValueRef::Real(number) => number.into(),
                ValueRef::Text(text) => String::from_utf8_lossy(text).into(),
                ValueRef::Blob(bytes) => {
                    let digits = bytes.iter().map(|byte| format!("{byte:02x}"));
                    format!("x{}", digits.collect::<String>()).into()
                }
            };
            Ok((name.clone(), value))
        };
        let fields: rusqlite::Result<Map<_, _>> = names.iter().enumerate().map(field).collect();
        Ok(same(Value::Object(fields?)))
    };
    let rows: rusqlite::Result<Vec<Value>> = query.query_map([], row)?.collect();
    Ok(in_order(rows?))
}

pub fn in_order(mut rows: Vec<Value>) -> Vec<Value> {
    rows.sort_by_key(ToString::to_string);
    rows
}
