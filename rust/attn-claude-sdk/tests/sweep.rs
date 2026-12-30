//! Every case of the options sweep: the port starts the CLI with the argv and env that the SDK gave it and writes the same
//! first lines, or refuses the options as the SDK did. scripts/sdk-parity records the cases from the SDK.

#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use attn_claude_sdk::claudesdk::query::{self, Params, Prompt};
use attn_claude_sdk::claudesdk::*;
use attn_rt::{CancelCtx, Lifetime};
use parking_lot::Mutex;
use regex::{Captures, Regex};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

fn corpus_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../internal/sdkparity/corpus")
}

const HOST: [(&str, &str); 4] = [
    ("PATH", "/usr/bin:/bin"),
    ("HOME", "/sweep"),
    ("USER", "sdk-parity"),
    ("CLAUDE_CODE_ENTRYPOINT", "attn"),
];

#[derive(Deserialize)]
struct Case {
    case: String,
    options: Record<Raw>,
    spawns: Option<Vec<CaseSpawn>>,
    stdin: Option<Vec<CaseLine>>,
    error: Option<Value>,
}

#[derive(Deserialize)]
struct CaseSpawn {
    argv: Vec<String>,
    env: Vec<String>,
}

#[derive(Deserialize)]
struct CaseLine {
    line: Value,
}

#[derive(Default)]
struct Started {
    args: Vec<String>,
    env: Vec<String>,
    stdin: Vec<String>,
}

fn corpus(file: &str) -> String {
    fs::read_to_string(corpus_dir().join(file)).expect(file)
}

/// The options that the port does not take, which the classification leaves out or plans.
fn not_taken() -> Vec<String> {
    let files = fs::read_dir(corpus_dir().join("classification")).expect("the classification");
    let mut names = Vec::new();
    for file in files {
        let text = fs::read_to_string(file.expect("a file").path()).expect("a family's lines");
        for line in text.lines() {
            let mut fields = line.split_whitespace();
            let option = fields
                .next()
                .and_then(|id| id.strip_prefix("member:Options."));
            if let (Some(option), Some("not-ported" | "planned")) = (option, fields.next()) {
                names.push(option.to_string());
            }
        }
    }
    names
}

/// The value with what each of its markers stands for, and None for a variable that the host lacks.
fn resolve(value: &Raw, missing: &str) -> Option<Raw> {
    if let Ok(object) = serde_json::from_str::<Record<Raw>>(value.get()) {
        let fields = object.0.into_iter();
        let kept = fields.filter_map(|(key, value)| Some((key, resolve(&value, missing)?)));
        return Some(to_raw(&Record(kept.collect())));
    }
    let Ok(text) = serde_json::from_str::<String>(value.get()) else {
        return Some(value.clone());
    };
    match (text.as_str(), text.strip_prefix("$parent:")) {
        ("$claude", _) => Some(to_raw(&"claude")),
        ("$missing", _) => Some(to_raw(&missing)),
        (_, Some(name)) => {
            let held = HOST.iter().find(|(key, _)| *key == name);
            held.map(|(_, held)| to_raw(held))
        }
        _ => Some(value.clone()),
    }
}

fn hooks(value: &Raw) -> Record<Vec<HookCallbackMatcher>> {
    let never: HookCallback =
        Arc::new(|_, _, _| Box::pin(async { Err("the sweep runs no hook".to_string()) }));
    let matcher = |group: &Value| HookCallbackMatcher {
        matcher: group["matcher"].as_str().map(str::to_string),
        hooks: vec![never.clone(); group["hooks"].as_array().map_or(0, Vec::len)],
        timeout: serde_json::from_value(group["timeout"].clone()).expect("a timeout"),
        on_failure: group["onFailure"].as_str().map(str::to_string),
    };
    let events: Record<Vec<Value>> = serde_json::from_str(value.get()).expect("hooks by event");
    let events = events.0.into_iter();
    Record(
        events
            .map(|(event, groups)| (event, groups.iter().map(matcher).collect()))
            .collect(),
    )
}

/// The options of a case, and whether its controller has aborted already.
fn options_of(
    case: &Case,
    missing: &str,
    spawn: &Option<SpawnClaudeCodeProcess>,
) -> (Options, bool) {
    let marker = |value: &Raw| {
        let text: Option<String> = serde_json::from_str(value.get()).ok();
        text.filter(|text| text.starts_with("$fn:"))
    };
    let is_code = |key: &str, value: &Raw| key == "hooks" || marker(value).is_some();
    let fields = case.options.0.iter();
    let (code, fields): (Vec<_>, Vec<_>) = fields.partition(|(key, value)| is_code(key, value));
    let fields = fields.into_iter();
    let fields = Record(
        fields
            .filter_map(|(key, value)| Some((key.clone(), resolve(value, missing)?)))
            .collect(),
    );
    let fields = serde_json::to_string(&fields).expect("the options as JSON");
    let mut o: Options = serde_json::from_str(&fields).expect("the port's options");
    let mut aborted = false;
    for (key, value) in code {
        match marker(value).as_deref() {
            None => o.hooks = Some(hooks(value)),
            Some("$fn:canUseTool") => {
                o.can_use_tool = Some(Arc::new(|_, _, _, _| Box::pin(async { Ok(None) })));
            }
            Some("$fn:onElicitation") => {
                o.on_elicitation = Some(Arc::new(|_, _| Box::pin(async { Ok(None) })));
            }
            Some("$fn:onUserDialog") => {
                o.on_user_dialog = Some(Arc::new(|_, _| Box::pin(async { Ok(None) })));
            }
            Some("$fn:stderr") => o.stderr = Some(Arc::new(|_| {})),
            Some("$fn:abortController") => o.abort_controller = Some(AbortController),
            Some("$fn:abortedController") => {
                o.abort_controller = Some(AbortController);
                aborted = true;
            }
            Some("$fn:spawn") => o.spawn_claude_code_process = spawn.clone(),
            Some(other) => panic!("the sweep gives no value for {key}: {other}"),
        }
    }
    if o.path_to_claude_code_executable.is_none() {
        o.path_to_claude_code_executable = Some("claude".into());
    }
    (o, aborted)
}

/// What the pinned CLI answers to a control request, as the sweep's claude in scripts/sdk-parity does.
fn answer(line: &str, version: &str) -> Option<String> {
    let message: Value = serde_json::from_str(line).ok()?;
    if message["type"] != "control_request" {
        return None;
    }
    let request = &message["request"];
    let mut response = json!({});
    if request["subtype"] == "initialize" {
        response = json!({
            "claude_code_version": version,
            "capabilities": [],
            "hook_on_failure_supported": true,
            "hooks_when_unanswered_kept": 0,
            "other_hook_ask_outranks_host": true,
        });
        for (field, applied) in [
            ("mcpServers", "mcp_servers_applied"),
            ("settings", "settings_applied"),
            ("plugins", "plugins_applied"),
        ] {
            if request.get(field).is_some() {
                response[applied] = json!(true);
            }
        }
    }
    let body =
        json!({ "subtype": "success", "request_id": message["request_id"], "response": response });
    Some(json!({ "type": "control_response", "response": body }).to_string() + "\n")
}

/// A claude that keeps what it was started with and what it reads up to the first user line, and then exits.
fn recording_claude(
    work: &Path,
    version: &str,
    started: &Arc<Mutex<Option<Started>>>,
) -> SpawnClaudeCodeProcess {
    let (work, version, started) = (work.to_path_buf(), version.to_string(), started.clone());
    Arc::new(move |mut o| {
        if !o.cwd.is_empty() {
            o.cwd = work.join(&o.cwd).to_string_lossy().into_owned();
            if !Path::new(&o.cwd).exists() {
                return Box::pin(query::exec(o));
            }
        }
        *started.lock() = Some(Started {
            args: o.args,
            env: o.env,
            stdin: Vec::new(),
        });
        let (ours_in, theirs_in) = tokio::io::duplex(1 << 20);
        let (mut ours_out, theirs_out) = tokio::io::duplex(1 << 20);
        let (exit, exited) = oneshot::channel::<()>();
        let (version, started) = (version.clone(), started.clone());
        Box::pin(async move {
            tokio::spawn(async move {
                let mut lines = BufReader::new(ours_in).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let reply = answer(&line, &version);
                    let is_user = line.contains("\"type\":\"user\"");
                    if let Some(started) = started.lock().as_mut() {
                        started.stdin.push(line);
                    }
                    if is_user {
                        break;
                    }
                    if let Some(reply) = reply {
                        let _ = ours_out.write_all(reply.as_bytes()).await;
                    }
                }
                drop(ours_out);
                let _ = exit.send(());
                while let Ok(Some(_)) = lines.next_line().await {}
            });
            Ok(Spawned {
                stdin: Box::new(theirs_in),
                stdout: Box::new(theirs_out),
                stderr: Box::new(tokio::io::empty()),
                signal: Box::new(|_| Ok(())),
                exit: Box::pin(async move {
                    let _ = exited.await;
                    Exit {
                        code: Some(0),
                        ..Exit::default()
                    }
                }),
            })
        })
    })
}

fn env_delta(env: &[String]) -> Vec<String> {
    let given: BTreeMap<&str, &str> = env.iter().filter_map(|kv| kv.split_once('=')).collect();
    let host = BTreeMap::from(HOST);
    let set = given.iter().filter_map(|(key, value)| match host.get(key) {
        None => Some(format!("+{key}={value}")),
        Some(held) if held != value => Some(format!("~{key}={value}")),
        Some(_) => None,
    });
    let gone = host.keys().filter(|key| !given.contains_key(*key));
    let mut delta: Vec<String> = set.chain(gone.map(|key| format!("-{key}"))).collect();
    delta.sort();
    delta
}

/// The corpus names a port and each id by a placeholder, an id by the order in which it comes up.
#[derive(Default)]
struct Placeholders {
    ids: Vec<String>,
}

impl Placeholders {
    fn text(&mut self, text: &str) -> String {
        static PORT: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(127\.0\.0\.1):\d+").expect("a pattern"));
        static ID: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}").expect("a pattern")
        });
        let text = PORT.replace_all(text, "$1:<port>");
        let named = ID.replace_all(&text, |found: &Captures| {
            let at = self.ids.iter().position(|id| *id == found[0]);
            let at = at.unwrap_or_else(|| {
                self.ids.push(found[0].to_string());
                self.ids.len() - 1
            });
            format!("<uuid:{}>", at + 1)
        });
        named.into_owned()
    }

    /// The value with its placeholders, and with every number a double, as JavaScript reads it.
    fn value(&mut self, value: &Value) -> Value {
        match value {
            Value::Number(n) => json!(n.as_f64()),
            Value::String(text) => json!(self.text(text)),
            Value::Array(list) => list.iter().map(|v| self.value(v)).collect(),
            Value::Object(object) => {
                let fields = object.iter();
                fields.map(|(k, v)| (self.text(k), self.value(v))).collect()
            }
            other => other.clone(),
        }
    }
}

fn plain(value: &Value) -> Value {
    Placeholders::default().value(value)
}

fn error_line(error: &Error) -> Value {
    let refused = matches!(
        error,
        Error::Option { .. } | Error::SkillName { .. } | Error::Aborted
    );
    let source = if refused { "options" } else { "query" };
    let Some(kind) = error.kind() else {
        return json!({ "source": source, "name": "Error" });
    };
    let mut line = json!({ "source": source, "name": kind.name });
    for (key, value) in kind.fields.iter() {
        line[key.as_str()] = serde_json::from_str(value.get()).expect("a field of an error");
    }
    line
}

async fn differs(case: &Case, work: &Path, version: &str) -> Option<String> {
    let started = Arc::new(Mutex::new(None));
    let has_no_program = case
        .options
        .0
        .iter()
        .any(|(_, value)| value.get() == "\"$missing\"");
    let spawn = (!has_no_program).then(|| recording_claude(work, version, &started));
    let missing = work.join("missing/claude");
    let (options, aborted) = options_of(case, &missing.to_string_lossy(), &spawn);
    let life = Lifetime::new();
    let ctx = CancelCtx::background();
    if aborted {
        ctx.cancel();
    }
    let params = Params {
        prompt: Prompt::Text("sweep".into()),
        options,
        host_env: Some(HOST.iter().map(|(k, v)| format!("{k}={v}")).collect()),
        spawn,
    };
    let error = match query::start(&life, &ctx, params).await {
        Err(error) => Some(error),
        Ok(q) => {
            let mut messages = q.messages();
            while let Some(Ok(_)) = messages.next().await {}
            q.err()
        }
    };
    if let Some(want) = &case.error {
        let Some(error) = error else {
            return Some(format!("it started a CLI, and the SDK failed with {want}"));
        };
        let got = error_line(&error);
        return (plain(&got) != plain(want)).then(|| format!("error {got}, the SDK's {want}"));
    }
    let Some(started) = started.lock().take() else {
        return Some(format!("it started no CLI: {error:?}"));
    };
    let want = &case.spawns.as_ref().expect("the SDK's start")[0];
    let mut names = Placeholders::default();
    let args: Vec<String> = started.args.iter().map(|arg| names.text(arg)).collect();
    if args != want.argv {
        return Some(format!("argv {:?}, the SDK's {:?}", args, want.argv));
    }
    let mut env = want.env.clone();
    env.sort();
    let got: Vec<String> = env_delta(&started.env)
        .into_iter()
        .map(|entry| match entry.split_once('=') {
            Some((key, value)) if value == PINNED.sdk => format!("{key}=<sdk>"),
            _ => entry,
        })
        .collect();
    if got != env {
        return Some(format!("env {got:?}, the SDK's {env:?}"));
    }
    let mut names = Placeholders::default();
    let lines = started.stdin.iter().enumerate().map(|(i, line)| {
        let mut line: Value = serde_json::from_str(line).expect("a line of JSON");
        if line["type"] == "control_request" {
            line["request_id"] = json!(format!("<req:{}>", i + 1));
        }
        names.value(&line)
    });
    let got: Vec<Value> = lines.collect();
    let want = case.stdin.iter().flatten();
    let want: Vec<Value> = want.map(|item| plain(&item.line)).collect();
    (got != want).then(|| format!("stdin {got:?}, the SDK's {want:?}"))
}

#[tokio::test(flavor = "multi_thread")]
async fn every_sweep_case_starts_the_cli_as_the_sdk_does() {
    let work = tempfile::tempdir().expect("a folder");
    for dir in ["sub", "-dash"] {
        fs::create_dir(work.path().join(dir)).expect("a folder of the sweep");
    }
    let pin: Value = serde_json::from_str(&corpus("pin.json")).expect("the pin");
    let version = pin["cli"].as_str().expect("the pinned CLI").to_string();
    let not_taken = not_taken();
    let mut checked = 0;
    let mut wrong = Vec::new();
    for line in corpus("sweep.jsonl").lines() {
        let case: Case = serde_json::from_str(line).expect("a case");
        if case
            .options
            .0
            .iter()
            .any(|(key, _)| not_taken.contains(key))
        {
            continue;
        }
        checked += 1;
        if let Some(why) = differs(&case, work.path(), &version).await {
            wrong.push(format!("{}: {}", case.case, why));
        }
    }
    assert!(checked > 0, "no case has only options that the port takes");
    let count = wrong.len();
    wrong.truncate(10);
    assert!(
        wrong.is_empty(),
        "{count} of {checked}:\n{}",
        wrong.join("\n")
    );
}
