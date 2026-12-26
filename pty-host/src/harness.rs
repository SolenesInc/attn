use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, ChildStdin, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::host::write_json_atomic;
use crate::outbox::{Outbox, outbox};
use crate::process;
use crate::protocol::{
    ERR_BAD_REQUEST, ERR_IO, ERR_UNAUTHORIZED, ERR_UNSUPPORTED_VERSION, HelloParams, Request,
    error, response,
};

pub const FLAG: &str = "--harness-host";

const RPC_MAJOR: u16 = 1;
const RPC_MINOR: u16 = 1;

const ERR_AGENT_NOT_FOUND: &str = "agent_not_found";
const ERR_AGENT_STOPPING: &str = "agent_stopping";
const ERR_SHUTTING_DOWN: &str = "shutting_down";

const FROM_AGENT: char = '<';
const UNTERMINATED: char = 'u';

// What a person reads to see why an agent exited: the last screenful or two of its stderr.
const STDERR_TAIL_BYTES: usize = 8 * 1024;
const READ_CHUNK_BYTES: usize = 64 * 1024;
const CONNECTION_STACK_BYTES: usize = 256 * 1024;
const AGENT_THREAD_STACK_BYTES: usize = 128 * 1024;

pub struct Config {
    pub daemon_instance_id: String,
    pub generation: String,
    pub socket_path: String,
    pub host_registry_path: String,
    pub control_token: String,
    pub idle_timeout: Duration,
}

#[derive(Serialize)]
struct HostRegistry<'a> {
    version: u8,
    daemon_instance_id: &'a str,
    host_pid: u32,
    socket_path: &'a str,
    control_token: &'a str,
    executable: String,
    started_at: String,
    generation: &'a str,
}

struct Host {
    cfg: Config,
    state: Mutex<HostState>,
    idle_changed: Condvar,
    watchers: Mutex<HashMap<u64, Outbox>>,
    conn_seq: AtomicU64,
}

#[derive(Default)]
struct HostState {
    agents: HashMap<String, Arc<Agent>>,
    idle_deadline: Option<Instant>,
    shutting_down: bool,
}

struct Agent {
    id: String,
    dir: PathBuf,
    pid: i32,
    output: Mutex<Output>,
    journal: Mutex<File>,
    input: Mutex<Input>,
    status: Mutex<Option<ExitStatus>>,
    ended: Mutex<bool>,
    ended_changed: Condvar,
    stopped: Mutex<Vec<i32>>,
    stopping: AtomicBool,
    discarded: AtomicBool,
}

struct Output {
    stdout: ChildStdout,
    lines: LineSplitter,
}

struct Input {
    stdin: Option<ChildStdin>,
    passed: i64,
}

#[derive(Deserialize)]
struct StartParams {
    agent: String,
    dir: String,
    argv: Vec<String>,
    #[serde(default)]
    env: Vec<String>,
    cwd: String,
}

#[derive(Deserialize)]
struct WriteParams {
    agent: String,
    seq: i64,
    line: String,
}

#[derive(Deserialize)]
struct AgentParams {
    agent: String,
}

#[derive(Deserialize)]
struct StopParams {
    agent: String,
    #[serde(default)]
    discard: bool,
}

#[derive(Deserialize)]
struct FinishParams {
    agent: String,
    grace_ms: u64,
    kill_ms: u64,
}

pub fn run(cfg: Config) -> Result<(), String> {
    for (name, value) in [
        ("daemon instance id", &cfg.daemon_instance_id),
        ("generation", &cfg.generation),
        ("socket path", &cfg.socket_path),
        ("host registry path", &cfg.host_registry_path),
        ("control token", &cfg.control_token),
    ] {
        if value.trim().is_empty() {
            return Err(format!("missing {name}"));
        }
    }
    let socket_parent = Path::new(&cfg.socket_path)
        .parent()
        .ok_or_else(|| format!("socket has no parent: {}", cfg.socket_path))?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(socket_parent)
        .map_err(|error| format!("create host socket directory: {error}"))?;
    if Path::new(&cfg.socket_path).exists() {
        return Err(format!("host socket already exists: {}", cfg.socket_path));
    }
    let listener = UnixListener::bind(&cfg.socket_path)
        .map_err(|error| format!("listen on {}: {error}", cfg.socket_path))?;
    fs::set_permissions(&cfg.socket_path, fs::Permissions::from_mode(0o600))
        .map_err(|error| format!("protect host socket: {error}"))?;
    let host = Arc::new(Host {
        cfg,
        state: Mutex::new(HostState::default()),
        idle_changed: Condvar::new(),
        watchers: Mutex::new(HashMap::new()),
        conn_seq: AtomicU64::new(0),
    });
    host.write_registry()?;
    let idle = Arc::clone(&host);
    thread::Builder::new()
        .name("harness-idle".to_owned())
        .stack_size(64 * 1024)
        .spawn(move || idle.retire_when_idle())
        .map_err(|error| format!("start idle timer: {error}"))?;
    host.schedule_idle_if_empty();
    eprintln!(
        "harness host ready: pid={} socket={}",
        std::process::id(),
        host.cfg.socket_path
    );
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(error) => {
                eprintln!("harness host accept failed: {error}");
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        let host = Arc::clone(&host);
        let id = host.conn_seq.fetch_add(1, Ordering::Relaxed) + 1;
        if let Err(error) = thread::Builder::new()
            .name(format!("harness-rpc-{id}"))
            .stack_size(CONNECTION_STACK_BYTES)
            .spawn(move || serve_connection(&host, stream, id))
        {
            eprintln!("harness host could not start connection {id}: {error}");
        }
    }
    Ok(())
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().expect("harness host mutex poisoned")
}

fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
}

impl Host {
    fn write_registry(&self) -> Result<(), String> {
        let executable = std::env::current_exe()
            .map_err(|error| format!("resolve host executable: {error}"))?
            .to_string_lossy()
            .into_owned();
        write_json_atomic(
            &self.cfg.host_registry_path,
            &HostRegistry {
                version: 1,
                daemon_instance_id: &self.cfg.daemon_instance_id,
                host_pid: std::process::id(),
                socket_path: &self.cfg.socket_path,
                control_token: &self.cfg.control_token,
                executable,
                started_at: (now_ms() / 1000).to_string(),
                generation: &self.cfg.generation,
            },
        )
    }

    fn schedule_idle_if_empty(&self) {
        let mut state = lock(&self.state);
        if state.agents.is_empty() && state.idle_deadline.is_none() && !state.shutting_down {
            state.idle_deadline = Some(Instant::now() + self.cfg.idle_timeout);
            self.idle_changed.notify_all();
        }
    }

    fn retire_when_idle(&self) {
        let mut state = lock(&self.state);
        loop {
            let now = Instant::now();
            match state.idle_deadline {
                Some(deadline) if deadline <= now && state.agents.is_empty() => break,
                Some(deadline) => {
                    state = self
                        .idle_changed
                        .wait_timeout(state, deadline.saturating_duration_since(now))
                        .expect("harness host mutex poisoned")
                        .0;
                }
                None => {
                    state = self
                        .idle_changed
                        .wait(state)
                        .expect("harness host mutex poisoned");
                }
            }
        }
        state.shutting_down = true;
        drop(state);
        self.exit();
    }

    fn exit(&self) -> ! {
        let _ = fs::remove_file(&self.cfg.host_registry_path);
        let _ = fs::remove_file(&self.cfg.socket_path);
        std::process::exit(0);
    }

    fn agent(&self, id: &str) -> Option<Arc<Agent>> {
        lock(&self.state).agents.get(id).cloned()
    }

    fn start(self: &Arc<Self>, params: &StartParams) -> Result<Value, (&'static str, String)> {
        let mut state = lock(&self.state);
        if state.shutting_down {
            return Err((ERR_SHUTTING_DOWN, "host is shutting down".to_owned()));
        }
        if let Some(agent) = state.agents.get(&params.agent) {
            return Ok(json!({"pid": agent.pid, "already": true}));
        }
        let (agent, pipes) = spawn_agent(params).map_err(|error| (ERR_IO, error))?;
        let agent = Arc::new(agent);
        state.agents.insert(agent.id.clone(), Arc::clone(&agent));
        state.idle_deadline = None;
        drop(state);
        self.idle_changed.notify_all();
        let pid = agent.pid;
        if let Err(error) = self.run_agent(&agent, pipes) {
            eprintln!("harness host could not watch agent {}: {error}", agent.id);
            let _ = process::signal_session(pid, libc::SIGKILL);
            self.forget(&agent);
            return Err((ERR_IO, error));
        }
        Ok(json!({"pid": pid}))
    }

    fn run_agent(self: &Arc<Self>, agent: &Arc<Agent>, pipes: Pipes) -> Result<(), String> {
        let (wake, woken) =
            UnixStream::pair().map_err(|error| format!("make exit wake: {error}"))?;
        let Pipes { child, stderr } = pipes;
        let waited = Arc::clone(agent);
        thread::Builder::new()
            .name(format!("harness-wait-{}", agent.pid))
            .stack_size(64 * 1024)
            .spawn(move || {
                let mut child = child;
                let status = child.wait();
                let _ = process::signal_session(waited.pid, libc::SIGKILL);
                let _ = process::signal_all(&lock(&waited.stopped), libc::SIGKILL);
                match status {
                    Ok(status) => *lock(&waited.status) = Some(status),
                    Err(error) => eprintln!("harness host lost agent {}: {error}", waited.id),
                }
                drop(wake);
            })
            .map_err(|error| format!("start agent waiter: {error}"))?;
        let host = Arc::clone(self);
        let read = Arc::clone(agent);
        thread::Builder::new()
            .name(format!("harness-io-{}", agent.pid))
            .stack_size(AGENT_THREAD_STACK_BYTES)
            .spawn(move || host.copy_agent_output(&read, stderr, &woken))
            .map_err(|error| format!("start agent reader: {error}"))?;
        Ok(())
    }

    fn copy_agent_output(&self, agent: &Arc<Agent>, mut stderr: ChildStderr, woken: &UnixStream) {
        let stdout = lock(&agent.output).stdout.as_raw_fd();
        let mut tail = Tail::default();
        let mut buf = vec![0_u8; READ_CHUNK_BYTES];
        let mut out_open = true;
        let mut err_open = true;
        loop {
            let mut fds = [
                poll_fd(out_open.then_some(stdout)),
                poll_fd(err_open.then(|| stderr.as_raw_fd())),
                poll_fd(Some(woken.as_raw_fd())),
            ];
            let ready = unsafe { libc::poll(fds.as_mut_ptr(), 3, -1) };
            if ready < 0 {
                if io::Error::last_os_error().kind() == ErrorKind::Interrupted {
                    continue;
                }
                break;
            }
            if fds[0].revents != 0 {
                let mut output = lock(&agent.output);
                match self.journal_output(agent, &mut output, &mut buf) {
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {}
                    Ok(0) | Err(_) => out_open = false,
                    Ok(_) => {}
                }
            }
            if fds[1].revents != 0 {
                match stderr.read(&mut buf) {
                    Ok(0) | Err(_) => err_open = false,
                    Ok(n) => tail.push(&buf[..n]),
                }
            }
            if fds[2].revents != 0 {
                break;
            }
        }
        let mut output = lock(&agent.output);
        while matches!(self.journal_output(agent, &mut output, &mut buf), Ok(1..)) {}
        drain(&mut stderr, &mut buf, |data| tail.push(data));
        if let Some(last) = output.lines.rest() {
            self.journal_lines(agent, UNTERMINATED, &[last]);
        }
        drop(output);
        self.record_exit(agent, &tail);
    }

    fn journal_output(
        &self,
        agent: &Agent,
        output: &mut Output,
        buf: &mut [u8],
    ) -> io::Result<usize> {
        let read = output.stdout.read(buf)?;
        let complete = output.lines.push(&buf[..read]);
        if !complete.is_empty() {
            self.journal_lines(agent, FROM_AGENT, &complete);
        }
        Ok(read)
    }

    /// Journals what the agent wrote before the call, and leaves what it writes meanwhile to its reader.
    fn read_output(&self, id: &str) -> Result<Value, (&'static str, String)> {
        let agent = self
            .agent(id)
            .ok_or((ERR_AGENT_NOT_FOUND, format!("no agent {id}")))?;
        let failed = |error: io::Error| (ERR_IO, format!("read the output of agent {id}: {error}"));
        let mut output = lock(&agent.output);
        let mut written = unread(&output.stdout).map_err(failed)?;
        let mut buf = vec![0_u8; written.min(READ_CHUNK_BYTES)];
        while written > 0 {
            let read = self
                .journal_output(&agent, &mut output, &mut buf)
                .map_err(failed)?;
            written = written.saturating_sub(read);
        }
        Ok(json!({}))
    }

    fn journal_lines(&self, agent: &Agent, kind: char, lines: &[Vec<u8>]) {
        let at = now_ms();
        let mut record = Vec::new();
        for line in lines {
            record.extend_from_slice(format!("{kind} {at} ").as_bytes());
            record.extend_from_slice(line);
            record.push(b'\n');
        }
        self.append(agent, &record);
    }

    fn append(&self, agent: &Agent, record: &[u8]) {
        if let Err(error) = lock(&agent.journal).write_all(record) {
            eprintln!(
                "harness host cannot write the journal of {}, stopping it: {error}",
                agent.id
            );
            let _ =
                process::signal_all(&process::tree(agent.pid).unwrap_or_default(), libc::SIGKILL);
            return;
        }
        self.broadcast(&json!({"type": "evt", "event": "journal", "agent": agent.id}));
    }

    fn record_exit(&self, agent: &Arc<Agent>, tail: &Tail) {
        let status = *lock(&agent.status);
        let (code, signal) = match status {
            Some(status) => match (status.code(), status.signal()) {
                (Some(code), _) => (code, None),
                (None, Some(signal)) => (128 + signal, Some(signal)),
                (None, None) => (-1, None),
            },
            None => (-1, None),
        };
        let exit = json!({
            "code": code,
            "signal": signal,
            "stderr": String::from_utf8_lossy(&tail.bytes()),
        });
        lock(&agent.input).stdin = None;
        *lock(&agent.ended) = true;
        agent.ended_changed.notify_all();
        let path = agent.dir.join("exit");
        if let Err(error) = write_json_atomic(&path.to_string_lossy(), &exit) {
            eprintln!(
                "harness host cannot write the exit of {}: {error}",
                agent.id
            );
        }
        self.forget(agent);
        self.append(agent, format!("x {} {code}\n", now_ms()).as_bytes());
        if agent.discarded.load(Ordering::SeqCst)
            && let Err(error) = fs::remove_dir_all(&agent.dir)
        {
            eprintln!(
                "harness host cannot remove the folder of {}: {error}",
                agent.id
            );
        }
        self.broadcast(&json!({"type": "evt", "event": "exit", "agent": agent.id, "code": code}));
    }

    fn forget(&self, agent: &Arc<Agent>) {
        {
            let mut state = lock(&self.state);
            if state
                .agents
                .get(&agent.id)
                .is_some_and(|known| Arc::ptr_eq(known, agent))
            {
                state.agents.remove(&agent.id);
            }
        }
        self.schedule_idle_if_empty();
    }

    fn write(&self, params: &WriteParams) -> Result<Value, (&'static str, String)> {
        if params.line.contains('\n') {
            return Err((ERR_BAD_REQUEST, "a line holds no newline".to_owned()));
        }
        let agent = self
            .agent(&params.agent)
            .ok_or((ERR_AGENT_NOT_FOUND, format!("no agent {}", params.agent)))?;
        let mut input = lock(&agent.input);
        if params.seq <= input.passed {
            return Ok(json!({"passed": false}));
        }
        if agent.stopping.load(Ordering::SeqCst) {
            input.stdin = None;
        }
        let Some(stdin) = input.stdin.as_mut() else {
            return Err((
                ERR_AGENT_STOPPING,
                format!("agent {} is stopping", agent.id),
            ));
        };
        let mut line = params.line.clone().into_bytes();
        line.push(b'\n');
        if let Err(error) = stdin.write_all(&line) {
            if error.kind() == std::io::ErrorKind::BrokenPipe {
                input.stdin = None;
                return Err((
                    ERR_AGENT_STOPPING,
                    format!("agent {} closed stdin: {error}", agent.id),
                ));
            }
            return Err((ERR_IO, format!("write to agent {}: {error}", agent.id)));
        }
        self.append(
            &agent,
            format!("> {} {} {}\n", now_ms(), params.seq, params.line).as_bytes(),
        );
        input.passed = params.seq;
        Ok(json!({"passed": true}))
    }

    fn stop(&self, params: &StopParams) -> Result<Value, (&'static str, String)> {
        let agent = {
            let state = lock(&self.state);
            let agent = state
                .agents
                .get(&params.agent)
                .ok_or((ERR_AGENT_NOT_FOUND, format!("no agent {}", params.agent)))?;
            if params.discard {
                agent.discarded.store(true, Ordering::SeqCst);
            }
            Arc::clone(agent)
        };
        stop_agent(&agent).map_err(|error| (ERR_IO, error))?;
        Ok(json!({"pid": agent.pid}))
    }

    fn finish(&self, params: &FinishParams) -> Result<Value, (&'static str, String)> {
        let agent = self
            .agent(&params.agent)
            .ok_or((ERR_AGENT_NOT_FOUND, format!("no agent {}", params.agent)))?;
        finish_agent(
            &agent,
            Duration::from_millis(params.grace_ms),
            Duration::from_millis(params.kill_ms),
        )
        .map_err(|error| (ERR_IO, error))?;
        Ok(json!({"pid": agent.pid}))
    }

    fn shutdown(&self) {
        let agents: Vec<Arc<Agent>> = {
            let mut state = lock(&self.state);
            state.shutting_down = true;
            state.agents.values().cloned().collect()
        };
        for agent in agents {
            let _ =
                process::signal_all(&process::tree(agent.pid).unwrap_or_default(), libc::SIGKILL);
        }
    }

    fn info() -> Value {
        json!({
            "host_pid": std::process::id(),
            "rpc_major": RPC_MAJOR,
            "rpc_minor": RPC_MINOR,
        })
    }

    fn broadcast(&self, event: &Value) {
        let mut watchers = lock(&self.watchers);
        watchers.retain(|id, sender| match sender.offer_value(event) {
            Ok(()) => true,
            Err(refused) => {
                eprintln!("harness host dropped watcher {id}: {refused}");
                false
            }
        });
    }
}

fn stop_agent(agent: &Arc<Agent>) -> Result<(), String> {
    let tree = process::tree(agent.pid)?;
    agent.stopping.store(true, Ordering::SeqCst);
    if let Ok(mut input) = agent.input.try_lock() {
        input.stdin = None;
    }
    process::signal_all(&tree, libc::SIGTERM)?;
    lock(&agent.stopped).extend(tree);
    let waiting = Arc::clone(agent);
    thread::Builder::new()
        .name(format!("harness-stop-{}", agent.pid))
        .stack_size(64 * 1024)
        .spawn(move || {
            if waiting.ends_within(crate::session::TERMINATE_TIMEOUT) {
                return;
            }
            let mut doomed = process::tree(waiting.pid).unwrap_or_default();
            doomed.extend(lock(&waiting.stopped).iter().copied());
            let _ = process::signal_all(&doomed, libc::SIGKILL);
        })
        .map(|_| ())
        .map_err(|error| format!("start stop timer: {error}"))
}

fn finish_agent(agent: &Arc<Agent>, grace: Duration, kill: Duration) -> Result<(), String> {
    agent.stopping.store(true, Ordering::SeqCst);
    if let Ok(mut input) = agent.input.try_lock() {
        input.stdin = None;
    }
    let closing = Arc::clone(agent);
    thread::Builder::new()
        .name(format!("harness-finish-{}", agent.pid))
        .stack_size(64 * 1024)
        .spawn(move || {
            for (wait, signal) in [(grace, libc::SIGTERM), (kill, libc::SIGKILL)] {
                if closing.ends_within(wait) {
                    return;
                }
                let _ = process::signal_all(&[closing.pid], signal);
            }
        })
        .map(|_| ())
        .map_err(|error| format!("start finish timer: {error}"))
}

impl Agent {
    fn ends_within(&self, wait: Duration) -> bool {
        let ended = lock(&self.ended);
        let (ended, _) = self
            .ended_changed
            .wait_timeout_while(ended, wait, |ended| !*ended)
            .expect("harness host mutex poisoned");
        *ended
    }
}

struct Pipes {
    child: std::process::Child,
    stderr: ChildStderr,
}

fn spawn_agent(params: &StartParams) -> Result<(Agent, Pipes), String> {
    if params.agent.is_empty() || params.agent.contains('/') {
        return Err(format!("invalid agent id {:?}", params.agent));
    }
    let Some(program) = params.argv.first() else {
        return Err("argv is empty".to_owned());
    };
    let dir = PathBuf::from(&params.dir);
    if !dir.is_absolute() {
        return Err(format!("agent folder is not absolute: {}", params.dir));
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .map_err(|error| format!("create agent folder: {error}"))?;
    let journal_path = dir.join("journal");
    let mut journal = OpenOptions::new()
        .append(true)
        .create_new(true)
        .mode(0o600)
        .open(&journal_path)
        .map_err(|error| format!("open journal of {}: {error}", params.agent))?;
    let launched = launch(params, program, &mut journal);
    if launched.is_err() {
        let _ = fs::remove_file(&journal_path);
    }
    let (child, pid, stdin, stdout, stderr) = launched?;
    Ok((
        Agent {
            id: params.agent.clone(),
            dir,
            pid,
            output: Mutex::new(Output {
                stdout,
                lines: LineSplitter::default(),
            }),
            journal: Mutex::new(journal),
            input: Mutex::new(Input {
                stdin: Some(stdin),
                passed: 0,
            }),
            status: Mutex::new(None),
            ended: Mutex::new(false),
            ended_changed: Condvar::new(),
            stopped: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            discarded: AtomicBool::new(false),
        },
        Pipes { child, stderr },
    ))
}

type Launched = (
    std::process::Child,
    i32,
    ChildStdin,
    ChildStdout,
    ChildStderr,
);

fn launch(params: &StartParams, program: &str, journal: &mut File) -> Result<Launched, String> {
    let mut command = Command::new(program);
    command
        .args(&params.argv[1..])
        .current_dir(&params.cwd)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for entry in &params.env {
        if let Some((key, value)) = entry.split_once('=') {
            command.env(key, value);
        }
    }
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("start {program}: {error}"))?;
    let started = (|| {
        let pid = i32::try_from(child.id()).map_err(|_| "agent pid does not fit i32".to_owned())?;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err("agent pipes missing".to_owned());
        };
        set_nonblocking(&stdout)
            .map_err(|error| format!("prepare the output of {}: {error}", params.agent))?;
        journal
            .write_all(format!("s {} {pid}\n", now_ms()).as_bytes())
            .map_err(|error| format!("write journal of {}: {error}", params.agent))?;
        Ok((pid, stdin, stdout, stderr))
    })();
    match started {
        Ok((pid, stdin, stdout, stderr)) => Ok((child, pid, stdin, stdout, stderr)),
        Err(error) => {
            let _ = child.kill();
            let _ = child.wait();
            Err(error)
        }
    }
}

fn poll_fd(fd: Option<i32>) -> libc::pollfd {
    libc::pollfd {
        fd: fd.unwrap_or(-1),
        events: libc::POLLIN,
        revents: 0,
    }
}

fn set_nonblocking(pipe: &impl AsRawFd) -> io::Result<()> {
    let fd = pipe.as_raw_fd();
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// How many bytes the pipe holds.
fn unread(pipe: &impl AsRawFd) -> io::Result<usize> {
    let mut held: libc::c_int = 0;
    if unsafe { libc::ioctl(pipe.as_raw_fd(), libc::FIONREAD, &mut held) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(usize::try_from(held).unwrap_or_default())
}

fn drain(pipe: &mut (impl Read + AsRawFd), buf: &mut [u8], mut take: impl FnMut(&[u8])) {
    if set_nonblocking(pipe).is_err() {
        return;
    }
    loop {
        match pipe.read(buf) {
            Ok(0) | Err(_) => return,
            Ok(n) => take(&buf[..n]),
        }
    }
}

#[derive(Default)]
struct LineSplitter {
    pending: Vec<u8>,
}

impl LineSplitter {
    fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.pending.extend_from_slice(data);
        let mut lines = Vec::new();
        let mut start = 0;
        while let Some(end) = self.pending[start..].iter().position(|b| *b == b'\n') {
            let mut line = &self.pending[start..start + end];
            if line.last() == Some(&b'\r') {
                line = &line[..line.len() - 1];
            }
            lines.push(line.to_vec());
            start += end + 1;
        }
        self.pending.drain(..start);
        lines
    }

    fn rest(&mut self) -> Option<Vec<u8>> {
        (!self.pending.is_empty()).then(|| std::mem::take(&mut self.pending))
    }
}

#[derive(Default)]
struct Tail {
    bytes: Vec<u8>,
}

impl Tail {
    fn push(&mut self, data: &[u8]) {
        self.bytes.extend_from_slice(data);
        if self.bytes.len() > STDERR_TAIL_BYTES {
            let cut = self.bytes.len() - STDERR_TAIL_BYTES;
            self.bytes.drain(..cut);
        }
    }

    fn bytes(&self) -> Vec<u8> {
        self.bytes.clone()
    }
}

fn serve_connection(host: &Arc<Host>, stream: UnixStream, id: u64) {
    let Ok(writer_stream) = stream.try_clone() else {
        eprintln!("harness host connection {id} clone failed");
        return;
    };
    let (sender, outgoing) = outbox();
    let Ok(writer) = thread::Builder::new()
        .name(format!("harness-rpc-write-{id}"))
        .stack_size(128 * 1024)
        .spawn(move || outgoing.write_to(writer_stream))
    else {
        eprintln!("harness host connection {id} writer thread failed");
        return;
    };
    let mut authed = false;
    let mut shutdown = false;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let Ok(request) = serde_json::from_str::<Request>(&line) else {
            sender.send(&error("", ERR_BAD_REQUEST, "invalid request JSON"));
            continue;
        };
        if request.method == "hello" {
            match hello(host, &request, authed) {
                Ok(result) => {
                    authed = true;
                    sender.send(&response(&request.id, result));
                }
                Err((code, message)) => {
                    sender.send(&error(&request.id, code, message));
                    break;
                }
            }
            continue;
        }
        if !authed {
            sender.send(&error(
                &request.id,
                ERR_UNAUTHORIZED,
                "hello required before method calls",
            ));
            break;
        }
        let result = match request.method.as_str() {
            "host_info" => Ok(Host::info()),
            "start" => params(&request).and_then(|params: StartParams| host.start(&params)),
            "write" => params(&request).and_then(|params: WriteParams| host.write(&params)),
            "stop" => params(&request).and_then(|params: StopParams| host.stop(&params)),
            "read_output" => {
                params(&request).and_then(|params: AgentParams| host.read_output(&params.agent))
            }
            "finish" => params(&request).and_then(|params: FinishParams| host.finish(&params)),
            "watch" => {
                lock(&host.watchers).insert(id, sender.clone());
                Ok(json!({}))
            }
            "shutdown" => {
                host.shutdown();
                shutdown = true;
                Ok(json!({}))
            }
            other => Err((ERR_BAD_REQUEST, format!("unknown method {other}"))),
        };
        let sent = match result {
            Ok(result) => sender.send(&response(&request.id, result)),
            Err((code, message)) => sender.send(&error(&request.id, code, message)),
        };
        if !sent || shutdown {
            break;
        }
    }
    lock(&host.watchers).remove(&id);
    drop(sender);
    let _ = writer.join();
    if shutdown {
        host.exit();
    }
}

fn hello(host: &Host, request: &Request, authed: bool) -> Result<Value, (&'static str, String)> {
    let params: HelloParams = params(request)?;
    if params.rpc_major != RPC_MAJOR {
        return Err((
            ERR_UNSUPPORTED_VERSION,
            format!(
                "harness host speaks {RPC_MAJOR}.{RPC_MINOR}, got {}.{}",
                params.rpc_major, params.rpc_minor
            ),
        ));
    }
    if params.daemon_instance_id != host.cfg.daemon_instance_id
        || params.control_token != host.cfg.control_token
    {
        return Err((
            ERR_UNAUTHORIZED,
            "daemon identity or control token mismatch".to_owned(),
        ));
    }
    if authed {
        return Err((ERR_BAD_REQUEST, "hello already completed".to_owned()));
    }
    Ok(json!({
        "rpc_major": RPC_MAJOR,
        "rpc_minor": RPC_MINOR,
        "daemon_instance_id": host.cfg.daemon_instance_id,
    }))
}

fn params<T: DeserializeOwned>(request: &Request) -> Result<T, (&'static str, String)> {
    serde_json::from_value(request.params.clone()).map_err(|error| {
        (
            ERR_BAD_REQUEST,
            format!("invalid {} params: {error}", request.method),
        )
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::sync::atomic::AtomicU64;
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread;
    use std::time::Duration;

    use super::{
        Config, Host, HostState, LineSplitter, STDERR_TAIL_BYTES, StartParams, Tail, finish_agent,
        lock, now_ms,
    };
    use crate::outbox::outbox;

    const STUBBORN: &str = "trap 'echo term; printf unfinished' TERM
sh -c 'trap \"echo child-term\" TERM; echo child-ready; while :; do sleep 1 & wait $!; done' &
echo ready
cat >/dev/null
echo stdin-end
while :; do sleep 1 & wait $!; done";

    struct JournalLine {
        kind: String,
        at: u128,
        text: String,
    }

    fn read_journal(path: &Path) -> Vec<JournalLine> {
        fs::read_to_string(path)
            .expect("read journal")
            .lines()
            .map(|line| {
                let mut fields = line.splitn(3, ' ');
                let kind = fields.next().unwrap_or_default().to_owned();
                let at = fields
                    .next()
                    .and_then(|at| at.parse().ok())
                    .unwrap_or_default();
                let text = fields.next().unwrap_or_default().to_owned();
                JournalLine { kind, at, text }
            })
            .collect()
    }

    fn await_journal(
        events: &mut BufReader<UnixStream>,
        path: &Path,
        done: impl Fn(&[JournalLine]) -> bool,
    ) -> Vec<JournalLine> {
        loop {
            let lines = read_journal(path);
            if done(&lines) {
                return lines;
            }
            let mut event = String::new();
            assert!(
                events.read_line(&mut event).expect("read host event") > 0,
                "the host stopped sending events"
            );
        }
    }

    #[test]
    fn finish_ends_stdin_then_terms_then_kills_and_marks_a_final_line_without_newline() {
        let root = std::env::temp_dir().join(format!("attn-harness-finish-{}", std::process::id()));
        let host = Arc::new(Host {
            cfg: Config {
                daemon_instance_id: "test".to_owned(),
                generation: "test".to_owned(),
                socket_path: String::new(),
                host_registry_path: String::new(),
                control_token: String::new(),
                idle_timeout: Duration::from_secs(3600),
            },
            state: Mutex::new(HostState::default()),
            idle_changed: Condvar::new(),
            watchers: Mutex::new(HashMap::new()),
            conn_seq: AtomicU64::new(0),
        });
        let (sender, outgoing) = outbox();
        let (ours, theirs) = UnixStream::pair().expect("event pair");
        thread::spawn(move || outgoing.write_to(theirs));
        lock(&host.watchers).insert(1, sender);
        let mut events = BufReader::new(ours);
        let dir = root.join("stubborn");
        host.start(&StartParams {
            agent: "stubborn".to_owned(),
            dir: dir.to_string_lossy().into_owned(),
            argv: vec!["sh".to_owned(), "-c".to_owned(), STUBBORN.to_owned()],
            env: vec![format!(
                "PATH={}",
                std::env::var("PATH").unwrap_or_default()
            )],
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
        })
        .expect("start the stand-in");
        let agent = host.agent("stubborn").expect("the stand-in runs");
        let journal = dir.join("journal");
        await_journal(&mut events, &journal, |lines| {
            ["ready", "child-ready"]
                .iter()
                .all(|ready| lines.iter().any(|l| l.text == *ready))
        });

        let (grace, kill) = (Duration::from_millis(300), Duration::from_millis(300));
        let asked = now_ms();
        finish_agent(&agent, grace, kill).expect("finish");
        let lines = await_journal(&mut events, &journal, |lines| {
            lines.iter().any(|l| l.kind == "x")
        });
        let _ = fs::remove_dir_all(&root);

        assert!(
            lines.iter().any(|l| l.text == "stdin-end"),
            "the stand-in never saw its stdin end"
        );
        let said: Vec<(&str, &str)> = lines[1..]
            .iter()
            .filter(|l| !["child-ready", "stdin-end"].contains(&l.text.as_str()))
            .map(|l| (l.kind.as_str(), l.text.as_str()))
            .collect();
        assert_eq!(
            said,
            [
                ("<", "ready"),
                ("<", "term"),
                ("u", "unfinished"),
                ("x", "137")
            ]
        );
        let at = |text: &str| lines.iter().find(|l| l.text == text).map_or(0, |l| l.at);
        assert!(
            at("term") >= asked + grace.as_millis(),
            "SIGTERM came {} ms after stdin end, before the {} ms grace",
            at("term") - asked,
            grace.as_millis()
        );
        assert!(
            at("137") >= asked + (grace + kill).as_millis(),
            "SIGKILL came {} ms after stdin end, before the grace and the kill delay ({} ms)",
            at("137") - asked,
            (grace + kill).as_millis()
        );
    }

    #[test]
    fn splits_lines_across_reads_and_drops_carriage_returns() {
        let mut lines = LineSplitter::default();
        assert_eq!(lines.push(b"{\"a\":"), Vec::<Vec<u8>>::new());
        assert_eq!(
            lines.push(b"1}\r\n{\"b\":2}\n{"),
            vec![b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]
        );
        assert_eq!(lines.rest(), Some(b"{".to_vec()));
        assert_eq!(lines.rest(), None);
    }

    #[test]
    fn keeps_only_the_end_of_stderr() {
        let mut tail = Tail::default();
        tail.push(&vec![b'a'; STDERR_TAIL_BYTES]);
        tail.push(b"last");
        assert_eq!(tail.bytes().len(), STDERR_TAIL_BYTES);
        assert!(tail.bytes().ends_with(b"last"));
    }
}
