use std::fs::{self, Permissions};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use attn_protocol::go_values::CLIENT_KIND_NATIVE_APP;
use attn_protocol::{
    ClientHelloMessage, PROTOCOL_VERSION, Session, SessionPlacement, SpawnResultMessage,
    SpawnSessionMessage,
};
use attn_test_programs::write_program;
use jiff::Timestamp;
use serde_json::{Value, json};
use tempfile::TempDir;
use uuid::Uuid;

use crate::agents::{self, Agents, Dirs, Run, Transcript};
use crate::app::App;
use crate::client::Client;
use crate::clock::Clock;
use crate::daemon::{Daemon, end_hosts};
use crate::faults::{Fault, Faults};
use crate::pauses::{Pause, Pauses};
use crate::providers::Providers;
use crate::terminals::Terminals;

/// Nothing listens there.
const NOWHERE: &str = "http://127.0.0.1:1";

const IN_SESSIONS: &str = "ATTN_CHATS_IN_SESSIONS";

const LOGIN_SHELL: &str = "#!/bin/sh\n[ \"$1\" = -l ] && shift\nexec /bin/sh \"$@\"\n";

/// The built programs, by the variables with which `scripts/testworld.sh` and the Go tests name them.
struct Programs {
    attn: PathBuf,
    attnd: PathBuf,
    pty_host: PathBuf,
    fake_agent: PathBuf,
    fake_pty_host: PathBuf,
}

static PROGRAMS: LazyLock<Programs> = LazyLock::new(|| {
    let named = |variable: &str| {
        let path = std::env::var(variable);
        PathBuf::from(path.unwrap_or_else(|_| {
            panic!("{variable} is not set: run the test with scripts/testworld.sh <test name>")
        }))
    };
    let attn = named("ATTN_E2E_BIN");
    Programs {
        attnd: attn.with_file_name("attnd"),
        attn,
        pty_host: named("ATTN_TEST_PTY_HOST"),
        fake_agent: named("ATTN_FAKEAGENT_BIN"),
        fake_pty_host: named("ATTN_FAKE_PTY_HOST_BIN"),
    }
});

static SNAPSHOT_FORMAT: LazyLock<String> = LazyLock::new(|| {
    let mut attn = Command::new(&PROGRAMS.attn);
    let told = attn
        .env_clear()
        .args(["version", "--json"])
        .output()
        .unwrap();
    let build: Value = serde_json::from_slice(&told.stdout).unwrap();
    build["snapshotFormat"].as_str().unwrap().into()
});

/// One daemon in a folder of its own, with everything that it can reach.
///
/// The daemon gets no variable of the test's own environment, so the tests of one program run side by side. Its folder is
/// open to its owner alone, because the daemon refuses to put its sockets in any other, and HOME is a second folder
/// outside it. When the world is dropped it stops the daemon and ends every terminal. After a test that passed it also
/// fails for an agent that reported an error and for an armed pause point that nothing reached.
pub struct World {
    daemon: Option<Daemon>,
    apps: Vec<App>,
    vars: Vec<(String, String)>,
    listener: TcpListener,
    clock: Clock,
    pauses: Pauses,
    faults: Faults,
    agents: Agents,
    terminals: Option<Terminals>,
    root: TempDir,
    _home: TempDir,
    providers: Option<Providers>,
}

impl World {
    /// A world whose terminals run stand-ins of the harnesses. The start of any other agent fails the test.
    pub fn new(harnesses: &[&str]) -> World {
        World::start_with(harnesses, false, &[])
    }

    /// The same, with each chat kept in a session file of its own and not in the chat log.
    pub fn with_chats_in_sessions(harnesses: &[&str]) -> World {
        World::start_with(harnesses, false, &[(IN_SESSIONS, "1")])
    }

    pub(crate) fn keeps_chats_in_sessions(&self) -> bool {
        self.vars.iter().any(|(name, _)| name == IN_SESSIONS)
    }

    /// A world whose terminals run nothing. The fake PTY host lists `probe_child` among its capabilities and echoes what
    /// the daemon types at a probe, because the daemon tries each host out this way before it uses it.
    pub fn with_fake_terminals() -> World {
        World::start_with(&[], true, &[])
    }

    pub fn with_attnx_providers() -> World {
        let providers = Providers::serve();
        let url = providers.url();
        let mut world = World::start_with(&["attnx"], false, &[("ATTN_ATTNX_TEST_SERVER", &url)]);
        world.providers = Some(providers);
        world
    }

    pub fn refuse_opencode(&self, refused: bool) {
        self.providers.as_ref().unwrap().refuse_opencode(refused);
    }

    fn start_with(harnesses: &[&str], fake_terminals: bool, more: &[(&str, &str)]) -> World {
        let (root, home) = (folder(), folder());
        let data = root.path().join("data");
        let (bin, tool_home) = (data.join("bin"), data.join("toolhome"));
        for folder in [&bin, &tool_home] {
            fs::create_dir_all(folder).unwrap();
        }
        let dirs = Dirs {
            control: data.join("fakeagent.sock"),
            tool_home: tool_home.clone(),
            trusted: vec![data.clone(), root.path().join("work")],
        };
        let attn = (!harnesses.is_empty()).then_some(PROGRAMS.attn.as_path());
        agents::install(&bin, &PROGRAMS.fake_agent, attn, harnesses, &dirs);
        write_program(bin.join("login-shell"), LOGIN_SHELL, 0o555);

        let clock = Clock::listen(&data.join("clock.sock"));
        let pauses = Pauses::listen(&data.join("pause.sock"));
        let faults = Faults::listen(&data.join("fault.sock"));
        let agents = Agents::listen(&dirs.control, &clock);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut vars = vars_of(root.path(), home.path(), &listener);
        vars.extend(
            more.iter()
                .map(|&(name, value)| (name.into(), value.into())),
        );
        let mut set = |name: &str, value: &Path| {
            vars.push((name.into(), value.to_str().unwrap().into()));
        };
        let terminals = fake_terminals.then(|| {
            let socket = data.join("terminals.sock");
            set("ATTN_PTY_HOST_BINARY", &PROGRAMS.fake_pty_host);
            set("ATTN_FAKE_PTY_SOCK", &socket);
            Terminals::listen(&socket, &SNAPSHOT_FORMAT, &clock)
        });
        if terminals.is_none() {
            set("ATTN_PTY_HOST_BINARY", &PROGRAMS.pty_host);
        }
        let mut world = World {
            daemon: None,
            apps: Vec::new(),
            vars,
            listener,
            clock,
            pauses,
            faults,
            agents,
            terminals,
            root,
            _home: home,
            providers: None,
        };
        world.start();
        world
    }

    pub(crate) fn data(&self) -> PathBuf {
        self.root.path().join("data")
    }

    fn pid(&self) -> u32 {
        self.daemon.as_ref().expect("a running daemon").pid
    }

    /// Starts the daemon again after a crash or a stop.
    pub fn start(&mut self) {
        self.start_with_vars(&[]);
    }

    fn start_with_vars(&mut self, more: &[(String, String)]) {
        assert!(self.daemon.is_none(), "the daemon runs already");
        self.pauses.begin_run();
        let vars = [&self.vars, more].concat();
        let daemon = Daemon::start(&PROGRAMS.attnd, &self.data(), &vars, &self.listener);
        self.daemon = Some(daemon);
    }

    /// Stops the daemon. The terminals and the agents of chats live on, and [`World::start`] starts the next daemon.
    pub fn stop(&mut self) {
        self.pauses.release_all();
        self.settle();
        self.close_apps();
        self.daemon.take().expect("a running daemon").stop();
        self.faults.end_run();
    }

    /// Restarts the daemon so that it kills itself when it reaches the crash point, one that the daemon passes to
    /// `crashpoint::at`. Follow the step that leads there with [`World::await_crash`].
    pub fn restart_crashing_at(&mut self, point: &str) {
        self.stop();
        self.start_with_vars(&[("ATTN_CRASH_AT".into(), point.into())]);
    }

    /// Waits until the daemon has died at its crash point. The terminals live on, and [`World::start`] starts the next
    /// daemon.
    pub fn await_crash(&mut self) {
        let daemon = self.daemon.take().expect("a running daemon");
        daemon.await_crash();
        self.close_apps();
        self.faults.end_run();
    }

    /// Holds the first process that reaches the pause point in each run of the daemon. The point must be reached before
    /// the test ends. To hold a step of the daemon's start, arm its point and then restart.
    pub fn pause_at(&self, point: &str) -> Pause {
        self.pauses.arm(point, false)
    }

    /// Holds a process each time it reaches the pause point.
    pub fn pause_every(&self, point: &str) -> Pause {
        self.pauses.arm(point, true)
    }

    /// Puts a failure of `attn-foundation`'s `faultpoint`, such as `database-commits`, in force in the running daemon.
    pub fn refuse(&self, fault: &str) -> Fault {
        self.faults.put_in_force(fault)
    }

    fn close_apps(&mut self) {
        for app in self.apps.drain(..) {
            app.close();
        }
    }

    pub fn restart(&mut self) {
        self.stop();
        self.start();
    }

    /// A folder of the person's own, beside attn's data.
    pub fn path(&self, name: &str) -> PathBuf {
        self.root.path().join("work").join(name)
    }

    pub fn client(&self) -> Client {
        Client {
            socket: self.data().join("attn.sock"),
        }
    }

    pub fn app(&mut self) -> App {
        let app = self.connect(None);
        let speaks = app.initial.protocol_version.as_deref();
        assert_eq!(speaks, Some(PROTOCOL_VERSION), "the daemon's protocol");
        self.apps.push(app.clone());
        app
    }

    fn connect(&self, profile: Option<String>) -> App {
        let token = fs::read_to_string(self.data().join("client-token")).unwrap();
        let hello = ClientHelloMessage {
            client_kind: CLIENT_KIND_NATIVE_APP.into(),
            version: format!("protocol-{PROTOCOL_VERSION}"),
            capabilities: vec!["binary_pty_output".into(), "kitty_images".into()],
            client_token: Some(token.trim().into()),
            app_version: Some("0.0.0-testworld".into()),
            app_channel: Some("source".into()),
            app_pid: Some(std::process::id().into()),
            profile_id: profile,
            ..ClientHelloMessage::new()
        };
        App::connect(&self.listener.local_addr().unwrap().to_string(), &hello)
    }

    pub fn spawn(
        &self,
        app: &App,
        harness: &str,
        cwd: &Path,
        with: impl FnOnce(&mut SpawnSessionMessage),
    ) -> String {
        fs::create_dir_all(cwd).unwrap();
        let mut spawn = SpawnSessionMessage {
            id: Uuid::new_v4().to_string(),
            agent: harness.into(),
            cwd: cwd.to_str().unwrap().into(),
            profile_id: app.selected_profile(),
            placement: Some(SessionPlacement::default()),
            cols: 100,
            rows: 30,
            ..SpawnSessionMessage::new()
        };
        with(&mut spawn);
        let spawned: SpawnResultMessage =
            app.request(&spawn, "spawn_result", |result: &SpawnResultMessage| {
                result.id == spawn.id
            });
        assert!(spawned.success, "spawn {harness}: {:?}", spawned.error);
        spawned.id
    }

    /// The terminal that shows the session, as an app that connects now sees it.
    pub fn terminal(&self, session: &str) -> String {
        let mut sessions = self.client().query().into_iter();
        let profile = sessions.find(|listed| listed.id == session);
        let profile = profile.map(|listed: Session| listed.profile_id);
        let app = self.connect(profile.filter(|profile| !profile.is_empty()));
        let terminal = app.terminal(session);
        app.close();
        self.clock.hold_until_app_dropped(self.pid(), &app.address);
        terminal
    }

    /// The fake terminal that shows the session.
    pub fn fake_terminal(&self, session: &str) -> String {
        let terminal = self.terminal(session);
        let terminals = self.terminals.as_ref().expect("fake terminals");
        assert!(terminals.holds(&terminal), "no terminal {terminal}");
        terminal
    }

    /// The next start of a stand-in agent in the session's terminal, ready for input. A Claude takes input once the daemon
    /// holds its mod's poll. The poll shows only on the clock's socket, as the receipts `claude-mod-waiting:` and
    /// `claude-mod-away:`, so this waits for it there.
    pub fn launched(&self, session: &str) -> Run {
        self.agents.launched(&self.terminal(session))
    }

    /// Returns once the agent of a chat has read a prompt with the words.
    pub fn await_chat_prompt(&self, words: &str) {
        self.agents.await_chat_prompt(words);
    }

    pub fn claude_transcript(&self, cwd: &Path, conversation: &str) -> Transcript {
        Transcript::of(&self.data().join("toolhome"), cwd, conversation)
    }

    /// The daemon's clock reading.
    pub fn now(&self) -> Timestamp {
        self.clock.now(self.pid())
    }

    /// Moves the daemon's clock once the daemon has settled, and returns once it has again.
    pub fn advance(&self, by: Duration) {
        self.settle();
        self.clock.advance(by);
        self.settle();
    }

    /// Moves the daemon's clock that many times, each time once the daemon has armed the timer again. For a timer that
    /// waits on an agent, which a settle does not wait for.
    pub fn advance_each_time_armed(&self, timer: &str, by: Duration, times: usize) {
        let mut armings = 0;
        for _ in 0..times {
            self.clock.await_armed_since(timer, armings);
            armings = self.clock.armings();
            self.advance(by);
        }
    }

    /// Returns once the daemon has done all that it can without the test, and each app holds what it was sent.
    pub fn settle(&self) {
        self.sync_apps();
        self.clock.await_idle();
        self.sync_apps();
    }

    fn sync_apps(&self) {
        for app in &self.apps {
            app.sync();
        }
    }

    fn end_the_daemon(&mut self) {
        self.pauses.release_all();
        self.agents.finish_launches();
        if self.daemon.is_some() {
            self.stop();
        }
    }

    fn end_what_the_daemon_left(&self) {
        match &self.terminals {
            Some(terminals) => terminals.close(),
            None => end_hosts(&self.data()),
        }
    }

    fn end_the_daemon_after_failure(&mut self) {
        for log in ["daemon.log", "daemon.stderr"] {
            let text = fs::read_to_string(self.data().join(log)).unwrap_or_default();
            let lines: Vec<_> = text.lines().collect();
            let tail = lines[lines.len().saturating_sub(80)..].join("\n");
            eprintln!("{log}:\n{tail}");
        }
        self.pauses.release_all();
        self.close_apps();
        if let Some(daemon) = self.daemon.take() {
            daemon.stop();
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let failed = std::thread::panicking();
        let daemon = catch_unwind(AssertUnwindSafe(|| {
            if failed {
                self.end_the_daemon_after_failure();
            } else {
                self.end_the_daemon();
            }
        }));
        self.daemon = None;
        let left = catch_unwind(AssertUnwindSafe(|| self.end_what_the_daemon_left()));
        if failed {
            return;
        }
        for ended in [daemon, left] {
            if let Err(why) = ended {
                resume_unwind(why);
            }
        }
        self.agents.await_gone();
        self.pauses.assert_all_reached();
    }
}

/// A Unix socket's path has room for 108 bytes, so the folder is not under a long TMPDIR.
fn folder() -> TempDir {
    let owner_only = Permissions::from_mode(0o700);
    let mut folder = tempfile::Builder::new();
    let folder = folder.prefix("attn-w-").permissions(owner_only);
    folder.tempdir_in("/tmp").unwrap()
}

fn vars_of(root: &Path, home: &Path, listener: &TcpListener) -> Vec<(String, String)> {
    let data = root.join("data");
    let bin = data.join("bin");
    let path = |path: PathBuf| path.to_str().unwrap().to_string();
    let program = |name: &str| path(bin.join(name));
    let calm = json!({
        "Capacity": {"Cores": 4, "Memory": 64_000_000_000_u64, "OS": "", "Arch": ""},
        "BusyCores": 0, "Window": 0, "Load1": 0, "MemoryAvailable": 32_000_000_000_u64,
        "Pressure": {"CPU": 0, "Memory": 0, "IO": 0, "MemoryLevel": ""},
        "Disks": null,
    });
    let vars = [
        ("HOME", path(home.into())),
        ("USER", "wire".into()),
        ("LANG", "C.UTF-8".into()),
        ("PATH", format!("{}:/usr/bin:/bin", bin.display())),
        ("SHELL", program("login-shell")),
        ("PROMPT_COMMAND", ":".into()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".into()),
        ("GIT_CONFIG_NOSYSTEM", "1".into()),
        ("SSH_AUTH_SOCK", String::new()),
        ("ATTN_DATA_DIR", path(data.clone())),
        ("ATTN_HARNESS_DATA_DIR", path(root.into())),
        ("ATTN_HARNESS_NOTEBOOK_ROOT", path(data.join("notebook"))),
        ("ATTN_HARNESS_NOTEBOOK_WATCH_DELAY", "20ms".into()),
        ("ATTN_HARNESS_NOTEBOOK_PROGRESS_INTERVAL", "20ms".into()),
        (
            "ATTN_WS_PORT",
            listener.local_addr().unwrap().port().to_string(),
        ),
        ("ATTN_STEP_CLOCK_SOCK", path(data.join("clock.sock"))),
        ("ATTN_PAUSE_AT", "*".into()),
        ("ATTN_PAUSE_SOCK", path(data.join("pause.sock"))),
        ("ATTN_FAULT_SOCK", path(data.join("fault.sock"))),
        ("ATTN_PTY_SKIP_STARTUP_PROBE", "1".into()),
        ("ATTN_MOCK_GH_URL", NOWHERE.into()),
        ("ATTN_CLIENT_TOKEN", String::new()),
        ("ATTN_HEADLESS_TASKS", "off".into()),
        ("ATTN_ANALYTICS_INGEST_URL", String::new()),
        ("ATTN_CLOUD_URL", NOWHERE.into()),
        ("ATTN_TYPESAFE_URL", NOWHERE.into()),
        ("ATTN_BROUT_LISTEN", "127.0.0.1:0".into()),
        ("ATTN_CODE_NAVIGATION_PATH", String::new()),
        ("ATTN_TEST_KEYCHAIN", "none".into()),
        ("ATTN_TEST_MACHINE_VITALS", calm.to_string()),
        ("ATTN_ATTNX_LATEST_RELEASE", format!("{NOWHERE}/attnx.json")),
        ("ATTN_ATTNX_TEST_SERVER", NOWHERE.into()),
        ("ATTN_SUBMIT_DELAY", "150ms".into()),
        ("ATTN_INPUT_PLACEMENT_WINDOW", "5s".into()),
        ("ATTN_TOOL_HOME", path(data.join("toolhome"))),
        ("CODEX_HOME", path(data.join("toolhome/.codex"))),
        ("ATTN_WRAPPER_PATH", program("attn")),
        ("ATTN_CLAUDE_EXECUTABLE", program("claude")),
        ("ATTN_CODEX_EXECUTABLE", program("codex")),
        ("ATTN_CLAUDE_CHAT_EXECUTABLE", program("claude")),
        ("ATTN_CODEX_CHAT_EXECUTABLE", program("codex-acp")),
        ("ATTN_AGY_CHAT_EXECUTABLE", program("agy")),
        ("ATTN_OPENCODE_CHAT_EXECUTABLE", program("opencode")),
        ("ATTN_OPENCODE_EXECUTABLE", program("opencode")),
        ("ATTN_PI_CHAT_EXECUTABLE", program("pi-acp")),
        ("ATTN_ATTNX_CHAT_EXECUTABLE", program("attnx")),
    ];
    vars.map(|(name, value)| (name.into(), value)).into()
}
