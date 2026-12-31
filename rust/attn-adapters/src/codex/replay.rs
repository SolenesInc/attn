//! Plays recorded scenarios of the shared app-server, and compares what the adapter then does.
#![expect(
    clippy::disallowed_methods,
    reason = "test replay harness runs recorded scenarios directly"
)]
#![expect(
    unused_variables,
    clippy::unimplemented,
    reason = "replay host double stubs unexercised trait methods"
)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::command;
use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::launchenv::active_attn_executable;
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_harness::harness::*;
use attn_harness::{Error, RawJson};
use attn_protocol::{BackgroundTask, InboxRingRecord, PeerTurn, ProfileID, Response, Session};
use attn_rt::golang::duration_string;
use attn_rt::{CancelCtx, Clock, Lifetime as Life, files};
use attn_test_programs::write_program;
use attn_transcript::sessioncost::Observation;
use futures_util::future::BoxFuture;
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message as Frame;
use tokio_tungstenite::{accept_async, client_async};
use tokio_util::sync::CancellationToken;

use super::harness::{CODEX_ID, CODEX_SERVER_TERMINAL_PREFIX, CodexHarness, codex_server_terminal};
use super::hidden::CODEX_LINK_KIND;

/// Passed only when what the test waits for never comes.
const HANG_GUARD: Duration = Duration::from_secs(20);

/// The runs of `codex --version`: a launch reads the installed one in the background, beside its own.
const UNORDERED: &str = "ran";

#[derive(Deserialize)]
struct Step {
    #[serde(rename = "do")]
    does: Value,
    out: Value,
    then: BTreeMap<String, Vec<Value>>,
    #[serde(default)]
    mixed: Vec<String>,
}

/// The outside of the adapter: files, app-servers and terminals, with what was seen of each in its lane.
struct World {
    root: String,
    lanes: Mutex<BTreeMap<String, Vec<Value>>>,
    wrote: Notify,
    servers: Mutex<HashMap<String, CancellationToken>>,
    conns: Mutex<Vec<Conn>>,
    next: Mutex<u64>,
    answers: Mutex<Map<String, Value>>,
    held: Mutex<HashMap<String, watch::Sender<()>>>,
    answering: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
struct Conn {
    number: u64,
    lane: String,
    send: mpsc::UnboundedSender<String>,
    drop: CancellationToken,
}

impl World {
    fn say(&self, lane: &str, what: Value) {
        self.lanes.lock().entry(lane.into()).or_default().push(what);
        self.wrote.notify_one();
    }

    async fn settle(&self, want: usize) -> BTreeMap<String, Vec<Value>> {
        let done = async {
            while self.lanes.lock().values().map(Vec::len).sum::<usize>() < want {
                self.wrote.notified().await;
            }
        };
        let _ = tokio::time::timeout(HANG_GUARD, done).await;
        std::mem::take(&mut *self.lanes.lock())
    }

    fn serve(self: &Arc<Self>, lane: &str, socket: &str, version: &str) {
        let _ = fs::remove_file(socket);
        let listener = UnixListener::bind(socket).unwrap();
        let stop = CancellationToken::new();
        self.servers.lock().insert(lane.into(), stop.clone());
        let (world, lane, version) = (self.clone(), lane.to_string(), version.to_string());
        tokio::spawn(async move {
            loop {
                let stream = tokio::select! {
                    () = stop.cancelled() => return,
                    accepted = listener.accept() => accepted.unwrap().0,
                };
                let (world, lane, version) = (world.clone(), lane.clone(), version.clone());
                tokio::spawn(async move { world.converse(lane, stream, version).await });
            }
        });
    }

    async fn converse(self: Arc<Self>, lane: String, stream: UnixStream, version: String) {
        let Ok(socket) = accept_async(stream).await else {
            return;
        };
        let (mut write, mut read) = socket.split();
        let (send, mut sent) = mpsc::unbounded_channel::<String>();
        let drop = CancellationToken::new();
        let number = {
            let mut next = self.next.lock();
            *next += 1;
            *next
        };
        let mut from = lane.clone();
        loop {
            let frame = tokio::select! {
                () = drop.cancelled() => break,
                Some(text) = sent.recv() => {
                    let _ = write.send(Frame::text(text)).await;
                    continue;
                }
                frame = read.next() => frame,
            };
            let Some(Ok(frame)) = frame else { break };
            let Frame::Text(frame) = frame else { continue };
            let message: Value = serde_json::from_str(&frame).unwrap();
            let (method, params) = (text(&message, "method"), message["params"].clone());
            if method == "initialize" {
                let version = text(&params["clientInfo"], "version");
                if version != "1" {
                    from = format!("tui {version}");
                }
                self.conns.lock().push(Conn {
                    number,
                    lane: lane.clone(),
                    send: send.clone(),
                    drop: drop.clone(),
                });
            }
            if message["id"].is_null() {
                self.say(&from, json!({"told": method}));
                continue;
            }
            self.say(&from, json!({"asked": method, "params": params}));
            let (world, send, version) = (self.clone(), send.clone(), version.clone());
            tokio::spawn(async move {
                let answer = world.answer(&message, &version).await;
                let _ = send.send(answer);
            });
        }
        self.conns.lock().retain(|conn| conn.number != number);
    }

    async fn answer(&self, message: &Value, version: &str) -> String {
        let method = text(message, "method");
        let thread = text(&message["params"], "threadId");
        let reply = {
            let answers = self.answers.lock();
            let own = answers.get(&format!("{method} {thread}"));
            own.or_else(|| answers.get(method)).cloned()
        };
        let held = self.held.lock().get(method).map(watch::Sender::subscribe);
        let mut reply = match method {
            "initialize" => json!({"result": {"userAgent": format!("codex-tui/{version} (test)")}}),
            _ => reply.unwrap_or_else(|| json!({"result": {}})),
        };
        if let Some(mut held) = held {
            let _ = held.changed().await;
        }
        reply["id"] = message["id"].clone();
        reply.to_string()
    }

    fn stop_server(&self, lane: &str) {
        if let Some(stop) = self.servers.lock().remove(lane) {
            stop.cancel();
        }
        self.drop_conns(lane);
    }

    fn drop_conns(&self, lane: &str) {
        for conn in self.conns.lock().iter().filter(|conn| conn.lane == lane) {
            conn.drop.cancel();
        }
    }

    fn install(self: &Arc<Self>, version: &str, refusal: &str) {
        let bin = format!("{}/bin", self.root);
        let (path, socket) = (
            format!("{bin}/codex-{version}"),
            format!("{}/try-{version}", self.root),
        );
        let script = match refusal {
            "" => format!(
                "#!/bin/sh\nwhile [ $# -gt 1 ]; do shift; done\nln -s '{socket}' \"${{1#unix://}}\"\nexec sleep 1000\n"
            ),
            refusal => format!("#!/bin/sh\necho '{refusal}' >&2\nexit 3\n"),
        };
        fs::create_dir_all(&bin).unwrap();
        let copy = format!("{path}.new");
        write_program(&copy, &script, 0o755);
        fs::rename(&copy, &path).unwrap();
        fs::write(format!("{path}.version"), format!("codex-cli {version}")).unwrap();
        let _ = fs::remove_file(format!("{bin}/codex"));
        symlink(&path, format!("{bin}/codex")).unwrap();
        self.serve(&format!("try {version}"), &socket, version);
    }
}

fn text<'v>(from: &'v Value, key: &str) -> &'v str {
    from[key].as_str().unwrap_or_default()
}

/// Hides how long something took, and how many files a process may open.
fn spent(line: &str) -> String {
    let mut words: Vec<&str> = line.split(' ').collect();
    for i in 0..words.len() {
        if words[i].starts_with("elapsed=") {
            words[i] = "elapsed=*";
        }
        if i > 1 && words[i - 1] == "of" && words[i - 2] == "limit" {
            words[i] = "*";
        }
    }
    words.join(" ")
}

fn version_at(binary: &str) -> Option<String> {
    let resolved = fs::canonicalize(binary).ok()?;
    fs::read_to_string(format!("{}.version", resolved.display())).ok()
}

fn number(turn: Turn) -> u8 {
    turn as u8
}

fn by(from: &Reporter) -> &str {
    match from {
        Reporter::Session(id) => id.as_str(),
        Reporter::Terminal(id) => id.as_str(),
    }
}

/// What the daemon has, as a step sets it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Set {
    sessions: Vec<Known>,
    tools: HashMap<String, HashMap<String, String>>,
    plugins: Vec<Plugin>,
    settings: HashMap<String, String>,
    startable: String,
    doctor: String,
    placed: HashMap<String, Value>,
    shell: Shell,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Shell {
    marks: String,
    exit: i32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Plugin {
    name: String,
    url: String,
    headers: BTreeMap<String, String>,
    command: String,
    args: Vec<String>,
    env: BTreeMap<String, String>,
}

impl Plugin {
    fn server(self) -> McpServer {
        McpServer {
            name: self.name,
            url: self.url,
            headers: self.headers,
            command: self.command,
            args: self.args,
            env: self.env,
            ..McpServer::default()
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Known {
    id: SessionID,
    profile: String,
    terminal: String,
    conversation: String,
    dir: String,
    state: String,
    typed: bool,
    hidden: bool,
    cap: i64,
    route: String,
    crew: bool,
    dirs: Vec<String>,
    owns: String,
    evidence: Evidence,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct Evidence {
    turn_open: bool,
    terminal_claims_working: bool,
}

impl Known {
    fn wire(&self) -> Session {
        Session {
            id: self.id.clone(),
            agent: CODEX_ID.into(),
            profile_id: ProfileID::new(&self.profile),
            directory: self.dir.clone().into(),
            state: attn_protocol::SessionState::from_wire(self.state.clone()),
            ..Session::default()
        }
    }
}

struct SharedHost {
    world: Arc<World>,
    life: Life,
    clock: Clock,
    data: String,
    socket: String,
    set: Mutex<Map<String, Value>>,
    live: Mutex<HashMap<TerminalID, String>>,
    views: Mutex<Vec<TerminalView>>,
    offers: Mutex<Vec<Notification>>,
    snapshot: Mutex<Option<ProfileSnapshot>>,
    apps: Mutex<HashMap<String, ClientCommand>>,
    sockets: Mutex<HashMap<String, SocketCommand>>,
}

impl SharedHost {
    fn set(&self) -> Set {
        serde_json::from_value(Value::Object(self.set.lock().clone())).unwrap()
    }

    fn known(&self, is: impl Fn(&Known) -> bool) -> Option<Known> {
        self.set().sessions.into_iter().find(is)
    }

    fn session(&self, id: &str) -> Option<Known> {
        self.known(|known| known.id.as_str() == id)
    }

    fn tools(&self, subject: &str) -> Option<AgentTools> {
        let set = self.set();
        let tools = set.tools.get(subject)?;
        Some(AgentTools {
            url: tools["url"].clone(),
            credential: tools["credential"].clone(),
            name: "attn".into(),
            instructions: tools["instructions"].clone(),
            ..AgentTools::default()
        })
    }

    fn gone(&self, terminal: &str) {
        let was = self.live.lock().remove(terminal).is_some();
        if was && terminal.starts_with(CODEX_SERVER_TERMINAL_PREFIX) {
            self.world.stop_server("server");
        }
    }

    async fn answer_socket(&self, command: &str, message: &Value) -> Response {
        let handler = self.sockets.lock()[command].clone();
        handler(CancelCtx::background(), RawJson::new(message.to_string())).await
    }
}

impl Host for SharedHost {
    fn life(&self) -> &Life {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn logf(&self, line: &str) {
        self.world.say("log", spent(line).into());
    }

    fn events(&self) -> &dyn Events {
        self
    }

    fn sessions(&self) -> &dyn HostSessions {
        self
    }

    fn terminals(&self) -> &dyn HostTerminals {
        self
    }

    fn records(&self) -> &dyn ServerRecords {
        self
    }

    fn profiles(&self) -> &dyn HostProfiles {
        self
    }

    fn files(&self) -> &dyn FileConversations {
        unimplemented!()
    }

    fn notifications(&self) -> &dyn HostNotifications {
        self
    }

    fn approval_rules(&self) -> &dyn HostApprovalRules {
        unimplemented!()
    }

    fn data_dir(&self) -> &str {
        &self.data
    }

    fn daemon_socket(&self) -> &str {
        &self.socket
    }

    fn spawn_routing_env(&self) -> Vec<String> {
        Vec::new()
    }

    fn plugin_mcp_servers(&self) -> Vec<McpServer> {
        self.set().plugins.into_iter().map(Plugin::server).collect()
    }

    fn setting<'a>(&'a self, setting: &'a Setting) -> BoxFuture<'a, String> {
        Box::pin(async {
            self.set()
                .settings
                .get(&*setting.key)
                .cloned()
                .unwrap_or_default()
        })
    }

    fn secret<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        setting: &'a Setting,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unimplemented!()
    }

    fn login_env(&self) -> BoxFuture<'_, Vec<String>> {
        let root = &self.world.root;
        let env = vec![format!("CODEX_HOME={root}/codex"), format!("HOME={root}")];
        Box::pin(async { env })
    }

    fn server_tools<'a>(&'a self, subject: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(async { self.tools(subject) })
    }

    fn terminal_tools<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(async { self.tools(terminal) })
    }

    fn chat_tools<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        unimplemented!()
    }

    fn executable_health<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        offered: bool,
    ) -> BoxFuture<'a, Health> {
        unimplemented!()
    }

    fn executable<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        configured: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async {
            if !configured.is_empty() {
                return Ok(configured.into());
            }
            if self.set().startable == "no codex" {
                return Err("codex is not on your PATH".into());
            }
            Ok(format!("{}/bin/{}", self.world.root, executable.default))
        })
    }

    fn invalidate_models<'a>(
        &'a self,
        id: &'a str,
        kind: Option<Kind>,
        profile: &'a str,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn machines(&self) -> BoxFuture<'_, Result<Vec<Machine>, Error>> {
        Box::pin(async {
            let machine = |id: &str, home| Machine {
                id: format!("{id}-id"),
                name: id.into(),
                home,
            };
            Ok(vec![machine("home", true), machine("studio", false)])
        })
    }

    fn call_machine<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        message: Value,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        Box::pin(async move {
            if message["host"] == "home-id" {
                let answer = self.answer_socket("codex_machine", &message);
                return Ok(answer.await);
            }
            self.world.say("machines", message.clone());
            let action = message["action"].as_str().unwrap_or_default();
            match self.set().placed.get(action) {
                Some(reply) => Ok(serde_json::from_value(reply.clone())?),
                None => Err("studio is offline".into()),
            }
        })
    }

    fn run_in_shell_tile<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        tile: ShellTile<'a>,
        command: &'a str,
    ) -> BoxFuture<'a, ShellRun> {
        Box::pin(async move {
            let ShellTile {
                host,
                profile,
                desktop,
                label,
            } = tile;
            let told = [host, profile, desktop, label, command].join(" | ");
            self.world.say("machines", told.into());
            let Shell { marks, exit } = self.set().shell;
            let ended: Result<(), Error> = match (&marks[..], exit) {
                ("", 0) => Ok(()),
                ("", code) => Err(ShellExitError { code }.into()),
                _ => Err(NoShellMarksError {
                    shell: marks.clone(),
                }
                .into()),
            };
            ShellRun {
                ran: marks.is_empty(),
                ended,
            }
        })
    }

    fn listen_agent_socket<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<UnixListener, Error>> {
        unimplemented!()
    }

    fn run_binary<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        binary: &'a str,
        args: &'a [&'a str],
        _: &'a [String],
    ) -> BoxFuture<'a, BinaryRun> {
        Box::pin(async move {
            let told = [&[binary][..], args].concat().join(" ");
            self.world.say("ran", told.into());
            let ran = |output: String| BinaryRun {
                output: output.into_bytes(),
                ended: Ok(()),
            };
            match (version_at(binary), args[0]) {
                (None, _) => BinaryRun {
                    output: Vec::new(),
                    ended: Err("no such binary".into()),
                },
                (Some(version), "--version") => ran(format!("{version}\n")),
                (_, "doctor") => ran(self.set().doctor),
                _ => ran("updated\n".into()),
            }
        })
    }

    fn headless<'a>(
        &'a self,
        task: attn_harness::headless::Task,
        id: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Arc<dyn OneShot>, Error>> {
        unimplemented!()
    }

    fn register_cron(
        &self,
        kind: &str,
        interval: Duration,
        run_on_start: bool,
        job: CronJob,
    ) -> EnqueueNow {
        let every = duration_string(interval);
        let told = format!("cron {kind} every {every}, on start {run_on_start}");
        self.world.say("host", told.into());
        let (world, kind) = (self.world.clone(), kind.to_string());
        Arc::new(move || {
            world.say("host", format!("enqueue {kind}").into());
            Box::pin(async {})
        })
    }

    fn register_client_command(
        &self,
        command: &str,
        blocks_during_recovery: bool,
        handler: ClientCommand,
    ) {
        self.apps.lock().insert(command.into(), handler);
    }

    fn register_socket_command(&self, command: &str, handler: SocketCommand) {
        self.sockets.lock().insert(command.into(), handler);
    }

    fn register_catalog_command(&self, name: &str, handler: command::Handler) {}

    fn register_profile_snapshot(&self, snapshot: ProfileSnapshot) -> SnapshotChanged {
        *self.snapshot.lock() = Some(snapshot);
        Arc::new(|_| Box::pin(async {}))
    }
}

impl Events for SharedHost {
    fn turn<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        event: TurnEvent,
    ) -> BoxFuture<'a, ()> {
        let TurnEvent {
            turn,
            inferred,
            status,
            detail,
            ..
        } = event;
        let told = json!({"turn": number(turn), "of": by(from), "inferred": inferred, "status": status, "detail": detail});
        self.world.say("events", told);
        Box::pin(async {})
    }

    fn compacting<'a>(
        &'a self,
        from: &'a Reporter,
        active: bool,
        trigger: &'a str,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn prompt<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        prompt: Prompt,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn tool<'a>(&'a self, session: &'a str, used: ToolUse) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn usage<'a>(
        &'a self,
        session: &'a str,
        source: &'a str,
        root: bool,
        observations: Vec<Observation>,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn said<'a>(&'a self, session: &'a str, text: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn replied<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn named<'a>(&'a self, session: &'a str, title: &'a str) -> BoxFuture<'a, ()> {
        self.world
            .say("events", json!({"named": session, "title": title}));
        Box::pin(async {})
    }

    fn moved<'a>(&'a self, from: &'a Reporter, to: Move) -> BoxFuture<'a, Option<Receipt>> {
        let told = json!({"moved": by(from), "to": to.conversation, "path": to.path, "confirmed": to.server_confirmed, "forked": to.forked});
        self.world.say("events", told);
        Box::pin(async { None })
    }

    fn started(&self, _started: StartedConversation) -> BoxFuture<'_, Option<Receipt>> {
        unimplemented!()
    }

    fn compaction<'a>(&'a self, session: &'a str, compaction: Compaction) -> BoxFuture<'a, ()> {
        let Compaction {
            input,
            result,
            reason,
            ..
        } = compaction;
        let told = json!({"compaction": session, "result": result as u8, "input": input, "reason": reason});
        self.world.say("events", told);
        Box::pin(async {})
    }

    fn model_called<'a>(
        &'a self,
        session: &'a str,
        at: SystemTime,
        call: ModelCall,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn returned<'a>(
        &'a self,
        session: &'a str,
        id: &'a str,
        text: &'a str,
        turn: TurnUse,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn settled<'a>(
        &'a self,
        delivery: &'a str,
        ring: InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn unread<'a>(
        &'a self,
        session: &'a str,
        messages: Vec<attn_protocol::ChatUnreadMessage>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn reach<'a>(&'a self, session: &'a str, reach: Reach) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn reloaded<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn pick_turn<'a>(&'a self, _: &'a str) -> BoxFuture<'a, attn_harness::harness::PickTurn> {
        unimplemented!()
    }

    fn left<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        to: Choice,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }
}

impl HostProfiles for SharedHost {
    fn list(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        Box::pin(async { Ok(vec!["p".into(), "q".into()]) })
    }

    fn resolve<'a>(
        &'a self,
        caller: &'a str,
        requested: &'a attn_protocol::ProfileRef,
    ) -> BoxFuture<'a, Result<NamedProfile, Error>> {
        Box::pin(async move {
            match requested.as_str() {
                "nobody" => Err("no profile is called nobody".into()),
                _ => Ok(NamedProfile {
                    id: ProfileID::new("p"),
                    name: "Personal".into(),
                }),
            }
        })
    }
}

impl HostSessions for SharedHost {
    fn list(&self) -> BoxFuture<'_, Vec<Session>> {
        Box::pin(async { self.set().sessions.iter().map(Known::wire).collect() })
    }

    fn reload<'a>(&'a self, id: &'a str, cols: u16, rows: u16) -> BoxFuture<'a, Result<(), Error>> {
        self.world
            .say("sessions", format!("reload {id} {cols}x{rows}").into());
        Box::pin(async { Ok(()) })
    }

    fn launch_unconfirmed<'a>(&'a self, id: &'a str, reason: &'a str) -> BoxFuture<'a, ()> {
        self.world
            .say("sessions", format!("unconfirmed {id}: {reason}").into());
        Box::pin(async {})
    }

    fn showing(&self, terminal: &str) -> Option<SessionID> {
        let known = self.known(|known| known.terminal == terminal)?;
        Some(known.id)
    }

    fn get<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<Session>> {
        Box::pin(async { Some(self.session(id)?.wire()) })
    }

    fn holder<'a>(&'a self, profile: &'a str, conversation: &'a str) -> BoxFuture<'a, SessionID> {
        Box::pin(async move {
            let holds =
                |known: &Known| known.profile == profile && known.conversation == conversation;
            self.known(holds).unwrap_or_default().id
        })
    }

    fn stored_conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoredConversation> {
        unimplemented!()
    }

    fn conversation_owner<'a>(
        &'a self,
        session: &'a str,
        conversation: &'a str,
    ) -> BoxFuture<'a, SessionID> {
        Box::pin(async move {
            let owns = |known: &Known| known.owns == conversation;
            self.known(owns).unwrap_or_default().id
        })
    }

    fn resolve<'a>(
        &'a self,
        reference: &'a str,
        profile: &'a str,
    ) -> BoxFuture<'a, Result<SessionID, Error>> {
        unimplemented!()
    }

    fn lifetime<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<(ID, Kind, Lifetime)>> {
        Box::pin(async {
            let lifetime = match self.session(id)?.typed {
                true => Lifetime::InTerminal,
                false => Lifetime::InServer,
            };
            Some((CODEX_ID.into(), Kind::Terminal, lifetime))
        })
    }

    fn conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, String> {
        Box::pin(async { self.session(id).unwrap_or_default().conversation })
    }

    fn hidden<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async { self.session(id).unwrap_or_default().hidden })
    }

    fn mirror_label<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()> {
        self.world.say("sessions", format!("mirror {id}").into());
        Box::pin(async {})
    }

    fn launch_info<'a>(&'a self, id: &'a str, agent: &'a str) -> BoxFuture<'a, SessionLaunchInfo> {
        Box::pin(async {
            let known = self.session(id).unwrap_or_default();
            SessionLaunchInfo {
                context_cap: known.cap,
                approval_route: ApprovalRoute::read(&known.route),
                attn_remembers: known.crew,
                awareness_dirs: known.dirs,
                ..SessionLaunchInfo::default()
            }
        })
    }

    fn is_bots_own_chat<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn instructions<'a>(
        &'a self,
        id: &'a str,
        agent_tools: bool,
        launch_map: &'a str,
    ) -> BoxFuture<'a, (String, i64)> {
        Box::pin(async move {
            if id.is_empty() {
                return Default::default();
            }
            let told = format!("You are {id}, with tools {agent_tools}.\n{launch_map}");
            (told.trim().into(), 1)
        })
    }

    fn instructions_version<'a>(&'a self, id: &'a str) -> BoxFuture<'a, i64> {
        unimplemented!()
    }

    fn bot_notes<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        id: &'a str,
        told: BotTold,
    ) -> BoxFuture<'a, (Vec<String>, BotTold)> {
        unimplemented!()
    }

    fn refuse_start<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn ensure_transcript_watcher<'a>(&'a self, id: &'a str, path: &'a str) -> BoxFuture<'a, ()> {
        self.world
            .say("sessions", format!("watch {id} {path}").into());
        Box::pin(async {})
    }

    fn stop_hook_reported<'a>(
        &'a self,
        terminal: &'a str,
        transcript_path: &'a str,
        running: Vec<BackgroundTask>,
        scheduled: i64,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn finish_usage<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()> {
        self.world
            .say("sessions", format!("finish usage {id}").into());
        Box::pin(async {})
    }

    fn remote<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn primary_terminal<'a>(&'a self, id: &'a str) -> BoxFuture<'a, TerminalID> {
        unimplemented!()
    }

    fn channel_up<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn evidence(&self, id: &str) -> Option<SessionEvidence> {
        let evidence = self.session(id)?.evidence;
        Some(SessionEvidence {
            turn_open: evidence.turn_open,
            terminal_claims_working: evidence.terminal_claims_working,
            ..SessionEvidence::default()
        })
    }

    fn trace_server_status(&self, id: &str, turn: Turn, at: SystemTime) {
        let told = json!({"session": id, "turn": number(turn)});
        self.world.say("traces", told);
    }

    fn begin_launch<'a>(
        &'a self,
        id: &'a str,
        owner: &'a str,
        run: &'a str,
        route: &'a str,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn restore_run<'a>(&'a self, id: &'a str, run: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn last_turn<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, u64> {
        unimplemented!()
    }
}

impl HostTerminals for SharedHost {
    fn live<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        Box::pin(async { self.live.lock().keys().cloned().collect() })
    }

    fn local_live<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        self.live(ctx)
    }

    fn owned<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async { true })
    }

    fn info<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<Option<TerminalInfo>, Error>> {
        Box::pin(async move {
            match self.live.lock().get(terminal) {
                Some(executable) => Ok(Some(TerminalInfo {
                    running: true,
                    cols: 100,
                    rows: 40,
                    executable: executable.clone(),
                    ..TerminalInfo::default()
                })),
                None => Err(std::io::Error::from(std::io::ErrorKind::NotFound).into()),
            }
        })
    }

    fn kill<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        signal: i32,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.world
            .say("terminals", format!("kill {terminal} {signal}").into());
        self.gone(terminal);
        Box::pin(async { Ok(()) })
    }

    fn remove<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.world
            .say("terminals", format!("remove {terminal}").into());
        self.gone(terminal);
        Box::pin(async { Ok(()) })
    }

    fn remove_exited<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        exited: Exited,
    ) -> BoxFuture<'a, Result<(), Error>> {
        let told = format!("remove exited {terminal}");
        self.world.say("terminals", told.into());
        Box::pin(async { Ok(()) })
    }

    fn start<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        spec: TerminalSpec,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let argv: Vec<_> = spec.argv[..4].iter().chain(&spec.argv[5..]).collect();
            let env = (!spec.env.is_empty()).then_some(&spec.env);
            let told = json!({"start": spec.id, "agent": spec.agent, "label": spec.label, "dir": spec.dir, "executable": spec.executable, "argv": argv, "env": env});
            self.world.say("terminals", told);
            let version = version_at(&spec.executable).ok_or("it has no version")?;
            let version = version.trim_start_matches("codex-cli ").to_string();
            let listen = spec.argv.last().cloned().unwrap_or_default();
            self.world
                .serve("server", listen.trim_start_matches("unix://"), &version);
            self.live.lock().insert(spec.id, spec.executable);
            Ok(())
        })
    }

    /// Answers once the step under way has its answer, so a restart that the step begins cannot end before it.
    fn require_startable<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async {
            let _answered = self.world.answering.lock().await;
            match self.set().startable {
                refusal if refusal.is_empty() => Ok(()),
                refusal => Err(refusal.into()),
            }
        })
    }

    fn adopt<'a>(&'a self, ctx: &'a CancelCtx, terminal: &'a str) -> BoxFuture<'a, ()> {
        self.world
            .say("terminals", format!("adopt {terminal}").into());
        Box::pin(async {})
    }
}

impl ServerRecords for SharedHost {
    fn terminal_views<'a>(
        &'a self,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TerminalView>, Error>> {
        Box::pin(async { Ok(self.views.lock().clone()) })
    }

    fn save_terminal_view(&self, view: TerminalView) -> BoxFuture<'_, Result<(), Error>> {
        let TerminalView {
            terminal,
            kind,
            profile,
        } = &view;
        let told = format!("save {terminal} {kind} {profile}");
        self.world.say("views", told.into());
        self.views.lock().push(view);
        Box::pin(async { Ok(()) })
    }

    fn delete_terminal_view<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        self.world.say("views", format!("delete {terminal}").into());
        self.views
            .lock()
            .retain(|view| view.terminal.as_str() != terminal);
        Box::pin(async { Ok(()) })
    }
}

impl HostNotifications for SharedHost {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Notification>, Error>> {
        Box::pin(async { Ok(self.offers.lock().clone()) })
    }

    fn ensure(&self, offer: Notification) -> BoxFuture<'_, Result<(), Error>> {
        let Notification {
            id,
            kind,
            severity,
            title,
            body,
            trigger,
            impact,
            actions,
            source_kind,
            source_id,
        } = &offer;
        let told = json!({"ensure": id, "kind": kind, "severity": severity, "title": title, "body": body, "trigger": trigger, "impact": impact, "action": actions[0].kind, "label": actions[0].label, "source": format!("{source_kind} {source_id}")});
        self.world.say("notifications", told);
        self.offers.lock().push(offer);
        Box::pin(async { Ok(()) })
    }

    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        self.world.say("notifications", json!({"resolve": id}));
        self.offers.lock().retain(|offer| offer.id != id);
        Box::pin(async { Ok(()) })
    }
}

/// A Codex terminal, connected to the socket that attn gave it.
struct Tui {
    send: mpsc::UnboundedSender<String>,
    replies: Arc<tokio::sync::Mutex<mpsc::UnboundedReceiver<Value>>>,
    hang_up: CancellationToken,
}

struct Player {
    world: Arc<World>,
    host: Arc<SharedHost>,
    adapter: CodexHarness,
    tuis: Mutex<HashMap<String, Tui>>,
    sockets: String,
    _root: tempfile::TempDir,
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sockets);
    }
}

impl Player {
    fn new() -> Arc<Player> {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap().display().to_string();
        let world = Arc::new(World {
            root: root.clone(),
            lanes: Mutex::default(),
            wrote: Notify::new(),
            servers: Mutex::default(),
            conns: Mutex::default(),
            next: Mutex::default(),
            answers: Mutex::default(),
            held: Mutex::default(),
            answering: tokio::sync::Mutex::default(),
        });
        let host = Arc::new(SharedHost {
            world: world.clone(),
            life: Life::new(),
            clock: Clock::default(),
            data: format!("{root}/data"),
            socket: format!("{root}/attn.sock"),
            set: Mutex::default(),
            live: Mutex::default(),
            views: Mutex::default(),
            offers: Mutex::default(),
            snapshot: Mutex::default(),
            apps: Mutex::default(),
            sockets: Mutex::default(),
        });
        let adapter = CodexHarness::new(host.clone());
        Arc::new(Player {
            sockets: adapter.shared.dir(),
            world,
            host,
            adapter,
            tuis: Mutex::default(),
            _root: dir,
        })
    }

    async fn open(&self, name: &str, terminal: &str, version: &str) -> Value {
        let socket = self.adapter.shared.view_socket(terminal);
        let Ok(stream) = UnixStream::connect(&socket).await else {
            return "no connection".into();
        };
        let Ok((socket, _)) = client_async("ws://localhost/rpc", stream).await else {
            return "no connection".into();
        };
        let (mut write, mut read) = socket.split();
        let (send, mut sent) = mpsc::unbounded_channel::<String>();
        let (reply, replies) = mpsc::unbounded_channel();
        let hang_up = CancellationToken::new();
        let (world, screen, hung_up) = (
            self.world.clone(),
            format!("screen {name}"),
            hang_up.clone(),
        );
        tokio::spawn(async move {
            loop {
                let frame = tokio::select! {
                    () = hung_up.cancelled() => break,
                    Some(text) = sent.recv() => {
                        let _ = write.send(Frame::text(text)).await;
                        continue;
                    }
                    frame = read.next() => frame,
                };
                let Some(Ok(frame)) = frame else { break };
                let Frame::Text(frame) = frame else { continue };
                let message: Value = serde_json::from_str(&frame).unwrap();
                if message["method"].is_null() {
                    let _ = reply.send(message);
                    continue;
                }
                let told = json!({"method": message["method"], "params": message["params"]});
                world.say(&screen, told);
            }
            world.say(&screen, "closed".into());
        });
        let tui = Tui {
            send,
            replies: Arc::new(replies.into()),
            hang_up,
        };
        self.tuis.lock().insert(name.into(), tui);
        let info = json!({"clientInfo": {"name": "codex-tui", "version": version}});
        self.ask(name, "initialize", &info).await
    }

    async fn ask(&self, name: &str, method: &str, params: &Value) -> Value {
        let replies = {
            let tuis = self.tuis.lock();
            let call = json!({"id": 1, "method": method, "params": params});
            let _ = tuis[name].send.send(call.to_string());
            tuis[name].replies.clone()
        };
        let Some(reply) = replies.lock().await.recv().await else {
            return "closed".into();
        };
        match reply["error"].is_null() {
            true => json!({"result": reply["result"]}),
            false => json!({"error": reply["error"]}),
        }
    }

    async fn launch(&self, step: &Value) -> Value {
        let own = |key| text(step, key).to_string();
        let reason = match text(step, "reason") {
            "reload" => Reason::Reload,
            "resume" => Reason::Resume,
            _ => Reason::Start,
        };
        let req = LaunchRequest {
            session: SessionID::new(own("session")),
            terminal: TerminalID::new(own("terminal")),
            profile: own("profile"),
            dir: own("dir"),
            conversation: own("conversation"),
            trusted_folder: step["trusted"] == true,
            executable: own("executable"),
            ..LaunchRequest::new(reason, SessionID::default())
        };
        match self.adapter.launch(&CancelCtx::background(), req).await {
            Ok(command) => {
                json!({"argv": command.argv[3..], "executable": command.executable, "login": command.login_shell, "titles": (command.title_signals == Some(TitleKind::Codex)).then_some("codex-titles")})
            }
            Err(err) => json!({"error": err.to_string()}),
        }
    }

    fn conversation(&self, step: &Value) -> (Box<dyn Conversation>, Input) {
        let own = |key| text(step, key).to_string();
        let conversation = self.adapter.conversation(&SessionFacts {
            session: SessionID::new(own("session")),
            harness: CODEX_ID.into(),
            kind: Kind::Terminal,
            profile: own("profile"),
            lifetime: Some(Lifetime::InServer),
            terminal: TerminalID::new(own("terminal")),
            conversation: own("conversation"),
            path: own("path"),
            run: String::new(),
            run_owner: String::new(),
            route: String::new(),
        });
        let input = Input {
            id: own("id"),
            text: own("text"),
            turn: match text(step, "turn") {
                "steer" => TurnUse::Steer,
                "interrupt" => TurnUse::Interrupt,
                _ => TurnUse::Queue,
            },
            ..Input::default()
        };
        (conversation, input)
    }

    async fn play(&self, step: &Value) -> Value {
        let (adapter, shared, world, host) =
            (&self.adapter, &self.adapter.shared, &self.world, &self.host);
        let ctx = CancelCtx::background();
        let (terminal, session, profile) = (
            text(step, "terminal"),
            text(step, "session"),
            text(step, "profile"),
        );
        match text(step, "do") {
            "set" => host
                .set
                .lock()
                .extend(step["values"].as_object().unwrap().clone()),
            "install" => world.install(text(step, "version"), text(step, "refusal")),
            "answer" => world
                .answers
                .lock()
                .extend(step["answers"].as_object().unwrap().clone()),
            "write" => {
                let path = format!("{}/{}", world.root, text(step, "file"));
                fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
                fs::write(path, text(step, "text")).unwrap();
            }
            "start" => adapter.start(&ctx).await.unwrap(),
            "launch" => return self.launch(step).await,
            "open" => {
                let name = match text(step, "name") {
                    "" => terminal,
                    name => name,
                };
                return self.open(name, terminal, text(step, "version")).await;
            }
            "ask" => {
                return self
                    .ask(text(step, "name"), text(step, "method"), &step["params"])
                    .await;
            }
            "hang up" => self.tuis.lock()[text(step, "name")].hang_up.cancel(),
            "say" => {
                let told = json!({"method": step["method"], "params": step["params"]}).to_string();
                for conn in world.conns.lock().iter() {
                    let _ = conn.send.send(told.clone());
                }
            }
            does @ ("exited" | "server exits") => {
                if does == "server exits" {
                    host.gone(terminal);
                }
                let exited = Exited {
                    code: 1,
                    ..Exited::default()
                };
                adapter
                    .terminal(terminal, TerminalEvent::Exited(exited))
                    .await;
            }
            "server drops" => world.drop_conns("server"),
            "dropped" => adapter.terminal(terminal, TerminalEvent::Dropped).await,
            "handed" => {
                let profile = profile.into();
                adapter
                    .terminal(terminal, TerminalEvent::Handed { profile })
                    .await;
            }
            "restarting" => adapter.terminal(terminal, TerminalEvent::Restarting).await,
            "deliver" => {
                let (conversation, input) = self.conversation(step);
                return custody(conversation.deliver(&ctx, input).await);
            }
            "compact" => {
                let (conversation, input) = self.conversation(step);
                return custody(conversation.compact(&ctx, input).await);
            }
            "end" => {
                let ending = Ending {
                    session: SessionID::new(session),
                    profile: profile.into(),
                    released: text(step, "released").into(),
                    keeps_log: false,
                };
                adapter.end(&ctx, ending).await;
            }
            "rename" => adapter.rename(session, text(step, "label")).await,
            "setting" => adapter.setting_changed(text(step, "key")).await,
            "released" => adapter.released(profile, Released::SessionEnded).await,
            "app" => {
                let handler = host.apps.lock()[text(step, "command")].clone();
                let message = RawJson::new(step["message"].to_string());
                let answer = handler(profile.into(), message).await.unwrap();
                return timeless(serde_json::from_str(answer.text()).unwrap());
            }
            "socket" => {
                let answer = host
                    .answer_socket(text(step, "command"), &step["message"])
                    .await;
                return timeless(serde_json::to_value(&answer).unwrap());
            }
            "identify" => {
                let meta = RawJson::new(step["meta"].to_string());
                let told = adapter.identify_call(text(step, "subject"), &meta).await;
                let refusal = told.refusal.map(|refusal| json!({"Code": refusal.code, "Message": refusal.message, "Fix": refusal.fix}));
                return json!({"session": told.session, "who": told.who, "refusal": refusal});
            }
            "caller" => {
                let told = adapter.resolve_caller(text(step, "caller")).await;
                let ours = told.is_some();
                let told = told.unwrap_or_default();
                return json!({"session": told.session, "view": told.view, "profile": told.profile, "ours": ours});
            }
            "state" => {
                let changed = host.snapshot.lock().as_ref().unwrap().changed.clone();
                let message = changed(profile.into()).await;
                return timeless(serde_json::from_str(message.text()).unwrap());
            }
            "check working" => shared.check_working(session).await,
            "check for updates" => return said(shared.run_update_check(&ctx).await),
            "admit" => {
                let conversation = ConversationRef {
                    profile: profile.into(),
                    id: text(step, "conversation").into(),
                    ..ConversationRef::default()
                };
                return said(adapter.admit(&conversation).await);
            }
            "running" => {
                fs::create_dir_all(&self.sockets).unwrap();
                fs::set_permissions(&self.sockets, fs::Permissions::from_mode(0o700)).unwrap();
                let version = text(step, "version");
                world.serve("server", &shared.server(profile).state.socket, version);
                let executable = format!("{}/bin/codex-{version}", world.root);
                host.live
                    .lock()
                    .insert(codex_server_terminal(profile), executable);
            }
            "viewed" => {
                host.live
                    .lock()
                    .insert(TerminalID::new(terminal), "/bin/true".into());
                host.views.lock().push(TerminalView {
                    terminal: TerminalID::new(terminal),
                    kind: CODEX_LINK_KIND.into(),
                    profile: profile.into(),
                });
            }
            "recover" => {
                adapter.recover(&ctx, RecoverPoint::Processes).await;
                adapter.recover(&ctx, RecoverPoint::Views).await;
            }
            "stop" => {
                host.life.end();
                adapter.stop().await;
            }
            other => panic!("no step is called {other}"),
        }
        Value::Null
    }
}

fn said(ended: Result<(), Error>) -> Value {
    ended.err().map(|err| err.to_string()).into()
}

fn custody(custody: Custody) -> Value {
    json!({"outcome": custody.outcome as u8, "reason": custody.reason, "took": custody.took_as as u8})
}

fn timeless(mut message: Value) -> Value {
    for state in ["/shared_codex", "/codex_status_result/shared_codex"] {
        let Some(state) = message.pointer_mut(state).and_then(Value::as_object_mut) else {
            continue;
        };
        if state.remove("force_at").is_some() && state["restart"] != "restarting" {
            state.insert("force_at".into(), "*".into());
        }
    }
    message
}

async fn replay(scenario: &str) {
    let go = include_str!("../../testdata/codex_shared.json");
    let mut go: HashMap<String, Vec<Step>> = serde_json::from_str(go).unwrap();
    let steps = go.remove(scenario).unwrap();
    let player = Player::new();
    let attn = files::outside(active_attn_executable).await;
    let mut waiting: HashMap<String, JoinHandle<Value>> = HashMap::new();
    let mut wrong = Vec::new();
    let hash = regex::Regex::new("sha256:[0-9a-f]{64}").unwrap();
    for (at, step) in steps.into_iter().enumerate() {
        let does = step.does.to_string().replace("{root}", &player.world.root);
        let does: Value = serde_json::from_str(&does).unwrap();
        let playing = async {
            if let Some(name) = does["await"].as_str() {
                return waiting.remove(name).unwrap().await.unwrap();
            }
            if let Some(name) = does["as"].as_str() {
                let (player, does) = (player.clone(), does.clone());
                let answer = tokio::spawn(async move { player.play(&does).await });
                waiting.insert(name.into(), answer);
                return Value::Null;
            }
            let _answering = player.world.answering.lock().await;
            player.play(&does).await
        };
        let out = tokio::time::timeout(HANG_GUARD, playing).await;
        let out = out.unwrap_or_else(|_| "it never answered".into());
        let want = step.then.values().map(Vec::len).sum();
        let then = player.world.settle(want).await;
        let ours = json!({"out": out, "then": then}).to_string();
        let ours = hash.replace_all(&ours, "sha256:*");
        let ours = ours
            .replace(&player.sockets, "{sockets}")
            .replace(&player.world.root, "{root}")
            .replace(&attn, "{attn}")
            .replace(
                "into an object",
                "into Go value of type map[string]interface {}",
            );
        let mut ours: Value = serde_json::from_str(&ours).unwrap();
        let mut theirs = json!({"out": step.out, "then": step.then});
        for then in [&mut ours["then"], &mut theirs["then"]] {
            for lane in step.mixed.iter().map(String::as_str).chain([UNORDERED]) {
                if let Some(lines) = then.get_mut(lane).and_then(Value::as_array_mut) {
                    lines.sort_by_key(Value::to_string);
                }
            }
        }
        if ours != theirs {
            wrong.push(format!(
                "step {at}: {}\nRust {ours:#}\nGo {theirs:#}",
                step.does
            ));
        }
    }
    player.host.life.end();
    player.adapter.stop().await;
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

#[tokio::test]
async fn a_terminal_that_ends_while_its_view_opens_leaves_no_view() {
    let player = Player::new();
    let shared = &player.adapter.shared;
    let ahead = shared.opening.lock().await;
    let mut opening = Box::pin(shared.open_view("t-one", "p"));
    assert!(futures_util::poll!(&mut opening).is_pending());
    let mut ending = Box::pin(player.adapter.terminal("t-one", TerminalEvent::Dropped));
    assert!(futures_util::poll!(&mut ending).is_pending());
    drop(ahead);
    let (opened, ()) = tokio::join!(opening, ending);
    opened.unwrap();
    assert!(shared.view("t-one").is_none() && player.host.views.lock().is_empty());
    assert!(!Path::new(&shared.view_socket("t-one")).exists());
}

#[tokio::test]
async fn a_start_ends_when_the_daemon_stops() {
    let player = Player::new();
    player.world.install("0.164.0", "");
    let running = json!({"do": "running", "profile": "p", "version": "0.164.0"});
    player.play(&running).await;
    player.host.life.end();
    let delivering = json!({"do": "deliver", "session": "one", "profile": "p", "conversation": "c1", "text": "late"});
    let told = tokio::time::timeout(HANG_GUARD, player.play(&delivering)).await;
    let reason = "deliver to shared Codex conversation c1: daemon stopping";
    assert_eq!(told.unwrap()["reason"], reason);
}

macro_rules! scenarios {
    ($($name:ident = $scenario:literal;)*) => {$(
        #[tokio::test]
        async fn $name() {
            replay($scenario).await;
        }
    )*};
}

scenarios! {
    a_codex_terminal_talks_through_attn_as_in_go = "a terminal";
    plugins_and_starting_servers_are_handled_as_in_go = "plugins and startup";
    attns_own_words_reach_a_conversation_as_in_go = "attn's own words";
    a_compaction_is_asked_of_the_shared_server_as_in_go = "compaction";
    the_shared_server_restarts_as_in_go = "restarts";
    codex_is_updated_as_in_go = "updates";
    an_earlier_daemons_server_is_taken_up_as_in_go = "an earlier daemon's";
}
