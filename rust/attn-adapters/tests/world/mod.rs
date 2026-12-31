//! What the adapters' tests control outside the crate: a daemon that says what it was told, a stand-in for the claude
//! program, and the environment.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test harness exercises runtime, socket, and filesystem primitives directly"
)]
#![expect(
    dead_code,
    reason = "shared test world includes helpers used only by some integration tests"
)]
#![expect(
    clippy::unimplemented,
    reason = "test host double stubs unexercised trait methods"
)]

pub mod clock;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime};

use attn_foundation::command;
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_harness::Error;
use attn_harness::harness::*;
use attn_protocol::{BackgroundTask, InboxRingRecord, PeerTurn, Response, Session};
use attn_rt::{CancelCtx, Clock, Lifetime as Life, golang};
use attn_test_programs::write_program;
use attn_transcript::sessioncost::Observation;
use futures_util::future::{BoxFuture, ready};
use parking_lot::Mutex;
use regex::Regex;
use serde_json::Value;
use tempfile::TempDir;
use tokio::net::UnixListener;
use tokio::sync::{MutexGuard, Notify};

const STAND_IN: &str = include_str!("../../testdata/claude.sh");

/// Healthy waits take milliseconds. No test needs it to pass: it turns a wait for nothing into a failure that says so.
const STUCK: Duration = Duration::from_secs(60);

pub async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    tokio::time::timeout(STUCK, wait)
        .await
        .unwrap_or_else(|_| panic!("waited {STUCK:?} for {what}"))
}

#[derive(Default)]
pub struct Answers {
    pub tools: Option<AgentTools>,
    pub servers: Vec<McpServer>,
    pub configured: String,
    pub executable: String,
    pub login_env: Vec<String>,
}

/// The daemon of one test. It holds the process's environment until the test drops it.
pub struct World {
    pub root: String,
    data: String,
    life: Life,
    clock: Clock,
    pub answers: Mutex<Answers>,
    said: Mutex<Vec<String>>,
    told: Notify,
    reported: Mutex<HashMap<String, Box<dyn FnOnce() + Send>>>,
    dir: TempDir,
    _environment: MutexGuard<'static, ()>,
}

pub async fn world(clock: Clock) -> Arc<World> {
    static ENVIRONMENT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let environment = ENVIRONMENT.lock().await;
    static TEMPORARY: LazyLock<PathBuf> = LazyLock::new(std::env::temp_dir);
    let dir = tempfile::tempdir_in(&*TEMPORARY).unwrap();
    let root = dir.path().canonicalize().unwrap();
    for made in ["home", "data", "tmp"] {
        fs::create_dir(root.join(made)).unwrap();
    }
    let attn = root.join("attn");
    write(&attn, "#!/bin/sh\n", 0o755);
    let variables = [
        ("ATTN_TOOL_HOME", root.join("home")),
        ("TMPDIR", root.join("tmp")),
        ("ATTN_WRAPPER_PATH", attn),
        ("CLAUDE_CONFIG_DIR", PathBuf::new()),
        ("ATTN_HEADLESS_TASKS", "on".into()),
    ];
    for (name, value) in variables {
        unsafe { std::env::set_var(name, value) };
    }
    Arc::new(World {
        data: root.join("data").to_str().unwrap().into(),
        root: root.to_str().unwrap().into(),
        life: Life::new(),
        clock,
        answers: Mutex::default(),
        said: Mutex::default(),
        told: Notify::new(),
        reported: Mutex::default(),
        dir,
        _environment: environment,
    })
}

pub fn write(path: &Path, text: &str, mode: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    write_program(path, text, mode);
}

pub fn shown_error<T, E: std::fmt::Display>(answer: &Result<T, E>) -> String {
    answer
        .as_ref()
        .err()
        .map_or_else(String::new, |err| err.to_string())
}

/// Go words an unreadable JSON value in its own way.
pub fn assert_same_error(rust: &str, go: &str, case: &str) {
    let worded = go.find("json: ").or(go.find("unexpected end of JSON"));
    match worded {
        Some(at) => assert!(rust.starts_with(&go[..at]), "{case}: {rust:?}, not {go:?}"),
        None => assert_eq!(rust, go, "{case}"),
    }
}

impl World {
    pub fn path(&self, name: &str) -> PathBuf {
        Path::new(&self.root).join(name)
    }

    /// Puts the program that plays the steps where the harness's executable is, and returns its folder.
    pub fn stand_in(&self, play: &[String]) -> PathBuf {
        let dir = tempfile::Builder::new()
            .prefix("claude-")
            .tempdir_in(&self.root)
            .unwrap()
            .keep();
        write(&dir.join("claude"), STAND_IN, 0o755);
        write(&dir.join("play"), &(play.join("\n") + "\n"), 0o600);
        self.answers.lock().executable = dir.join("claude").to_str().unwrap().into();
        dir
    }

    pub fn socket(&self) -> String {
        attn_claude_sdk::claudemod::socket_path(&self.data)
    }

    pub fn shown(&self, text: &str) -> String {
        static SCRATCH: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r#"[^"\s]*/attn-(one-shot|model-discovery)-[^"/\s]*"#).unwrap()
        });
        let text = text.replace(&self.socket(), "SOCKET");
        SCRATCH
            .replace_all(&text, "SCRATCH")
            .replace(&self.root, "ROOT")
    }

    fn say(&self, said: String) {
        self.said.lock().push(self.shown(&said));
        self.told.notify_waiters();
    }

    /// What was said since the last call, once there are at least so many lines of it.
    pub async fn said(&self, lines: usize) -> Vec<String> {
        loop {
            let told = self.told.notified();
            let mut told = std::pin::pin!(told);
            told.as_mut().enable();
            if self.said.lock().len() >= lines {
                let mut said = std::mem::take(&mut *self.said.lock());
                said.sort();
                return said;
            }
            if tokio::time::timeout(STUCK, told).await.is_err() {
                panic!(
                    "waited for {lines} lines, and was told {:?}",
                    self.said.lock()
                );
            }
        }
    }

    pub fn report(&self, id: &str) {
        let reported = self.reported.lock().remove(id);
        reported.unwrap()();
    }
}

impl Host for World {
    fn life(&self) -> &Life {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn logf(&self, line: &str) {
        self.say(format!("log|{line}"));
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

    fn data_dir(&self) -> &str {
        &self.data
    }

    fn daemon_socket(&self) -> &str {
        "/run/attn.sock"
    }

    fn plugin_mcp_servers(&self) -> Vec<McpServer> {
        self.answers.lock().servers.clone()
    }

    fn setting<'a>(&'a self, _: &'a Setting) -> BoxFuture<'a, String> {
        Box::pin(ready(self.answers.lock().configured.clone()))
    }

    fn login_env(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(ready(self.answers.lock().login_env.clone()))
    }

    fn terminal_tools<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        Box::pin(ready(self.answers.lock().tools.clone()))
    }

    fn executable_health<'a>(
        &'a self,
        _: &'a str,
        _: Kind,
        _: &'a Executable,
        offered: bool,
    ) -> BoxFuture<'a, Health> {
        Box::pin(ready(Health {
            installation: Installation::Installed,
            offered,
            executable: self.answers.lock().executable.clone(),
            reason: String::new(),
        }))
    }

    fn executable<'a>(
        &'a self,
        _: &'a str,
        _: Kind,
        _: &'a Executable,
        _: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(ready(Ok(self.answers.lock().executable.clone())))
    }

    fn listen_agent_socket<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<UnixListener, Error>> {
        Box::pin(ready(UnixListener::bind(path).map_err(Error::from)))
    }

    fn files(&self) -> &dyn FileConversations {
        unimplemented!()
    }

    fn records(&self) -> &dyn ServerRecords {
        unimplemented!()
    }

    fn notifications(&self) -> &dyn HostNotifications {
        unimplemented!()
    }

    fn profiles(&self) -> &dyn HostProfiles {
        unimplemented!()
    }

    fn approval_rules(&self) -> &dyn HostApprovalRules {
        unimplemented!()
    }

    fn spawn_routing_env(&self) -> Vec<String> {
        unimplemented!()
    }

    fn secret<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a Setting,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unimplemented!()
    }

    fn server_tools<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        unimplemented!()
    }

    fn chat_tools<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        unimplemented!()
    }

    fn invalidate_models<'a>(
        &'a self,
        _: &'a str,
        _: Option<Kind>,
        _: &'a str,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn machines(&self) -> BoxFuture<'_, Result<Vec<Machine>, Error>> {
        unimplemented!()
    }

    fn call_machine<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: Value,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        unimplemented!()
    }

    fn run_in_shell_tile<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: ShellTile<'a>,
        _: &'a str,
    ) -> BoxFuture<'a, ShellRun> {
        unimplemented!()
    }

    fn run_binary<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: &'a [&'a str],
        _: &'a [String],
    ) -> BoxFuture<'a, BinaryRun> {
        unimplemented!()
    }

    fn headless<'a>(
        &'a self,
        _: attn_harness::headless::Task,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Arc<dyn OneShot>, Error>> {
        unimplemented!()
    }

    fn register_cron(&self, _: &str, _: Duration, _: bool, _: CronJob) -> EnqueueNow {
        unimplemented!()
    }

    fn register_client_command(&self, _: &str, _: bool, _: ClientCommand) {
        unimplemented!()
    }

    fn register_socket_command(&self, _: &str, _: SocketCommand) {
        unimplemented!()
    }

    fn register_catalog_command(&self, _: &str, _: command::Handler) {
        unimplemented!()
    }

    fn register_profile_snapshot(&self, _: ProfileSnapshot) -> SnapshotChanged {
        unimplemented!()
    }
}

impl HostSessions for World {
    fn showing(&self, terminal: &str) -> Option<SessionID> {
        (terminal != "hidden").then(|| SessionID::new(format!("session-of-{terminal}")))
    }

    fn channel_up<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(ready(id == "session-of-t1"))
    }

    fn list(&self) -> BoxFuture<'_, Vec<Session>> {
        let session = |id: &str| Session {
            id: SessionID::new(format!("session-of-{id}")),
            agent: if id == "codex" { id } else { "claude" }.into(),
            kind: attn_protocol::SessionKind::Terminal,
            ..Session::default()
        };
        let all = ["t4", "gone", "unwatched", "codex", "far"].map(session);
        Box::pin(ready(all.into()))
    }

    fn remote<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(ready(id == "session-of-far"))
    }

    fn evidence(&self, id: &str) -> Option<SessionEvidence> {
        (id != "session-of-unwatched").then(SessionEvidence::default)
    }

    fn primary_terminal<'a>(&'a self, id: &'a str) -> BoxFuture<'a, TerminalID> {
        let terminal = id.strip_prefix("session-of-").unwrap_or(id);
        Box::pin(ready(TerminalID::new(terminal)))
    }

    fn stop_hook_reported<'a>(
        &'a self,
        terminal: &'a str,
        transcript_path: &'a str,
        running: Vec<BackgroundTask>,
        scheduled: i64,
    ) -> BoxFuture<'a, ()> {
        let running = golang::json(&running).unwrap();
        self.say(format!(
            "stop|{terminal}|{transcript_path}|{running}|{scheduled}"
        ));
        Box::pin(ready(()))
    }

    fn get<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<Session>> {
        unimplemented!()
    }

    fn holder<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, SessionID> {
        unimplemented!()
    }

    fn stored_conversation<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoredConversation> {
        unimplemented!()
    }

    fn conversation_owner<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, SessionID> {
        unimplemented!()
    }

    fn resolve<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, Result<SessionID, Error>> {
        unimplemented!()
    }

    fn lifetime<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<(ID, Kind, Lifetime)>> {
        unimplemented!()
    }

    fn conversation<'a>(&'a self, _: &'a str) -> BoxFuture<'a, String> {
        unimplemented!()
    }

    fn hidden<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn mirror_label<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn launch_info<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, SessionLaunchInfo> {
        unimplemented!()
    }

    fn is_bots_own_chat<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn instructions<'a>(&'a self, _: &'a str, _: bool, _: &'a str) -> BoxFuture<'a, (String, i64)> {
        unimplemented!()
    }

    fn instructions_version<'a>(&'a self, _: &'a str) -> BoxFuture<'a, i64> {
        unimplemented!()
    }

    fn bot_notes<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: BotTold,
    ) -> BoxFuture<'a, (Vec<String>, BotTold)> {
        unimplemented!()
    }

    fn refuse_start<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn reload<'a>(&'a self, _: &'a str, _: u16, _: u16) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn launch_unconfirmed<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn ensure_transcript_watcher<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn finish_usage<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn trace_server_status(&self, _: &str, _: Turn, _: SystemTime) {
        unimplemented!()
    }

    fn begin_launch<'a>(
        &'a self,
        id: &'a str,
        owner: &'a str,
        run: &'a str,
        route: &'a str,
    ) -> BoxFuture<'a, ()> {
        self.say(format!("begin|{id}|{owner}|{run}|{route}"));
        Box::pin(ready(()))
    }

    fn restore_run<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn last_turn<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, u64> {
        unimplemented!()
    }
}

impl HostTerminals for World {
    fn live<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        let live = ["t3", "t4", "unwatched", "codex", "far"].map(TerminalID::new);
        Box::pin(ready(HashSet::from(live)))
    }

    fn local_live<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        unimplemented!()
    }

    fn start<'a>(&'a self, _: &'a CancelCtx, _: TerminalSpec) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn require_startable<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn adopt<'a>(&'a self, _: &'a CancelCtx, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn owned<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn info<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<TerminalInfo>, Error>> {
        unimplemented!()
    }

    fn kill<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: i32,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn remove<'a>(&'a self, _: &'a CancelCtx, _: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn remove_exited<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: Exited,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }
}

impl Events for World {
    fn compaction<'a>(&'a self, session: &'a str, compaction: Compaction) -> BoxFuture<'a, ()> {
        let (input, result) = (compaction.input, compaction.result as i32);
        let reason = compaction.reason;
        self.say(format!("compaction|{session}|{input}|{result}|{reason}"));
        Box::pin(ready(()))
    }

    fn returned<'a>(
        &'a self,
        session: &'a str,
        id: &'a str,
        text: &'a str,
        turn: TurnUse,
    ) -> BoxFuture<'a, ()> {
        self.say(format!("returned|{session}|{id}|{text}|{}", turn as i32));
        Box::pin(ready(()))
    }

    fn settled<'a>(
        &'a self,
        delivery: &'a str,
        ring: InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        self.reported.lock().insert(delivery.into(), done);
        let ring = golang::json(&ring).unwrap();
        let taken_as = taken_as.unwrap_or_default();
        self.say(format!("settled|{delivery}|{ring}|{placed}|{taken_as}"));
        Box::pin(ready(()))
    }

    fn unread<'a>(
        &'a self,
        _: &'a str,
        _: Vec<attn_protocol::ChatUnreadMessage>,
        _: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn reach<'a>(&'a self, session: &'a str, reach: Reach) -> BoxFuture<'a, ()> {
        self.say(format!("reach|{session}|{}|{}", reach.up, reach.reason));
        Box::pin(ready(()))
    }

    fn reloaded<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        self.say(format!("reloaded|{session}"));
        Box::pin(ready(()))
    }

    fn turn<'a>(&'a self, _: &'a Reporter, _: SystemTime, _: TurnEvent) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn compacting<'a>(&'a self, _: &'a Reporter, _: bool, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn prompt<'a>(&'a self, _: &'a Reporter, _: SystemTime, _: Prompt) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn tool<'a>(&'a self, _: &'a str, _: ToolUse) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn usage<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: bool,
        _: Vec<Observation>,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn said<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn replied<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn named<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn moved<'a>(&'a self, _: &'a Reporter, _: Move) -> BoxFuture<'a, Option<Receipt>> {
        unimplemented!()
    }

    fn started(&self, _: StartedConversation) -> BoxFuture<'_, Option<Receipt>> {
        unimplemented!()
    }

    fn model_called<'a>(&'a self, _: &'a str, _: SystemTime, _: ModelCall) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn pick_turn<'a>(&'a self, _: &'a str) -> BoxFuture<'a, attn_harness::harness::PickTurn> {
        unimplemented!()
    }

    fn left<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: Choice,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }
}
