use std::collections::{BTreeSet, HashMap};
use std::fmt::{Display, Formatter};
use std::process::Stdio;
use std::sync::{Arc, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use attn_machine::procreap::{ReapOutcome, ReapResult, reap_dir, remove_entry};
use attn_machine::run::start_error;
use attn_machine::supervise::{START_DEADLINE, exit_of};
use attn_rt::clock::FuncTimer;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{ext, join};
use attn_rt::golang::quote;
use attn_rt::golang::text::os_error;
use attn_rt::{BoxFuture, CancelCtx, Clock, CtxError, Lifetime, clock, pausepoint, process};
use futures_util::future::join_all;
use parking_lot::Mutex;
use sha2::{Digest, Sha256};
use tokio::net::unix::pipe::Receiver;
use tokio_util::sync::CancellationToken;

use super::server::{PIPE_DRAIN_LIMIT, SHUTDOWN_GRACE, Server, Tail, Worktree, stamp_of};
use super::{Definition, Definitions, Key, Location, State, locate};

const LOCATING: &str = "codenav-locating";

/// What the manager asks of the daemon.
pub trait Host: Send + Sync + 'static {
    fn definitions(&self, repository: &str) -> BoxFuture<Definitions>;
    /// The files of the folder that the git pathspecs name.
    fn inputs(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        globs: &[String],
    ) -> BoxFuture<Result<Vec<String>, String>>;
    fn worktree(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        since: &str,
    ) -> BoxFuture<Result<Worktree, String>>;
    /// Runs the work once no review has needed a server for a while. Called with a lock held, so it must not run it itself.
    fn idle_stop(&self, work: Box<dyn FnOnce() -> BoxFuture<()> + Send>) -> FuncTimer;
    fn changed(&self, key: &Key, documents: Vec<String>);
    fn logf(&self, line: &str);
}

pub struct Config {
    pub bin_dir: String,
    pub reap_dir: String,
    pub host: Arc<dyn Host>,
}

pub struct Manager {
    cfg: Config,
    life: Lifetime,
    entries: Mutex<HashMap<Key, Arc<Entry>>>,
    /// The inputs that each workspace was last prepared from.
    prepared: Mutex<HashMap<Key, String>>,
}

/// One language in one workspace. Whoever needs both locks takes that of the manager's entries first.
struct Entry {
    key: Key,
    held: Mutex<Held>,
}

struct Held {
    def: Definition,
    server: Option<Arc<Server>>,
    state: State,
    detail: String,
    started: SystemTime,
    needers: BTreeSet<String>,
    idle: Option<(u64, FuncTimer)>,
    idle_timers: u64,
    start: Start,
    launching: bool,
}

/// How far the last start has come.
#[derive(Clone, Default)]
struct Start {
    /// The program was found or is missing, and without a preparation the server runs or has failed.
    settled: CancellationToken,
    /// The server runs or has failed.
    launched: CancellationToken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Needed {
    pub key: Key,
    pub file: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub state: State,
    pub detail: String,
    /// While it is starting.
    pub started_at: Option<SystemTime>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Question {
    Definition,
    References,
    Hover,
}

impl Question {
    pub fn parse(kind: &str) -> Result<Question, String> {
        match kind {
            "definition" => Ok(Question::Definition),
            "references" => Ok(Question::References),
            "hover" => Ok(Question::Hover),
            _ => Err(format!(
                "kind {} is not a question; ask definition, references or hover",
                quote(kind)
            )),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub language: String,
    pub program: String,
    pub locations: Vec<Location>,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AskError {
    /// With the file that no server serves.
    NoLanguage(String),
    Ended(CtxError),
    Failed(String),
}

impl Display for AskError {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            AskError::NoLanguage(path) => write!(
                to,
                "no language server serves {path}: no built-in or set definition names the extension {}. Add one with `attn nav set`",
                quote(ext(path))
            ),
            AskError::Ended(ended) => ended.fmt(to),
            AskError::Failed(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for AskError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Running {
    pub key: Key,
    pub program: String,
    /// Zero while no process runs.
    pub pid: i32,
    pub status: Status,
    pub needers: Vec<String>,
}

/// Ends the servers that an earlier daemon left.
pub async fn reap(clock: &Clock, dir: &str) -> Vec<ReapResult> {
    let results = reap_dir(clock, dir, SHUTDOWN_GRACE).await;
    let ended = results
        .iter()
        .filter(|result| result.outcome != ReapOutcome::Survived);
    let records: Vec<String> = ended.map(|result| result.path.clone()).collect();
    files::run(move |fs| {
        for record in records.iter().filter(|record| !record.is_empty()) {
            let _ = remove_entry(fs, record);
        }
    })
    .await;
    results
}

impl Held {
    fn status(&self) -> Status {
        let mut status = Status {
            state: self.state,
            detail: self.detail.clone(),
            started_at: None,
        };
        let mut started = self.started;
        if let Some(server) = &self.server {
            (status.state, status.detail) = server.status();
            started = server.reloaded_at().unwrap_or(started);
        }
        if status.state == State::Starting {
            status.started_at = Some(started);
        }
        status
    }

    fn fail(&mut self, why: String) {
        self.state = State::Failed;
        self.detail = why;
    }

    fn needers(&self) -> Vec<String> {
        self.needers.iter().cloned().collect()
    }
}

impl Manager {
    pub fn new(cfg: Config) -> Arc<Manager> {
        Arc::new(Manager {
            cfg,
            life: Lifetime::new(),
            entries: Mutex::default(),
            prepared: Mutex::default(),
        })
    }

    /// Starts a server for each language of the files, and keeps them while the document needs them.
    pub async fn need(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        document: &str,
        repository: &str,
        paths: &[String],
    ) -> Vec<Needed> {
        let defs = self.cfg.host.definitions(repository).await;
        let mut needed: Vec<Needed> = Vec::new();
        for file in paths {
            let Some((language, def)) = defs.language_of(file) else {
                continue;
            };
            let key = workspace(language, def, repository, file).await;
            if needed.iter().any(|needed| needed.key == key) {
                continue;
            }
            let _ = ctx.wait(self.ensure(&key, def, document, false)).await;
            let file = file.clone();
            needed.push(Needed { key, file });
        }
        needed
    }

    /// The document needs no server any more.
    pub fn release(self: &Arc<Self>, document: &str) {
        for entry in self.entries.lock().values() {
            let mut held = entry.held.lock();
            if held.needers.remove(document) {
                self.arm_idle(entry, &mut held);
            }
        }
    }

    async fn ensure(
        self: &Arc<Self>,
        key: &Key,
        def: &Definition,
        document: &str,
        restart: bool,
    ) -> Arc<Entry> {
        let (entry, start) = {
            let mut entries = self.entries.lock();
            let entry = entries.entry(key.clone()).or_insert_with(|| {
                Arc::new(Entry {
                    key: key.clone(),
                    held: Mutex::new(Held {
                        def: def.clone(),
                        server: None,
                        state: State::Missing,
                        detail: String::new(),
                        started: UNIX_EPOCH,
                        needers: BTreeSet::new(),
                        idle: None,
                        idle_timers: 0,
                        start: Start::default(),
                        launching: false,
                    }),
                })
            });
            let entry = entry.clone();
            let mut held = entry.held.lock();
            if !document.is_empty() && held.needers.insert(document.into()) {
                held.idle = None;
            }
            let state = held.status().state;
            let starts = !held.launching
                && match state {
                    State::Failed => restart,
                    State::Missing => true,
                    State::Starting | State::Ready => false,
                };
            if starts {
                self.start(&entry, &mut held, def);
            }
            self.arm_idle(&entry, &mut held);
            let start = held.start.clone();
            drop(held);
            (entry, start)
        };
        start.settled.cancelled().await;
        entry
    }

    fn start(self: &Arc<Self>, entry: &Arc<Entry>, held: &mut Held, def: &Definition) {
        let start = Start::default();
        held.def = def.clone();
        let shown = held.status();
        (held.state, held.detail) = (shown.state, shown.detail);
        held.server = None;
        held.launching = true;
        held.start = start.clone();
        let (manager, entry) = (self.clone(), entry.clone());
        let def = def.clone();
        let work = async move {
            manager.serve(&entry, def, &start).await;
        };
        if !self.life.go("code-nav-server", work) {
            held.fail("the daemon is stopping".into());
            held.launching = false;
            held.start.settled.cancel();
            held.start.launched.cancel();
        }
    }

    /// Finds the program, prepares the workspace, starts the server and runs it to its exit. Nothing that the host does for
    /// the server is waited for after that.
    async fn serve(self: &Arc<Self>, entry: &Arc<Entry>, def: Definition, start: &Start) {
        let launched = self.launch(entry, def, start).await;
        let Some((server, started, is_needed)) = launched else {
            return;
        };
        let beginning = async {
            if is_needed {
                server.initialize(self.life.ctx(), &*self.cfg.host).await;
            } else {
                server.stop().await;
            }
            std::future::pending().await
        };
        tokio::select! {
            () = server.run(started) => {}
            () = beginning => {}
        }
    }

    async fn launch(
        self: &Arc<Self>,
        entry: &Arc<Entry>,
        def: Definition,
        start: &Start,
    ) -> Option<(Arc<Server>, super::server::Started, bool)> {
        let (bin_dir, name) = (self.cfg.bin_dir.clone(), def.command[0].clone());
        pausepoint::at(LOCATING).await;
        let program = match files::outside(move |fs| locate(fs, &bin_dir, &name)).await {
            Ok(program) => program,
            Err(missing) => {
                {
                    let mut held = entry.held.lock();
                    held.state = State::Missing;
                    held.detail = missing.to_string();
                    held.launching = false;
                }
                start.settled.cancel();
                start.launched.cancel();
                return None;
            }
        };
        let is_prepared = def.prepare.is_some();
        if let Some(prepare) = &def.prepare {
            {
                let mut held = entry.held.lock();
                held.state = State::Starting;
                held.detail = format!("preparing: {}", prepare.command[0]);
                held.started = clock::process().now();
            }
            start.settled.cancel();
            let prepared = self.prepare(&entry.key, &def).await;
            let failed = if self.is_current(entry) {
                prepared.err()
            } else {
                Some("the server stopped before it started: no shown review needs it".into())
            };
            if let Some(why) = failed {
                {
                    let mut held = entry.held.lock();
                    held.fail(why);
                    held.launching = false;
                }
                start.launched.cancel();
                self.tell_of(entry);
                return None;
            }
        }
        let changed = {
            let (manager, entry) = (Arc::downgrade(self), Arc::downgrade(entry));
            Box::new(move || tell(&manager, &entry))
        };
        let reap_dir = &self.cfg.reap_dir;
        let made = Server::start(entry.key.clone(), def, program, reap_dir, changed).await;
        let launched = match made {
            Err(why) => {
                let mut held = entry.held.lock();
                held.fail(why);
                held.launching = false;
                None
            }
            Ok((server, started)) => {
                let server = Arc::new(server);
                let entries = self.entries.lock();
                let is_needed = is_in(&entries, entry);
                {
                    let mut held = entry.held.lock();
                    held.state = State::Starting;
                    held.detail.clear();
                    if !is_prepared {
                        held.started = clock::process().now();
                    }
                    held.server = Some(server.clone());
                    held.launching = false;
                }
                drop(entries);
                Some((server, started, is_needed))
            }
        };
        start.settled.cancel();
        start.launched.cancel();
        if is_prepared {
            self.tell_of(entry);
        }
        launched
    }

    fn is_current(&self, entry: &Arc<Entry>) -> bool {
        is_in(&self.entries.lock(), entry)
    }

    /// Tells the documents that need the entry, unless it has been stopped.
    fn tell_of(&self, entry: &Arc<Entry>) {
        if self.is_current(entry) {
            let needers = entry.held.lock().needers();
            self.cfg.host.changed(&entry.key, needers);
        }
    }

    async fn prepare(&self, key: &Key, def: &Definition) -> Result<(), String> {
        let Some(prepare) = &def.prepare else {
            return Ok(());
        };
        let ctx = self.life.ctx();
        let inputs = self.cfg.host.inputs(ctx, &key.folder, &prepare.inputs);
        let inputs = ctx.wait(inputs).await;
        let inputs = inputs.unwrap_or_else(|ended| Err(ended.to_string()));
        let inputs = inputs.map_err(|err| {
            let globs = prepare.inputs.join(" ");
            format!("list the prepare inputs [{globs}]: {err}")
        })?;
        let folder = key.folder.clone();
        let signature = files::outside(move |fs| inputs_signature(fs, &folder, inputs)).await;
        if self.prepared.lock().get(key) == Some(&signature) {
            return Ok(());
        }
        let ran = run_in(ctx, &key.folder, &prepare.command).await;
        ran.map_err(|(err, said)| {
            let command = prepare.command.join(" ");
            format!("prepare [{command}]: {err}: {said}")
        })?;
        self.prepared.lock().insert(key.clone(), signature);
        Ok(())
    }

    fn arm_idle(self: &Arc<Self>, entry: &Arc<Entry>, held: &mut Held) {
        if !held.needers.is_empty() || held.idle.is_some() {
            return;
        }
        held.idle_timers += 1;
        let number = held.idle_timers;
        let (manager, idle) = (Arc::downgrade(self), Arc::downgrade(entry));
        let timer = self.cfg.host.idle_stop(Box::new(move || {
            Box::pin(async move {
                if let (Some(manager), Some(entry)) = (manager.upgrade(), idle.upgrade()) {
                    manager.stop_idle(&entry, number).await;
                }
            })
        }));
        held.idle = Some((number, timer));
    }

    async fn stop_idle(&self, entry: &Arc<Entry>, number: u64) {
        let server = {
            let mut entries = self.entries.lock();
            let held = entry.held.lock();
            let is_last = held.idle.as_ref().is_some_and(|(last, _)| *last == number);
            if !is_last || !is_in(&entries, entry) {
                return;
            }
            entries.remove(&entry.key);
            held.server.clone()
        };
        if let Some(server) = server {
            self.cfg.host.logf(&format!(
                "code navigation: stopping {}, which no shown review needs",
                entry.key
            ));
            server.stop().await;
        }
    }

    pub fn state(&self, key: &Key) -> Status {
        let entries = self.entries.lock();
        let entry = entries.get(key);
        entry.map_or_else(Status::default, |entry| entry.held.lock().status())
    }

    /// Asks about the name at a place. The answer names the language and its program also when it failed.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub async fn ask(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        document: &str,
        repository: &str,
        path: &str,
        line: i64,
        character: i64,
        question: Question,
    ) -> (Answer, Result<(), AskError>) {
        let mut answer = Answer::default();
        let defs = self.cfg.host.definitions(repository).await;
        let Some((language, def)) = defs.language_of(path) else {
            return (answer, Err(AskError::NoLanguage(path.into())));
        };
        answer.language = language.into();
        answer.program.clone_from(&def.command[0]);
        let key = workspace(language, def, repository, path).await;
        let asked = async {
            let starting = self.ensure(&key, def, document, true);
            let entry = ctx.wait(starting).await.map_err(AskError::Ended)?;
            let server = await_server(ctx, &entry).await?;
            server.await_ready(ctx).await?;
            let telling = server.bring_up_to_date(ctx, &*self.cfg.host, path);
            ctx.wait(telling).await.map_err(AskError::Ended)??;
            let mut params = Server::position(path, line, character);
            match question {
                Question::Definition => {
                    let asking = server.locations(ctx, "textDocument/definition", &params);
                    answer.locations = asking.await?;
                }
                Question::References => {
                    params["context"] = serde_json::json!({"includeDeclaration": false});
                    let asking = server.locations(ctx, "textDocument/references", &params);
                    answer.locations = asking.await?;
                }
                Question::Hover => answer.text = server.hover(ctx, &params).await?,
            }
            Ok(())
        };
        let asked = asked.await;
        (answer, asked)
    }

    pub fn running(&self) -> Vec<Running> {
        let entries = self.entries.lock();
        let running = entries.values().map(|entry| {
            let held = entry.held.lock();
            let (program, pid) = match &held.server {
                Some(server) => (server.program.clone(), server.pid),
                None => (held.def.command[0].clone(), 0),
            };
            Running {
                key: entry.key.clone(),
                program,
                pid,
                status: held.status(),
                needers: held.needers(),
            }
        });
        let mut running: Vec<Running> = running.collect();
        running.sort_by_key(|running| running.key.to_string());
        running
    }

    /// Ends every server, and refuses to start another.
    pub async fn stop(&self) {
        self.life.end();
        let entries = std::mem::take(&mut *self.entries.lock());
        let servers = entries.values().filter_map(|entry| {
            let mut held = entry.held.lock();
            held.idle = None;
            held.server.clone()
        });
        let servers: Vec<Arc<Server>> = servers.collect();
        join_all(servers.iter().map(|server| server.stop())).await;
        self.life.wait(|_| {}).await;
    }
}

fn is_in(entries: &HashMap<Key, Arc<Entry>>, entry: &Arc<Entry>) -> bool {
    let current = entries.get(&entry.key);
    current.is_some_and(|current| Arc::ptr_eq(current, entry))
}

fn tell(manager: &Weak<Manager>, entry: &Weak<Entry>) {
    if let (Some(manager), Some(entry)) = (manager.upgrade(), entry.upgrade()) {
        manager.tell_of(&entry);
    }
}

async fn workspace(language: &str, def: &Definition, repository: &str, path: &str) -> Key {
    let (def, repository, path) = (def.clone(), repository.to_string(), path.to_string());
    let folder = files::outside(move |fs| def.workspace_folder(fs, &repository, &path)).await;
    Key {
        folder,
        language: language.into(),
    }
}

async fn await_server(ctx: &CancelCtx, entry: &Entry) -> Result<Arc<Server>, AskError> {
    let launched = entry.held.lock().start.launched.clone();
    let launched = ctx.wait(launched.cancelled()).await;
    launched.map_err(AskError::Ended)?;
    let held = entry.held.lock();
    let failed = || AskError::Failed(held.detail.clone());
    held.server.clone().ok_or_else(failed)
}

/// Runs a command, and answers a failure with the end of what it wrote. When the context ends it kills the command and what
/// that started, and waits for neither's output.
async fn run_in(ctx: &CancelCtx, folder: &str, command: &[String]) -> Result<(), (String, String)> {
    let failed = |why: String| (why, String::new());
    let mut starting = process::command(&command[0]);
    starting.args(&command[1..]).current_dir(folder);
    starting.process_group(0).stdin(Stdio::null());
    let piped = std::io::pipe().and_then(|(reader, writer)| {
        starting.stdout(writer.try_clone()?).stderr(writer);
        Receiver::from_owned_fd(reader.into())
    });
    let output = piped.map_err(|err| failed(os_error(&err)))?;
    let started = process::spawn(START_DEADLINE, starting).await;
    let mut child = started.map_err(|err| failed(start_error(&command[0], &err)))?;
    let mut said = Tail::default();
    let running = process::drained(PIPE_DRAIN_LIMIT, child.wait(), said.read_from(output));
    let ended = match ctx.wait(running).await {
        Ok((ended, _)) => ended,
        Err(ended) => {
            process::kill_group(&child);
            let _ = process::reap_group(&mut child).await;
            return Err(failed(ended.to_string()));
        }
    };
    let error = exit_of(&ended).error;
    if error.is_empty() {
        Ok(())
    } else {
        Err((error, said.text()))
    }
}

fn inputs_signature(fs: &Fs, folder: &str, mut inputs: Vec<String>) -> String {
    inputs.sort();
    let mut sum = Sha256::new();
    for input in inputs {
        sum.update(match stamp_of(fs, &join(&[folder, &input])) {
            None => format!("{input} gone\n"),
            Some((size, modified)) => format!("{input} {size} {modified}\n"),
        });
    }
    sum.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
