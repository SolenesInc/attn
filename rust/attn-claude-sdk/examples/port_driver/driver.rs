use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_claude_sdk::claudesdk::query::{self, Asked, Query};
use attn_claude_sdk::claudesdk::*;
use attn_rt::{CancelCtx, Lifetime, golang};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot, watch};

use crate::scenario::{QuerySpec, Scenario, Step};

pub struct Host {
    pub executable: String,
    pub cwd: String,
    pub env: Vec<String>,
    pub api: String,
    pub mcp_servers: BTreeMap<String, Value>,
    pub processes: String,
}

/// What the driver saw, one JSON value per line of each channel file.
#[derive(Default)]
pub struct Channels {
    pub yielded: Vec<String>,
    pub callbacks: Vec<String>,
    pub calls: Vec<String>,
    pub errors: Vec<String>,
}

impl Channels {
    pub fn write(&self, dir: &str) -> std::io::Result<()> {
        for (name, lines) in [
            ("yielded", &self.yielded),
            ("callbacks", &self.callbacks),
            ("calls", &self.calls),
            ("errors", &self.errors),
        ] {
            let body: String = lines.iter().map(|line| format!("{line}\n")).collect();
            std::fs::write(format!("{dir}/{name}.jsonl"), body)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub enum Channel {
    Yielded,
    Callbacks,
    Calls,
    Errors,
}

pub struct Driver {
    pub sc: Scenario,
    pub host: Host,
    pub life: Lifetime,
    out: Mutex<Channels>,
    run: Mutex<Option<Arc<Run>>>,
    sessions: Mutex<Vec<String>>,
}

pub async fn drive(sc: Scenario, host: Host) -> (Channels, Result<(), String>) {
    let d = Arc::new(Driver {
        sc,
        host,
        life: Lifetime::new(),
        out: Mutex::default(),
        run: Mutex::default(),
        sessions: Mutex::default(),
    });
    let mut driven = Ok(());
    for i in 0..d.sc.queries.len() {
        if let Err(error) = d.query(i).await {
            driven = Err(format!("query {i}: {error}"));
            break;
        }
    }
    let out = std::mem::take(&mut *d.out.lock());
    (out, driven)
}

/// Groups each run of consecutive send steps, which the reference's driver queues in one turn of its event loop, so its
/// SDK finds them all ready. Every other step is a group of its own.
pub fn together(steps: &[Step]) -> impl Iterator<Item = &[Step]> {
    steps.chunk_by(|a, b| a.send.is_some() && b.send.is_some())
}

pub enum InputItem {
    Messages(Vec<UserMessage>, oneshot::Sender<()>),
    Throw,
}

struct Input {
    items: mpsc::Receiver<InputItem>,
    sent: Option<oneshot::Sender<()>>,
}

impl query::PromptStream for Input {
    fn next(&mut self) -> query::Next<'_> {
        Box::pin(async move {
            if let Some(sent) = self.sent.take() {
                let _ = sent.send(());
            }
            match self.items.recv().await? {
                InputItem::Messages(messages, sent) => {
                    self.sent = Some(sent);
                    Some(Ok(messages))
                }
                InputItem::Throw => Some(Err("the prompt stream threw".to_string())),
            }
        })
    }
}

#[derive(Default)]
pub struct State {
    seen: HashMap<String, usize>,
    awaited: HashMap<String, usize>,
    paused: bool,
    // returned breaks the message loop at once, where the reader idles after the message that woke the steps;
    // return_next breaks it after the message the reader is pulling, as a break in the reference's loop body does.
    returned: bool,
    return_next: bool,
    pulling: bool,
    live: bool,
    taken: usize,
    waiting: HashMap<String, VecDeque<Waiter>>,
    session: String,
    tasks: Vec<String>,
    entered: usize,
    reading: bool,
    parked: bool,
    wake: Option<Wake>,
    pending: VecDeque<Waiter>,
    // The calls and claims whose outcome is not written yet. The port settles each before it ends the query, and the
    // reader writes the query's error once none is left, as the reference driver's one thread does.
    unrecorded: usize,
}

type Wake = Box<dyn Fn(&State) -> bool + Send>;

#[derive(Clone)]
pub struct Waiter {
    pub release: CancelCtx,
    pub taken: CancelCtx,
}

/// One query and the reader of its messages.
pub struct Run {
    state: Mutex<State>,
    changed: watch::Sender<()>,
    pub done: CancelCtx,
    pub quit: CancelCtx,
}

/// What the steps hold of a run.
pub struct Steps {
    pub d: Arc<Driver>,
    pub r: Arc<Run>,
    pub ctx: CancelCtx,
    pub abort: Box<dyn Fn() + Send + Sync>,
    pub q: Option<Query>,
    pub input: Option<mpsc::Sender<InputItem>>,
    pub last_call: Option<CancelCtx>,
}

impl Run {
    pub fn new() -> Arc<Run> {
        Arc::new(Run {
            state: Mutex::default(),
            changed: watch::Sender::new(()),
            done: CancelCtx::background(),
            quit: CancelCtx::background(),
        })
    }

    fn notify(&self) {
        self.changed.send_replace(());
    }

    pub fn update(&self, change: impl FnOnce(&mut Seen)) {
        let mut state = self.state.lock();
        change(&mut Seen(&mut state));
        drop(state);
        self.notify();
    }

    async fn until(&self, holds: impl Fn(&mut State) -> bool) {
        let mut changed = self.changed.subscribe();
        loop {
            if holds(&mut self.state.lock()) {
                return;
            }
            if changed.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn event(&self, name: &str) {
        let mut state = self.state.lock();
        *state.seen.entry(name.to_string()).or_default() += 1;
        if state.parked && state.wake.as_ref().is_some_and(|wake| wake(&state)) {
            state.parked = false;
            state.wake = None;
        }
        drop(state);
        self.notify();
    }

    pub fn has_seen(&self, name: &str, count: usize) -> bool {
        self.state.lock().seen.get(name).copied().unwrap_or(0) >= count
    }

    /// Waits until the steps wait, as the reference's reader asks for the next message only then, and marks the reader
    /// as pulling it in the same lock, before any callback the next message brings can run.
    async fn quiescent(&self) {
        self.state.lock().reading = false;
        self.notify();
        self.until(|state| {
            let ready = !state.paused && state.parked;
            if ready {
                state.pulling = true;
            }
            ready
        })
        .await;
    }

    pub async fn park(&self, mut wake: Option<Wake>) {
        loop {
            let next = {
                let mut state = self.state.lock();
                match state.pending.pop_front() {
                    Some(waiter) => Some(waiter),
                    None => {
                        if !wake.as_ref().is_some_and(|wake| wake(&state)) {
                            state.parked = true;
                            state.wake = wake.take();
                        }
                        None
                    }
                }
            };
            let Some(waiter) = next else {
                self.notify();
                return;
            };
            waiter.release.cancel();
            waiter.taken.done().await;
        }
    }

    pub fn unpark(&self) {
        let mut state = self.state.lock();
        state.parked = false;
        state.wake = None;
    }

    pub fn expect_outcome(&self) {
        self.state.lock().unrecorded += 1;
    }

    pub fn outcome_recorded(&self) {
        self.state.lock().unrecorded -= 1;
        self.notify();
    }

    async fn await_recorded(&self) {
        self.until(|state| state.unrecorded == 0).await;
    }

    pub fn first_session(&self) -> String {
        self.state.lock().session.clone()
    }

    pub fn tasks(&self) -> Vec<String> {
        self.state.lock().tasks.clone()
    }

    pub fn waiter(&self, label: &str) -> Waiter {
        let waiter = Waiter {
            release: CancelCtx::background(),
            taken: CancelCtx::background(),
        };
        let mut state = self.state.lock();
        state
            .waiting
            .entry(label.to_string())
            .or_default()
            .push_back(waiter.clone());
        waiter
    }

    pub async fn wait_for(&self, label: &str, waiter: &Waiter) -> Result<(), String> {
        self.event(&format!("wait:{label}"));
        tokio::select! {
            biased;
            _ = waiter.release.done() => return Ok(()),
            _ = self.quit.done() => {}
        }
        if waiter.release.err().is_some() {
            return Ok(());
        }
        Err(format!(
            "the query ended before a resolve step released {label}"
        ))
    }

    fn resolve(&self, label: &str) -> Result<(), String> {
        let mut state = self.state.lock();
        let Some(waiter) = state.waiting.get_mut(label).and_then(VecDeque::pop_front) else {
            return Err(format!("resolve {label}: no callback waits on it"));
        };
        state.pending.push_back(waiter);
        Ok(())
    }

    /// Lets the reader consume what the query asked before it, then returns the release of this ask's turn.
    pub async fn enter(self: &Arc<Run>, ctx: &CancelCtx, asked: Asked) -> Release {
        self.until(|state| {
            let held = state.paused && !state.pulling;
            let owes_reader = state.live && !held && state.taken < asked.yielded_before;
            !(state.entered + 1 < asked.order || state.reading || owes_reader)
        })
        .await;
        Release(Some((self.clone(), asked.order, ctx.clone())))
    }
}

/// The reader's state a step or a call changes.
pub struct Seen<'a>(&'a mut State);

impl Seen<'_> {
    pub fn pause(&mut self, paused: bool) {
        self.0.paused = paused;
    }

    pub fn end_return(&mut self) {
        if self.0.pulling {
            self.0.return_next = true;
        } else {
            self.0.returned = true;
        }
    }
}

/// The turn of one ask: given up once, by release or when the callback's context ends.
pub struct Release(Option<(Arc<Run>, usize, CancelCtx)>);

impl Release {
    pub fn none() -> Release {
        Release(None)
    }

    pub fn arm(&mut self, life: &Lifetime) -> Arc<dyn Fn() + Send + Sync> {
        let Some((run, order, ctx)) = self.0.take() else {
            return Arc::new(|| {});
        };
        let released = Arc::new(AtomicBool::new(false));
        let release: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if !released.swap(true, Ordering::AcqRel) {
                let mut state = run.state.lock();
                state.entered = state.entered.max(order);
                drop(state);
                run.notify();
            }
        });
        let on_end = release.clone();
        life.go("release an ask", async move {
            ctx.done().await;
            on_end();
        });
        release
    }
}

impl Driver {
    pub fn record(&self, channel: Channel, line: Value) {
        let mut out = self.out.lock();
        let lines = match channel {
            Channel::Yielded => &mut out.yielded,
            Channel::Callbacks => &mut out.callbacks,
            Channel::Calls => &mut out.calls,
            Channel::Errors => &mut out.errors,
        };
        lines.push(line.to_string());
    }

    pub fn current(&self) -> Option<Arc<Run>> {
        self.run.lock().clone()
    }

    pub fn start_run(&self, r: &Arc<Run>) {
        *self.run.lock() = Some(r.clone());
    }

    pub fn add_session(&self, session: String) {
        self.sessions.lock().push(session);
    }

    pub fn mcp_entries(&self) -> BTreeMap<String, Value> {
        let mut entries = self.host.mcp_servers.clone();
        for (name, spec) in &self.sc.mcp {
            if spec.transport == "sdk" {
                entries.insert(name.clone(), json!({ "type": "sdk", "name": name }));
            }
        }
        entries
    }

    /// The scenario's value with its $parent:, $session:, $task: and $mcp: markers resolved.
    pub fn resolve_markers(&self, value: &str, tasks: &[String]) -> Result<String, String> {
        let value = raw(value).ok_or("the value is not JSON")?;
        let resolved = self.walk(value, tasks)?;
        Ok(resolved.map_or_else(|| "null".to_string(), |v| v.get().to_string()))
    }

    fn walk(&self, value: Raw, tasks: &[String]) -> Result<Option<Raw>, String> {
        let text = value.get().trim_start();
        let failed = |e: serde_json::Error| e.to_string();
        Ok(Some(match text.bytes().next() {
            Some(b'{') => {
                let object: Record<Raw> = serde_json::from_str(text).map_err(failed)?;
                let mut kept: Record<Raw> = Record::new();
                for (key, value) in object.0 {
                    if let Some(resolved) = self.walk(value, tasks)? {
                        kept.push(key, resolved);
                    }
                }
                to_raw(&kept)
            }
            Some(b'[') => {
                let list: Vec<Raw> = serde_json::from_str(text).map_err(failed)?;
                let mut resolved = Vec::new();
                for value in list {
                    let text = value.get().to_string();
                    let value = self.walk(value, tasks)?.ok_or_else(|| {
                        format!("{text} in a list: the host has no such variable")
                    })?;
                    resolved.push(value);
                }
                to_raw(&resolved)
            }
            Some(b'"') => {
                let string: String = parse(text).map_err(failed)?;
                if let Some(name) = string.strip_prefix("$parent:") {
                    let found = self.host.env.iter().find_map(|entry| {
                        entry
                            .split_once('=')
                            .filter(|(key, _)| *key == name)
                            .map(|(_, value)| value)
                    });
                    return Ok(found.map(to_raw));
                }
                if let Some(n) = string.strip_prefix("$session:") {
                    let sessions = self.sessions.lock().clone();
                    return nth(&string, n, &sessions).map(|v| Some(to_raw(&v)));
                }
                if let Some(n) = string.strip_prefix("$task:") {
                    return nth(&string, n, tasks).map(|v| Some(to_raw(&v)));
                }
                if let Some(name) = string.strip_prefix("$mcp:") {
                    return self
                        .mcp_entries()
                        .remove(name)
                        .map(|entry| Some(to_raw(&entry)))
                        .ok_or_else(|| {
                            format!("{string}: the scenario declares no MCP server {name}")
                        });
                }
                value
            }
            _ => value,
        }))
    }

    pub fn options(self: &Arc<Driver>, spec: &QuerySpec) -> Result<Options, String> {
        let text = spec.options.as_ref().map_or("{}", |o| o.get());
        let resolved = self.resolve_markers(text, &[])?;
        let mut o: Options =
            serde_json::from_str(&resolved).map_err(|e| format!("options: {e}"))?;
        if !self.host.executable.is_empty() {
            o.path_to_claude_code_executable = Some(self.host.executable.clone());
        }
        if !self.host.cwd.is_empty() {
            match &o.cwd {
                None => o.cwd = Some(self.host.cwd.clone()),
                Some(cwd) if !cwd.starts_with('/') => {
                    o.cwd = Some(format!("{}/{cwd}", self.host.cwd));
                }
                Some(_) => {}
            }
        }
        self.give_callbacks(&mut o);
        let hooked = serde_json::from_str::<Value>(text)
            .is_ok_and(|v| v["spawnClaudeCodeProcess"] == json!(true));
        if hooked {
            o.spawn_claude_code_process = Some(self.spawn_hook());
        }
        Ok(o)
    }

    fn spawn_hook(self: &Arc<Driver>) -> SpawnClaudeCodeProcess {
        let d = self.clone();
        Arc::new(move |o| {
            let mut keys: Vec<&str> = o
                .env
                .iter()
                .map(|entry| entry.split_once('=').map_or(entry.as_str(), |(k, _)| k))
                .collect();
            keys.sort_unstable();
            let cwd = (!o.cwd.is_empty()).then_some(&o.cwd);
            d.record(
                Channel::Callbacks,
                json!({ "callback": "spawnClaudeCodeProcess", "input": {
                    "command": o.command, "args": o.args, "cwd": cwd, "env": keys, "signal": true,
                } }),
            );
            Box::pin(query::exec(o))
        })
    }

    async fn query(self: &Arc<Driver>, index: usize) -> Result<(), String> {
        let spec = &self.sc.queries[index];
        if spec.entry == "prewarm" {
            return self.prewarm(spec).await;
        }
        let o = self.options(spec)?;
        let (ctx, abort) = CancelCtx::background().with_cancel();
        if spec.aborted {
            abort.cancel();
        }
        let r = Run::new();
        self.start_run(&r);
        let mut steps = Steps {
            d: self.clone(),
            r,
            ctx,
            abort: Box::new(move || abort.cancel()),
            q: None,
            input: None,
            last_call: None,
        };
        let mut scripted = &spec.steps[..];
        let prompt = if spec.prompt == "string" {
            let first = scripted
                .first()
                .and_then(|s| s.send.as_deref())
                .ok_or("a string prompt starts with a send step")?;
            let text = send_text(first.get());
            scripted = &scripted[1..];
            query::Prompt::Text(text)
        } else {
            steps.stream_prompt()
        };
        steps.start(spec, o, prompt).await;
        if steps.q.is_none() {
            steps.finish().await;
            return Ok(());
        }
        for group in together(scripted) {
            if let Err(error) = steps.step(group).await {
                steps.abandon().await;
                return Err(error);
            }
        }
        steps.finish().await;
        self.add_session(steps.r.first_session());
        Ok(())
    }

    pub async fn release(&self, name: &str) -> Result<(), String> {
        if self.host.api.is_empty() {
            return Ok(());
        }
        let address = self.host.api.trim_start_matches("http://");
        let body = json!({ "release": name }).to_string();
        let request = format!(
            "POST /control HTTP/1.1\r\nHost: {address}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let failed = |e: std::io::Error| format!("release {name}: {e}");
        let mut stream = tokio::net::TcpStream::connect(address)
            .await
            .map_err(failed)?;
        stream.write_all(request.as_bytes()).await.map_err(failed)?;
        let mut response = String::new();
        stream.read_to_string(&mut response).await.map_err(failed)?;
        let status = response.lines().next().unwrap_or_default();
        if !status.contains(" 200 ") {
            return Err(format!("the fake API refused release {name}: {status}"));
        }
        Ok(())
    }
}

fn nth(marker: &str, n: &str, values: &[String]) -> Result<String, String> {
    n.parse::<usize>()
        .ok()
        .and_then(|i| values.get(i))
        .filter(|value| !value.is_empty())
        .cloned()
        .ok_or_else(|| format!("{marker}: the run has no such id yet"))
}

/// The text of a send step's plain form.
pub fn send_text(send: &str) -> String {
    let send: Value = serde_json::from_str(send).unwrap_or_default();
    send.as_str()
        .or_else(|| send["text"].as_str())
        .unwrap_or_default()
        .to_string()
}

pub fn user_message(send: &str) -> UserMessage {
    let fields: Record<Raw> = parse(send).unwrap_or_default();
    if let Some(item) = fields.get("item") {
        return UserMessage { raw: item.clone() };
    }
    let mut content = to_raw(&send_text(send));
    let mut rest: Vec<(String, Raw)> = Vec::new();
    for (key, value) in fields.iter() {
        match key.as_str() {
            "content" => content = value.clone(),
            "text" => content = value.clone(),
            _ => rest.push((key.clone(), value.clone())),
        }
    }
    let mut message: Record<Raw> = Record::new();
    message.push("role", to_raw("user"));
    message.push("content", content);
    let mut line: Record<Raw> = Record::new();
    line.push("type", to_raw("user"));
    line.push("message", to_raw(&message));
    line.push("parent_tool_use_id", null_raw());
    for (key, value) in rest {
        line.push(key, value);
    }
    UserMessage { raw: to_raw(&line) }
}

/// The errors channel's line for error: its kind's name, instanceOf and data fields.
pub fn error_line(source: &str, error: Option<&Error>) -> Value {
    let Some(kind) = error.and_then(Error::kind) else {
        return json!({ "source": source, "name": "Error" });
    };
    let mut line = json!({ "source": source, "name": kind.name });
    if !kind.instance_of.is_empty() {
        line["instanceOf"] = json!(kind.instance_of);
    }
    for (key, value) in kind.fields.iter() {
        line[key.as_str()] = serde_json::from_str(value.get()).unwrap_or_default();
    }
    line
}

/// The line as JavaScript reads it: every number a double, one out of its range null.
fn as_javascript_reads(text: &str) -> Value {
    let text = text.trim();
    match text.bytes().next() {
        Some(b'{') => match serde_json::from_str::<BTreeMap<String, Raw>>(text) {
            Ok(object) => Value::Object(
                object
                    .iter()
                    .map(|(k, v)| (k.clone(), as_javascript_reads(v.get())))
                    .collect(),
            ),
            Err(_) => Value::String(text.to_string()),
        },
        Some(b'[') => match serde_json::from_str::<Vec<Raw>>(text) {
            Ok(list) => Value::Array(list.iter().map(|v| as_javascript_reads(v.get())).collect()),
            Err(_) => Value::String(text.to_string()),
        },
        Some(b'-' | b'0'..=b'9') => match text.parse::<f64>() {
            Ok(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9e18 => json!(f as i64),
            Ok(f) => json!(f),
            Err(_) => Value::Null,
        },
        _ => parse(text).unwrap_or_else(|_| Value::String(text.to_string())),
    }
}

fn field(raw: &str, name: &str) -> String {
    let value: Value = serde_json::from_str(raw).unwrap_or_default();
    value[name].as_str().unwrap_or_default().to_string()
}

impl Steps {
    pub fn stream_prompt(&mut self) -> query::Prompt {
        let (send, items) = mpsc::channel(1);
        self.input = Some(send);
        query::Prompt::Stream(Box::new(Input { items, sent: None }))
    }

    pub async fn start(&mut self, spec: &QuerySpec, options: Options, prompt: query::Prompt) {
        match self.launch(spec, options, prompt).await {
            Ok(q) => {
                self.q = Some(q);
                self.start_reader();
            }
            Err((source, error)) => {
                self.d
                    .record(Channel::Errors, error_line(source, Some(&error)));
                self.r.event("error");
                self.r.done.cancel();
            }
        }
    }

    async fn launch(
        &self,
        spec: &QuerySpec,
        options: Options,
        prompt: query::Prompt,
    ) -> Result<Query, (&'static str, Error)> {
        let host_env = Some(self.d.host.env.clone());
        if spec.entry != "startup" {
            let params = query::Params {
                prompt,
                options,
                host_env,
                spawn: None,
            };
            return query::start(&self.d.life, &self.ctx, params)
                .await
                .map_err(|error| {
                    let source = match error {
                        Error::Option { .. } | Error::SkillName { .. } | Error::Aborted => {
                            "options"
                        }
                        _ => "query",
                    };
                    (source, error)
                });
        }
        let params = query::StartupParams {
            options,
            initialize_timeout: spec.startup_timeout.map(std::time::Duration::from_millis),
            host_env,
            spawn: None,
        };
        let warm = query::startup(&self.d.life, &self.ctx, params)
            .await
            .map_err(|error| ("startup", error))?;
        Ok(warm.query(prompt))
    }

    pub fn start_reader(&self) {
        let Some(q) = self.q.clone() else {
            return;
        };
        let (d, r) = (self.d.clone(), self.r.clone());
        r.state.lock().live = true;
        self.d.life.go("read messages", async move {
            read(&d, &r, q).await;
            let mut state = r.state.lock();
            state.reading = false;
            state.live = false;
            drop(state);
            r.notify();
            r.done.cancel();
        });
    }

    /// Waits for the event's next occurrence, or for the end that rules it out: a call answers whatever ends, and a
    /// callback the query asked before it ended still runs after the end, where the reference ran it at the ask, so a
    /// callback's events end only once every callback returned.
    pub async fn awaited(&self, name: &str) {
        let want = {
            let mut state = self.r.state.lock();
            let count = state.awaited.entry(name.to_string()).or_default();
            *count += 1;
            *count
        };
        if self.r.has_seen(name, want) {
            return;
        }
        let wanted = name.to_string();
        let wake: Wake =
            Box::new(move |state| state.seen.get(&wanted).copied().unwrap_or(0) >= want);
        self.r.park(Some(wake)).await;
        let ended = async {
            match &self.q {
                _ if name.starts_with("call:") => std::future::pending().await,
                Some(q) if name.starts_with("callback:") || name.starts_with("wait:") => {
                    q.settled().await
                }
                _ => {
                    self.r.done.done().await;
                }
            }
        };
        tokio::select! {
            biased;
            () = self.r.until(|state| state.seen.get(name).copied().unwrap_or(0) >= want) => {}
            () = ended => {}
        }
        self.r.unpark();
    }

    async fn step(&mut self, group: &[Step]) -> Result<(), String> {
        let s = &group[0];
        if s.send.is_some() {
            let Some(input) = &self.input else {
                return Err("a send step after the prompt stream ended".to_string());
            };
            let (sent, taken) = oneshot::channel();
            let sends = group.iter().filter_map(|s| s.send.as_ref());
            let messages = sends.map(|send| user_message(send.get())).collect();
            let item = InputItem::Messages(messages, sent);
            if input.send(item).await.is_err() || taken.await.is_err() {
                return Err("the prompt stream is no longer read".to_string());
            }
        } else if let Some(name) = &s.awaited {
            self.awaited(name).await;
        } else if s.call.is_some() {
            self.call(s).await?;
        } else if let Some(name) = &s.release {
            self.d.release(name).await?;
        } else if let Some(label) = &s.resolve {
            self.awaited(&format!("wait:{label}")).await;
            self.r.resolve(label)?;
        } else if s.pause || s.resume {
            self.r.update(|seen| seen.pause(s.pause));
        } else if let Some(end) = &s.end {
            self.end(end).await;
        } else {
            return Err("a step the port does not take".to_string());
        }
        Ok(())
    }

    pub async fn run_step(&mut self, group: &[Step]) -> Result<(), String> {
        self.step(group).await
    }

    async fn end(&mut self, kind: &str) {
        match kind {
            "input" => self.input = None,
            "throw" => {
                if let Some(input) = self.input.take() {
                    let _ = input.send(InputItem::Throw).await;
                }
            }
            "close" => {
                if let Some(q) = &self.q {
                    q.begin_close();
                }
            }
            "abort" => (self.abort)(),
            "return" => self.r.update(|seen| seen.end_return()),
            _ => {}
        }
    }

    pub async fn finish(&mut self) {
        self.input = None;
        self.r.park(None).await;
        self.r.done.done().await;
        self.r.quit.cancel();
        if let Some(q) = &self.q {
            q.settled().await;
        }
    }

    pub async fn abandon(&mut self) {
        self.r.update(|seen| {
            seen.0.paused = false;
            seen.0.returned = true;
        });
        if let Some(q) = &self.q {
            q.close().await;
        }
        self.finish().await;
    }
}

fn tolerant(raw: &str) -> String {
    golang::tolerant_json(raw.as_bytes()).into_owned()
}

async fn read(d: &Arc<Driver>, r: &Arc<Run>, q: Query) {
    let mut messages = q.messages();
    loop {
        r.quiescent().await;
        if r.state.lock().returned {
            q.close().await;
            break;
        }
        let next = messages.next().await;
        let return_now = {
            let mut state = r.state.lock();
            state.reading = true;
            state.pulling = false;
            if matches!(next, Some(Ok(_))) {
                state.taken += 1;
            }
            state.return_next
        };
        let m = match next {
            None => break,
            Some(Err(error)) => {
                r.await_recorded().await;
                d.record(Channel::Errors, error_line("query", Some(&error)));
                r.event("error");
                return;
            }
            Some(Ok(m)) => m,
        };
        let raw = m.raw.get();
        d.record(Channel::Yielded, as_javascript_reads(&tolerant(raw)));
        {
            let mut state = r.state.lock();
            if state.session.is_empty() {
                state.session = field(raw, "session_id");
            }
            if m.frame_type == "system" && m.subtype == "task_started" {
                let task = field(raw, "task_id");
                if !task.is_empty() {
                    state.tasks.push(task);
                }
            }
        }
        r.event(&format!("message:{}", m.frame_type));
        if !m.subtype.is_empty() {
            r.event(&format!("message:{}/{}", m.frame_type, m.subtype));
        }
        if m.frame_type == "result" {
            r.event("result");
        }
        if return_now {
            q.close().await;
            break;
        }
    }
    r.event("end");
}
