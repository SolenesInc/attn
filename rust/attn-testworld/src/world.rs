use std::fs::{self, Permissions};
use std::io::Write;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use attn_protocol::go_values::CLIENT_KIND_NATIVE_APP;
use attn_protocol::{
    ClientHelloMessage, PROTOCOL_VERSION, ProfileID, Session, SessionPlacement, SpawnResultMessage,
    SpawnSessionMessage,
};
use attn_test_programs::write_program;
use hkdf::hmac::{Hmac, KeyInit, Mac};
use jiff::Timestamp;
use serde_json::{Value, json};
use sha2::Sha256;
use tempfile::TempDir;
use uuid::Uuid;

use crate::agents::{self, Agents, ChatRead, ChatTurn, Dirs, HeldChatTurn, Run, Transcript};
use crate::app::App;
use crate::attnx_releases::AttnxReleases;
use crate::client::Client;
use crate::clock::Clock;
use crate::cloud::Cloud;
use crate::daemon::{Daemon, end_hosts};
use crate::door::Door;
use crate::faults::{Fault, Faults};
use crate::model::Model;
use crate::pauses::{Pause, Pauses};
use crate::providers::{HeldUsage, Providers};
use crate::terminals::Terminals;

/// Nothing listens there.
const NOWHERE: &str = "http://127.0.0.1:1";

/// How long the daemon gathers the changes of a watched folder, and the timer it does that with.
const WATCH_DEBOUNCE: Duration = Duration::from_millis(400);
const WATCH_DEBOUNCE_TIMER: &str = "notebook-watch-debounce";

const LOGIN_SHELL: &str = "#!/bin/sh\n[ \"$1\" = -l ] && shift\nexec /bin/sh \"$@\"\n";

static REAL_TMP: LazyLock<PathBuf> = LazyLock::new(|| fs::canonicalize("/tmp").unwrap());

fn crashing_at(point: &str) -> (String, String) {
    ("ATTN_CRASH_AT".into(), point.into())
}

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
    _clock_door: Door,
    pauses: Pauses,
    faults: Faults,
    agents: Agents,
    terminals: Option<Terminals>,
    root: TempDir,
    home: TempDir,
    providers: Option<Providers>,
    cloud: Option<Cloud>,
}

/// One run of the `attn` command.
#[derive(Debug)]
pub struct Ran {
    pub accepted: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The attnx of scripts/lib/pinned-attnx.sh.
pub fn pinned_attnx() -> String {
    std::env::var("ATTN_TEST_ATTNX_BIN").expect("ATTN_TEST_ATTNX_BIN")
}

/// The newest attnx that is released, which runs each chat in a process of its own.
pub fn released_attnx() -> String {
    std::env::var("ATTN_TEST_RELEASED_ATTNX_BIN").expect("ATTN_TEST_RELEASED_ATTNX_BIN")
}

impl World {
    /// A world whose terminals run stand-ins of the harnesses. The start of any other agent fails the test.
    pub fn new(harnesses: &[&str]) -> World {
        World::start_with(harnesses, false, &[])
    }

    /// A world whose daemon starts with these extra environment variables.
    pub fn with_env(harnesses: &[&str], vars: &[(&str, &str)]) -> World {
        World::start_with(harnesses, false, vars)
    }

    /// A world whose terminals run nothing. The fake PTY host lists `probe_child` among its capabilities and echoes what
    /// the daemon types at a probe, because the daemon tries each host out this way before it uses it.
    pub fn with_fake_terminals() -> World {
        World::start_with(&[], true, &[])
    }

    /// A world whose daemon may ask models itself, where the others refuse such calls.
    pub fn with_model_calls(harnesses: &[&str]) -> World {
        World::start_with(harnesses, false, &[("ATTN_HEADLESS_TASKS", "on")])
    }

    /// A world with a stand-in Cloud Relay so phones can pair and speak Home Gateway.
    pub fn with_cloud(harnesses: &[&str]) -> World {
        World::with_cloud_and_env(harnesses, &[])
    }

    /// A world with a stand-in Cloud Relay and extra daemon environment variables.
    pub fn with_cloud_and_env(harnesses: &[&str], vars: &[(&str, &str)]) -> World {
        let cloud = Cloud::start();
        let url = cloud.url();
        let mut all = Vec::with_capacity(vars.len() + 1);
        all.push(("ATTN_CLOUD_URL", url.as_str()));
        all.extend_from_slice(vars);
        let mut world = World::start_with(harnesses, false, &all);
        world.cloud = Some(cloud);
        world
    }

    pub fn with_cloud_and_attnx_providers() -> World {
        let cloud = Cloud::start();
        let cloud_url = cloud.url();
        let providers = Providers::serve();
        let prov_url = providers.url();
        let mut world = World::start_with(
            &["attnx"],
            false,
            &[
                ("ATTN_CLOUD_URL", &cloud_url),
                ("ATTN_ATTNX_TEST_SERVER", &prov_url),
            ],
        );
        world.providers = Some(providers);
        world.cloud = Some(cloud);
        world
    }

    pub(crate) fn cloud_url(&self) -> Option<String> {
        self.cloud.as_ref().map(Cloud::url)
    }

    pub fn with_attnx_providers() -> World {
        World::with_attnx_providers_beside(&[])
    }

    /// Attnx and its providers, with stand-ins of these harnesses too. A question to every harness, such as
    /// `attn connections`, starts Claude and Codex.
    pub fn with_attnx_providers_beside(harnesses: &[&str]) -> World {
        let harnesses = [&["attnx"], harnesses].concat();
        let providers = Providers::serve();
        let url = providers.url();
        let mut world = World::start_with(&harnesses, false, &[("ATTN_ATTNX_TEST_SERVER", &url)]);
        world.providers = Some(providers);
        world
    }

    /// A machine without an attnx, and the releases that attn can download one from.
    pub fn with_attnx_releases() -> (World, AttnxReleases) {
        let (providers, releases) = (Providers::serve(), AttnxReleases::serve(folder()));
        let (models, newest) = (providers.url(), releases.address());
        let vars = [
            ("ATTN_ATTNX_TEST_SERVER", &models[..]),
            ("ATTN_ATTNX_LATEST_RELEASE", &newest),
            ("ATTN_ATTNX_CHAT_EXECUTABLE", "/nonexistent/attnx"),
        ];
        let mut world = World::start_with(&[], false, &vars);
        world.providers = Some(providers);
        (world, releases)
    }

    /// Attnx on a machine whose user has signed in with ChatGPT. Nothing there reaches the real one.
    pub fn with_attnx_signed_in() -> World {
        let providers = Providers::serve();
        let url = providers.url();
        let mut world = World::prepare(
            &["attnx"],
            false,
            &[("ATTN_ATTNX_TEST_SERVER", &url), ("HTTPS_PROXY", NOWHERE)],
        );
        world.providers = Some(providers);
        let sign_in = world.chatgpt_sign_in();
        fs::create_dir_all(sign_in.parent().unwrap()).unwrap();
        let account = json!({
            "machine": "machine",
            "account": {
                "client": {"id": "client", "email": "person@example.com"},
                "tokens": {"access": "sign-in", "refresh": "sign-in", "ends": u64::MAX / 2},
                "models": [],
            },
        });
        fs::write(&sign_in, account.to_string()).unwrap();
        world.start();
        world
    }

    /// Where attnx keeps who has signed in with ChatGPT on this machine.
    pub fn chatgpt_sign_in(&self) -> PathBuf {
        self.home().join(".config/attnx/chatgpt.json")
    }

    /// Attnx, of which [`pinned_attnx`] is the real one, and a model that answers as the test says.
    pub fn with_attnx_server() -> World {
        World::with_attnx_providers()
    }

    pub fn model(&self) -> &Model {
        &self.providers.as_ref().unwrap().model
    }

    pub fn refuse_opencode(&self, refused: bool) {
        self.providers.as_ref().unwrap().refuse_opencode(refused);
    }

    /// From then on OpenCode does not say how much of Go is used.
    pub fn fail_go_usage(&self) {
        self.providers.as_ref().unwrap().fail_go_usage();
    }

    /// The percentages used from then on of the five hours, the week and the month of OpenCode Go.
    pub fn go_used(&self, used: [i64; 3]) {
        self.providers.as_ref().unwrap().go_used(used);
    }

    /// Holds the next question of how much of Go the OpenCode key has used.
    pub fn hold_next_usage_of(&self, key: &str) -> HeldUsage {
        let providers = self.providers.as_ref().unwrap();
        providers.hold_next_usage_of(key)
    }

    /// A world whose daemon has not started yet, so that a test can put what an older attn left into its data folder.
    pub fn not_started() -> World {
        World::prepare(&[], false, &[])
    }

    fn start_with(harnesses: &[&str], fake_terminals: bool, more: &[(&str, &str)]) -> World {
        let mut world = World::prepare(harnesses, fake_terminals, more);
        world.start();
        world
    }

    fn prepare(harnesses: &[&str], fake_terminals: bool, more: &[(&str, &str)]) -> World {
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

        let (clock, clock_door) = Clock::listen(&data.join("clock.sock"));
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
        World {
            daemon: None,
            apps: Vec::new(),
            vars,
            listener,
            clock,
            _clock_door: clock_door,
            pauses,
            faults,
            agents,
            terminals,
            root,
            home,
            providers: None,
            cloud: None,
        }
    }

    /// The folder with what the daemon keeps.
    pub fn data(&self) -> PathBuf {
        self.root.path().join("data")
    }

    /// The TCP address where the daemon serves WebSocket and HTTP endpoints (including `/mcp`).
    pub fn addr(&self) -> String {
        self.listener.local_addr().unwrap().to_string()
    }

    pub fn home(&self) -> &Path {
        self.home.path()
    }

    pub(crate) fn env_vars(&self) -> &[(String, String)] {
        &self.vars
    }

    pub(crate) fn attn_bin() -> &'static Path {
        &PROGRAMS.attn
    }

    pub(crate) fn attnd_bin() -> &'static Path {
        &PROGRAMS.attnd
    }

    pub(crate) fn pty_host_bin() -> &'static Path {
        &PROGRAMS.pty_host
    }

    fn pid(&self) -> u32 {
        self.daemon.as_ref().expect("a running daemon").pid
    }

    /// Starts the daemon again after a crash or a stop.
    pub fn start(&mut self) {
        self.start_with_vars(&[]);
    }

    fn start_with_vars(&mut self, more: &[(String, String)]) {
        self.launch_with_vars(more);
        self.daemon.as_ref().unwrap().await_ready();
    }

    fn launch_with_vars(&mut self, more: &[(String, String)]) {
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

    /// Ends the PTY hosts that outlived a stopped daemon, simulating a machine reboot while leaving persisted state.
    pub fn end_hosts(&self) {
        assert!(
            self.daemon.is_none(),
            "stop the daemon before ending its hosts"
        );
        self.end_what_the_daemon_left();
    }

    /// Ends the daemon as it stands, with what it holds at a pause point still held. The terminals live on, and
    /// [`World::start`] starts the next daemon.
    pub fn kill(&mut self) {
        self.daemon.take().expect("a running daemon").kill();
        self.close_apps();
        self.faults.end_run();
    }

    /// Restarts the daemon so that it kills itself when it reaches the crash point, one that the daemon passes to
    /// `crashpoint::at`. Follow the step that leads there with [`World::await_crash`].
    pub fn restart_crashing_at(&mut self, point: &str) {
        self.stop();
        self.start_with_vars(&[crashing_at(point)]);
    }

    /// Starts a daemon that goes on to the crash point with work that the last one left, and waits until it has died
    /// there. That can be before it is ready.
    pub fn start_into_crash(&mut self, point: &str) {
        self.launch_with_vars(&[crashing_at(point)]);
        self.await_crash();
    }

    /// Waits until the daemon has died at its crash point. The terminals live on, and [`World::start`] starts the next
    /// daemon.
    pub fn await_crash(&mut self) {
        let daemon = self.daemon.take().expect("a running daemon");
        daemon.await_crash();
        self.close_apps();
        self.faults.end_run();
    }

    /// Waits until the daemon has stopped on its own, as a machine's does when its role changes. The terminals live on,
    /// and [`World::start`] starts the next daemon.
    pub fn await_stopped(&mut self) {
        let daemon = self.daemon.take().expect("a running daemon");
        daemon.await_stopped();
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

    /// The user quits attn: every app leaves the daemon, which runs on.
    pub fn close_apps(&mut self) {
        for app in self.apps.drain(..) {
            app.close();
        }
    }

    pub fn restart(&mut self) {
        self.stop();
        self.start();
    }

    /// What the `attn` command answers the person who gives it the input.
    pub fn attn(&self, args: &[&str], input: &str) -> Ran {
        self.attn_in(self.home(), args, input)
    }

    /// What the `attn` command answers from `dir`.
    pub fn attn_in(&self, dir: &Path, args: &[&str], input: &str) -> Ran {
        self.attn_with_env(dir, args, input, &[])
    }

    /// What the `attn` command answers when run inside a session's terminal in `dir`.
    pub fn attn_in_terminal(&self, dir: &Path, terminal: &str, args: &[&str]) -> Ran {
        self.attn_with_env(
            dir,
            args,
            "",
            &[("ATTN_TERMINAL_ID", terminal), ("ATTN_INSIDE_APP", "1")],
        )
    }

    fn attn_with_env(&self, dir: &Path, args: &[&str], input: &str, extra: &[(&str, &str)]) -> Ran {
        let mut attn = Command::new(&PROGRAMS.attn)
            .args(args)
            .current_dir(dir)
            .env_clear()
            .envs(self.vars.iter().cloned())
            .envs(extra.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = attn.stdin.take().unwrap();
        stdin.write_all(input.as_bytes()).unwrap();
        drop(stdin);
        let ran = attn.wait_with_output().unwrap();
        Ran {
            accepted: ran.status.success(),
            exit_code: ran.status.code(),
            stdout: String::from_utf8(ran.stdout).unwrap(),
            stderr: String::from_utf8(ran.stderr).unwrap(),
        }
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
        self.app_with(None, None)
    }

    pub fn app_during_recovery(&mut self) -> App {
        let hello = self.hello(None, None);
        let app = App::dial(&self.listener.local_addr().unwrap().to_string(), &hello);
        self.apps.push(app.clone());
        app
    }

    pub fn disconnect(&mut self, app: App) {
        self.apps.retain(|tracked| tracked.address != app.address);
        app.close();
    }

    /// An app that shows the profile from the moment it connects.
    pub fn app_on(&mut self, profile: &str) -> App {
        let app = self.connect(Some(profile.into()), None);
        self.apps.push(app.clone());
        app
    }

    /// The credential with which the agent in the terminal calls attn's tools.
    pub fn terminal_credential(&self, terminal: &str) -> String {
        let key = fs::read_to_string(self.data().join("agent-key")).unwrap();
        let key = key.trim().as_bytes();
        let secret = key.chunks(2).map(|pair| {
            let pair = std::str::from_utf8(pair).unwrap();
            u8::from_str_radix(pair, 16).unwrap()
        });
        let mut mac = Hmac::<Sha256>::new_from_slice(&secret.collect::<Vec<_>>()).unwrap();
        let subject = format!("t.{terminal}");
        mac.update(subject.as_bytes());
        let signature = mac.finalize().into_bytes();
        let hex: String = signature.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("Bearer {subject}.{hex}")
    }

    pub fn trusted_app(&mut self) -> App {
        self.trusted_app_with(None)
    }

    pub fn trusted_app_on(&mut self, profile: &str) -> App {
        self.trusted_app_with(Some(profile.into()))
    }

    fn trusted_app_with(&mut self, profile: Option<String>) -> App {
        let token = Uuid::new_v4().to_string();
        fs::write(self.data().join("browser-host-token"), &token).unwrap();
        self.app_with(profile, Some(token))
    }

    fn app_with(&mut self, profile: Option<String>, host_token: Option<String>) -> App {
        let app = self.connect(profile, host_token);
        let speaks = app.initial.protocol_version.as_deref();
        assert_eq!(speaks, Some(PROTOCOL_VERSION), "the daemon's protocol");
        self.apps.push(app.clone());
        app
    }

    fn hello(&self, profile: Option<String>, host_token: Option<String>) -> ClientHelloMessage {
        let token = fs::read_to_string(self.data().join("client-token")).unwrap();
        ClientHelloMessage {
            client_kind: CLIENT_KIND_NATIVE_APP.into(),
            version: format!("protocol-{PROTOCOL_VERSION}"),
            capabilities: vec!["binary_pty_output".into(), "kitty_images".into()],
            client_token: Some(token.trim().into()),
            browser_host_token: host_token,
            app_version: Some("0.0.0-testworld".into()),
            app_channel: Some("source".into()),
            app_pid: Some(std::process::id().into()),
            profile_id: profile.map(ProfileID::new),
            ..ClientHelloMessage::new()
        }
    }

    fn connect(&self, profile: Option<String>, host_token: Option<String>) -> App {
        let hello = self.hello(profile, host_token);
        App::connect(&self.listener.local_addr().unwrap().to_string(), &hello)
    }

    pub fn spawn(
        &self,
        app: &App,
        harness: &str,
        cwd: &Path,
        with: impl FnOnce(&mut SpawnSessionMessage),
    ) -> String {
        let spawned = self.try_spawn(app, harness, cwd, with);
        assert!(spawned.success, "spawn {harness}: {:?}", spawned.error);
        spawned.id.into_inner()
    }

    pub fn try_spawn(
        &self,
        app: &App,
        harness: &str,
        cwd: &Path,
        with: impl FnOnce(&mut SpawnSessionMessage),
    ) -> SpawnResultMessage {
        fs::create_dir_all(cwd).unwrap();
        let mut spawn = SpawnSessionMessage {
            id: attn_protocol::SessionID::new(Uuid::new_v4().to_string()),
            agent: harness.into(),
            cwd: cwd.to_str().unwrap().into(),
            profile_id: ProfileID::new(app.selected_profile()),
            placement: Some(SessionPlacement::default()),
            cols: 100,
            rows: 30,
            ..SpawnSessionMessage::new()
        };
        with(&mut spawn);
        app.request(&spawn, "spawn_result", |result: &SpawnResultMessage| {
            result.id == spawn.id
        })
    }

    /// Has each Claude that starts from now on list these models. With none, one that is asked for its models exits.
    pub fn claude_lists(&self, models: &[&str]) {
        let entry = |model: &&str| json!({"value": model, "resolvedModel": model});
        let listed: Vec<_> = models.iter().map(entry).collect();
        let written = match listed.is_empty() {
            true => String::new(),
            false => json!(listed).to_string(),
        };
        fs::write(self.data().join("bin/claude-models.json"), written).unwrap();
    }

    /// Has each Claude that starts from now on list these model entries verbatim.
    pub fn claude_lists_json(&self, models: &Value) {
        fs::write(
            self.data().join("bin/claude-models.json"),
            models.to_string(),
        )
        .unwrap();
    }

    /// Has each Attnx serve that opens, configures, or finishes a run from now on report these skills.
    pub fn attnx_lists_skills(&self, skills: &Value) {
        fs::write(
            self.data().join("bin/attnx-skills.json"),
            skills.to_string(),
        )
        .unwrap();
    }

    /// The terminal that shows the session, as an app that connects now sees it.
    pub fn terminal(&self, session: &str) -> String {
        let mut sessions = self.client().query().into_iter();
        let profile = sessions.find(|listed| listed.id.as_str() == session);
        let profile = profile.map(|listed: Session| listed.profile_id);
        let app = self.connect(
            profile
                .filter(|profile| !profile.is_empty())
                .map(ProfileID::into_inner),
            None,
        );
        let terminal = app.terminal(session);
        app.close();
        self.clock.hold_until_app_dropped(self.pid(), &app.address);
        terminal.into_inner()
    }

    /// The fake terminal that shows the session.
    pub fn fake_terminal(&self, session: &str) -> String {
        let terminal = self.terminal(session);
        let terminals = self.terminals.as_ref().expect("fake terminals");
        assert!(terminals.holds(&terminal), "no terminal {terminal}");
        terminal
    }

    /// All that the daemon typed at a fake terminal.
    pub fn typed(&self, terminal: &str) -> String {
        let terminals = self.terminals.as_ref().expect("fake terminals");
        terminals.typed(terminal)
    }

    /// Has the host of a fake terminal tell the daemon what the terminal's program said of itself at that time.
    pub fn tell_program_status(&self, terminal: &str, claim: &str, at: Timestamp) {
        self.tell_signal(terminal, ("program_status", claim), at);
    }

    /// Has the host of a fake terminal tell the daemon what the terminal's title or shell marks showed at that time.
    pub fn tell_heartbeat(&self, terminal: &str, claim: &str, at: Timestamp) {
        self.tell_signal(terminal, ("heartbeat", claim), at);
    }

    fn tell_signal(&self, terminal: &str, signal: (&str, &str), at: Timestamp) {
        let terminals = self.terminals.as_ref().expect("fake terminals");
        terminals.tell_signal(self.pid(), terminal, signal, at);
    }

    /// The next start of a stand-in agent in the session's terminal, ready for input. A Claude takes input once the daemon
    /// holds its mod's poll. The poll shows only on the clock's socket, as the receipts `claude-mod-waiting:` and
    /// `claude-mod-away:`, so this waits for it there.
    pub fn launched(&self, session: &str) -> Run {
        self.agents.launched(&self.terminal(session))
    }

    pub fn launched_in(&self, terminal: &str) -> Run {
        self.agents.launched(terminal)
    }

    pub fn codex_server(&self) -> Run {
        self.agents.codex_server()
    }

    /// The shared Codex app-server that started last: `known`, unless another has started since.
    pub fn latest_codex_server(&self, known: Run) -> Run {
        self.agents.latest_codex_server(known)
    }

    pub fn set_codex_folder_trust(&self, dir: &Path, level: &str) {
        let codex_home = self.data().join("toolhome/.codex");
        fs::create_dir_all(&codex_home).unwrap();
        let entry = format!(
            "[projects.{}]\ntrust_level = {}\n",
            serde_json::to_string(&dir.to_string_lossy()).unwrap(),
            serde_json::to_string(level).unwrap(),
        );
        fs::write(codex_home.join("config.toml"), entry).unwrap();
    }

    /// The next start of a stand-in agent in any terminal, for a session that no tile shows.
    pub fn next_launched(&self) -> Run {
        self.agents.next_launched()
    }

    /// The instructions with which the next chat that starts or comes back is opened.
    pub fn next_chat_instructions(&self) -> String {
        self.agents.next_chat_instructions()
    }

    /// The instructions and MCP servers with which the next chat that starts or comes back is opened.
    pub fn next_chat_open(&self) -> (String, Vec<Value>) {
        self.agents.next_chat_open()
    }

    /// The first prompt with the words that the agent of a chat reads.
    pub fn await_chat_prompt(&self, words: &str) -> String {
        self.agents.await_chat_prompt(words)
    }

    pub fn await_acp_read(&self, method: &str) -> (String, Vec<String>) {
        self.agents.await_acp_read_nth(method, 0)
    }

    pub fn await_acp_read_nth(&self, method: &str, nth: usize) -> (String, Vec<String>) {
        self.agents.await_acp_read_nth(method, nth)
    }

    pub fn acp_read_count(&self, method: &str) -> usize {
        self.agents.acp_read_count(method)
    }

    pub fn await_claude_waiting(&self) -> String {
        self.agents.await_acp_read_nth("claude waiting", 0).0
    }

    pub fn await_chat_turn_nth(&self, nth: usize) -> ChatTurn {
        self.agents.await_chat_turn_nth(nth)
    }

    /// Returns once an attnx has opened a chat with the variable, such as `OPENAI_API_KEY=sk-1`, in its environment.
    pub fn await_attnx_opened_with(&self, variable: &str) {
        self.agents.await_attnx_with("attnx open", variable);
    }

    /// Returns once an attnx has read its lists of models with the variable in its environment.
    pub fn await_attnx_refreshed_with(&self, variable: &str) {
        self.agents.await_attnx_with("attnx refresh", variable);
    }

    pub fn chat_prompts(&self) -> usize {
        self.agents.chat_prompts()
    }

    pub fn chat_turns(&self) -> usize {
        self.agents.chat_turns()
    }

    /// Everything that the agents of chats have been told, in order, once one was told something with the words. The
    /// chats of the world are on one harness.
    pub fn told_in_chats_once(&self, words: &str) -> Vec<String> {
        self.agents.told_in_chats_once(words)
    }

    /// Holds every Claude chat turn until the test takes it with [`World::next_chat_turn`] and answers it.
    pub fn hold_chat_turns(&self) {
        self.agents.hold_chat_turns();
    }

    /// The next held Claude chat turn, in the order the stand-in agents asked for them.
    pub fn next_chat_turn(&self) -> HeldChatTurn {
        self.agents.next_chat_turn()
    }

    /// The turn that a Claude in a chat took with the words.
    pub fn await_chat_turn(&self, words: &str) -> ChatTurn {
        self.agents.await_chat_turn(words)
    }

    /// The Claude chat that answers next runs the model from then on, though nobody asked it to.
    /// The next turn of a Claude chat ends with that many tokens in a prompt cache that holds for an hour.
    pub fn claude_caches(&self, tokens: i64) {
        self.agents.claude_caches(tokens);
    }

    /// What the stand-in Claude Code says from then on of its plan: the percentage used of its five hours, if it has them,
    /// and of its week, which both end then. Without a plan, its account has no limits.
    pub fn claude_used(&self, plan: Option<(Option<i64>, i64)>, resets_at: &str) {
        let path = self.data().join("bin/claude-used.json");
        let window = |percent: i64| json!({"utilization": percent, "resets_at": resets_at});
        match plan {
            Some((five_hours, week)) => {
                let windows =
                    json!({"five_hour": five_hours.map(window), "seven_day": window(week)});
                fs::write(path, windows.to_string()).unwrap();
            }
            None => fs::remove_file(path).unwrap(),
        }
    }

    /// What the stand-in Codex of the chats says from then on of its plan: the percentage used of its five hours and of its
    /// week, which both end then. Without a plan, it runs on an API key.
    pub fn codex_used(&self, plan: Option<(i64, i64)>, resets_at: &str) {
        let meter = |id: &str, window: &str, percent: i64| json!({"meterId": id, "usedPercent": percent, "window": window, "resetsAt": resets_at});
        let pools = plan.map_or(json!([]), |(five_hours, week)| {
            let meters = [
                meter("primary", "PT5H", five_hours),
                meter("secondary", "P7D", week),
            ];
            json!([{"poolId": "codex", "meters": meters}, {"poolId": "credits", "meters": []}])
        });
        self.codex_says_of_its_pools(&pools);
    }

    /// What the stand-in Codex says from then on of the pools of its account.
    pub fn codex_says_of_its_pools(&self, pools: &Value) {
        let path = self.data().join("bin/codex-used.json");
        fs::write(path, json!({ "pools": pools }).to_string()).unwrap();
    }

    /// The tokens at which the stand-in Claude Code compacts a chat, which it says once the model answered it.
    pub fn claude_compacts_at(&self, tokens: i64) {
        fs::write(
            self.data().join("bin/claude-compacts-at.json"),
            tokens.to_string(),
        )
        .unwrap();
    }

    pub fn claude_goes_over_to(&self, model: &str) {
        self.agents.claude_goes_over_to(model);
    }

    /// What the model answers from then on when a prompt has the words, in a chat or to a call that the daemon makes.
    pub fn model_answers(&self, words: &str, answer: &str) {
        self.agents.model_answers(words, answer);
    }

    pub fn claude_answers_json(&self, words: &str, answers: Vec<Value>) {
        self.agents.claude_answers_json(words, answers);
    }

    pub fn await_no_agents_running(&self) {
        self.agents.await_no_agents_running();
    }

    pub fn kill_latest_attnx(&self) {
        self.agents.kill_latest_attnx();
    }

    pub fn await_refused_open(&self) {
        self.agents.await_refused_open();
    }

    /// Returns once the agent of a chat has read that it shall open a session.
    pub fn await_new_session(&self) {
        self.agents.await_new_session();
    }

    /// Returns once the agent of a chat has read that it shall end its turn.
    pub fn await_cancel(&self) {
        self.agents.await_cancel();
    }

    /// What the agent of a chat read last.
    pub fn last_chat_prompt(&self) -> ChatRead {
        self.agents.last_chat_prompt()
    }

    pub fn claude_transcript(&self, cwd: &Path, conversation: &str) -> Transcript {
        Transcript::of(&self.data().join("toolhome"), cwd, conversation)
    }

    /// The daemon's clock reading.
    pub fn now(&self) -> Timestamp {
        self.clock.now(self.pid())
    }

    pub fn wall(&self) -> Timestamp {
        self.clock.wall()
    }

    /// Moves the daemon's clock once the daemon has settled, and returns once it has again.
    pub fn advance(&self, by: Duration) {
        self.settle();
        self.clock.advance(by);
        self.settle();
    }

    /// Goes past two retention passes of the event log, by hours. A listener notes that it has no use for an event only at
    /// its next look, which on a clock that steps comes with the first pass.
    pub fn pass_retention(&self, hours: u32) {
        for _ in 0..2 {
            let armings = self.clock_armings();
            self.advance(hours * Duration::from_secs(3600) + Duration::from_secs(60));
            self.await_timer_since("bus-trim", armings);
        }
    }

    /// Has the machine sleep with all that runs on it, and wake.
    pub fn sleep(&self, by: Duration) {
        self.settle();
        self.clock.sleep(by);
        self.settle();
    }

    /// Moves the daemon's clock without waiting for the daemon to settle (for pause points).
    pub fn elapse(&self, by: Duration) {
        self.clock.advance(by);
    }

    pub fn clock_armings(&self) -> u64 {
        self.clock.armings()
    }

    pub fn await_timer_since(&self, timer: &str, since: u64) {
        self.clock.await_armed_since(timer, since);
    }

    pub fn await_timer_disarmed(&self, timer: &str) {
        self.clock.await_disarmed(timer);
    }

    pub fn fire(&self, timer: &str) {
        self.clock.fire(timer);
    }

    pub fn fire_when_armed(&self, timer: &str, since: u64) {
        self.clock.await_armed_since(timer, since);
        self.clock.fire(timer);
    }

    /// Makes a change in a folder that the daemon watches, and returns once the daemon has acted on it.
    pub fn change_watched_files(&self, change: impl FnOnce()) {
        self.advance(WATCH_DEBOUNCE);
        let armings = self.clock.armings();
        change();
        self.clock.await_armed_since(WATCH_DEBOUNCE_TIMER, armings);
        self.advance(WATCH_DEBOUNCE);
    }

    /// Returns once the daemon has done all that it can without the test, and each app holds what it was sent.
    pub fn settle(&self) {
        self.sync_apps();
        self.clock.await_idle();
        self.sync_apps();
    }

    /// Waits until the log of a chat has since when its agent rests, which the daemon times from then on.
    pub fn await_resting_agent(&self) {
        self.clock.await_armed_since("chat-idle", 0);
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
        self.agents.abort_held_turns();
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
    folder.tempdir_in(REAL_TMP.as_path()).unwrap()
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
