use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_foundation::command;
use attn_foundation::command::{
    HandlerError, ModuleFilesArgs, ModuleProgramsArgs, ModuleStartArgs, ModuleStopArgs, Then,
    refuse,
};
use attn_foundation::config;
use attn_foundation::launchenv::{
    active_attn_executable, look_path, with_active_attn_first, without,
};
use attn_foundation::setting::MODULES_ENABLED;
use attn_machine::procreap::ReapOutcome;
use attn_machine::run::start_error;
use attn_machine::supervise::{
    Exit, Phase, START_DEADLINE, Snapshot, StartFunc, SuperviseError, Supervisor, exit_of,
};
use attn_machine::{procreap, supervise};
use attn_modules::modules;
use attn_modules::modules::{
    Change, Manifest, Program, RESERVED_NAME, Source, Start, When, codes, decode_value,
    format_path, stamp_untyped,
};
use attn_protocol::{
    ModuleFilesResult, ModuleProgramListing, ModuleProgramSetMessage, ModuleProgramSetResultEvent,
    ModuleProgramsEvent, ModuleProgramsResult, ModuleScreenProgram, NotificationSeverity,
    ProfileID,
};
use attn_rt::files::Fs;
use attn_rt::gojson::Raw;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{duration_string, filepath, rfc3339_local};
use attn_rt::receive::{Beside, From, Recovery, Rules, own_view};
use attn_rt::{
    BoxFuture, CancelCtx, Clock, CtxError, Lifetime, files, gojson, golang, pausepoint, process,
};
use attn_store::NotificationRecord;
use parking_lot::Mutex;
use serde::{Deserialize, Deserializer, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::unix::pipe;
use tokio::process::ChildStdout;
use tokio_util::sync::CancellationToken;

use crate::handed_values::stamp_program_typed;
use crate::module_data::refuse_surface_write;
use crate::prelude::*;
use crate::program_home::not_connected;
use attnd_base::daemon::facts::NOTIFICATION_CREATED;
use attnd_base::modules::module_source::refused_module;
use attnd_base::pausepoints;
use attnd_base::sessions::harness_executable::why_no_executable;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::modules::module_commands::CommandRun;
use attnd_state::modules::module_data::{ModuleKey, Trees};
use attnd_state::modules::module_programs::{
    AT_HOME, EveryProgram, LocalProcess, OnCallProgram, Process, ProgramKey, ProgramProcess,
    Programs, ProgramsForHome, State, Stdin,
};

// Go's own number and receipt: the grace that the plugin reaper gives a plugin; the test adapter exits within milliseconds
// of its stdin closing.
const STOP_GRACE: Duration = Duration::from_secs(3);

// Go's own number and receipt: Glance's telegram program writes the longest lines, its first put of every chat it shows:
// 4.3 KB on its fake's four chats, and 2.0 MB on ten chats of fifteen messages each at its own limits (300 four-byte
// characters, five 2 KB links and six reactions a message).
pub(super) const LINE_MAX: usize = 16 << 20;

const STOP_TIMER: &str = "module-program-stop";

const EVERY_TIMER: &str = "module-program-every";

const NOTIFICATION_PROGRAM_PARKED: &str = "module_program_parked";

#[methods]
impl ProgramKey {
    pub fn on(profile: &str, module: &str, program: &str, machine: &str) -> ProgramKey {
        ProgramKey {
            profile: profile.into(),
            module: module.into(),
            program: program.into(),
            machine: machine.into(),
        }
    }

    pub fn is_at_home(&self) -> bool {
        self.machine == AT_HOME
    }

    /// The name that the program has on every machine.
    pub fn child(&self) -> String {
        format!("{}.{}.{}", self.profile, self.module, self.program)
    }
}

#[methods]
impl Programs {
    pub fn new(d: &Weak<Daemon>, clock: Clock) -> Programs {
        let (parked, logs) = (d.clone(), d.clone());
        let sup = Supervisor::new(supervise::Options {
            clock,
            log_dir: None,
            on_change: None,
            on_give_up: Some(Arc::new(move |child, snapshot| {
                let d = parked.upgrade();
                Box::pin(async move {
                    if let Some(d) = d {
                        d.notify_program_parked(&child, snapshot).await;
                    }
                })
            })),
            logf: Arc::new(move |message| {
                if let Some(d) = logs.upgrade() {
                    d.logf(&message);
                }
            }),
            connected_on_start: true,
        });
        Programs {
            sup,
            state: Mutex::default(),
            for_home: ProgramsForHome::default(),
        }
    }

    fn keys(&self, of: impl Fn(&ProgramKey) -> bool) -> Vec<ProgramKey> {
        let state = self.state.lock();
        state.keys.values().filter(|key| of(key)).cloned().collect()
    }

    fn is_current(&self, p: &Arc<ProgramProcess>) -> bool {
        let state = self.state.lock();
        let current = state.processes.get(&p.key);
        current.is_some_and(|current| Arc::ptr_eq(current, p))
    }
}

#[methods]
impl Stdin {
    async fn write(&self, mut line: &[u8]) -> Result<(), String> {
        let gone = || "write |1: file already closed".to_owned();
        let _turn = self.turn.lock().await;
        let pipe = self.pipe.lock().clone().ok_or_else(gone)?;
        let writing = async {
            while !line.is_empty() {
                pipe.writable().await?;
                match pipe.try_write(line) {
                    Ok(written) => line = &line[written..],
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(err) => return Err(err),
                }
            }
            Ok(())
        };
        tokio::select! {
            biased;
            () = self.closed.cancelled() => Err(gone()),
            written = writing => written.map_err(|err| format!("write |1: {}", os_error(&err))),
        }
    }

    fn close(&self) {
        self.closed.cancel();
        self.pipe.lock().take();
    }
}

/// What a program writes to its stdout, line by line.
pub(super) struct ProgramLines {
    out: BufReader<ChildStdout>,
    line: Vec<u8>,
}

impl ProgramLines {
    pub(super) fn new(out: ChildStdout) -> ProgramLines {
        ProgramLines {
            out: BufReader::new(out),
            line: Vec::new(),
        }
    }

    /// The next line that is not blank, without the space around it. None at the end, and an error for a line for which attn
    /// ends the program.
    pub(super) async fn next(&mut self) -> Result<Option<String>, String> {
        loop {
            let chunk: &[u8] = self.out.fill_buf().await.unwrap_or(&[]);
            let ended = chunk.is_empty();
            let end = chunk.iter().position(|byte| *byte == b'\n');
            let taken = end.map_or(chunk.len(), |end| end + 1);
            self.line.extend_from_slice(&chunk[..taken]);
            self.out.consume(taken);
            if self.line.len() > LINE_MAX {
                return Err(format!(
                    "a line longer than {LINE_MAX} bytes, so attn ends the program"
                ));
            }
            if end.is_none() && !ended {
                continue;
            }
            let whole = std::mem::take(&mut self.line);
            let said = golang::tolerant_text(&whole);
            let said = said.trim();
            if !said.is_empty() {
                return Ok(Some(said.to_owned()));
            }
            if ended {
                return Ok(None);
            }
        }
    }
}

#[methods]
impl LocalProcess {
    async fn write(&self, line: &[u8]) -> Result<(), String> {
        self.stdin.write(line).await
    }

    /// Asks the process to end by closing its stdin, and kills its group when it has not ended after a grace.
    fn end(&self, life: &Lifetime, clock: &Clock) {
        self.stdin.close();
        let kill = self.kill.clone();
        let late = life.after_func(clock, STOP_TIMER, STOP_GRACE, move || {
            Box::pin(async move { kill.notify_one() })
        });
        late.detach();
    }

    /// Waits for the process and ends what it left in its group. Called once.
    async fn wait(&self) -> Exit {
        let child = self.child.lock().take();
        let mut child = child.expect("a program is waited for once");
        let ended = loop {
            tokio::select! {
                ended = process::reap_group(&mut child) => break ended,
                () = self.kill.notified() => process::kill_group(&child),
            }
        };
        self.stdin.close();
        exit_of(&ended)
    }

    async fn remove_record(&self) -> Result<(), String> {
        let record = self.record.clone();
        let removed = files::run(move |fs| procreap::remove_entry(fs, &record));
        removed.await.map_err(|err| err.to_string())
    }
}

#[methods]
impl Process {
    fn pid(&self) -> i32 {
        match self {
            Process::Here(process) => process.pid,
            Process::OnOutpost(process) => process.pid,
        }
    }

    async fn write(&self, line: &[u8]) -> Result<(), String> {
        match self {
            Process::Here(process) => process.write(line).await,
            Process::OnOutpost(process) => process.write(line),
        }
    }

    fn end(&self, life: &Lifetime, clock: &Clock) {
        match self {
            Process::Here(process) => process.end(life, clock),
            Process::OnOutpost(process) => process.end(),
        }
    }

    async fn wait(&self) -> Exit {
        match self {
            Process::Here(process) => process.wait().await,
            Process::OnOutpost(process) => process.wait().await,
        }
    }

    /// Whether it is on an outpost whose link closed and has not been found there again.
    fn is_away(&self) -> bool {
        matches!(self, Process::OnOutpost(process) if process.is_away())
    }

    async fn until_attached(&self) {
        if let Process::OnOutpost(process) = self {
            process.until(|now| !now.is_away).await;
        }
    }

    async fn remove_record(&self) -> Result<(), String> {
        match self {
            Process::Here(process) => process.remove_record().await,
            Process::OnOutpost(_) => Ok(()),
        }
    }
}

#[methods]
impl ProgramProcess {
    pub fn source(&self) -> Arc<Source> {
        self.source.lock().clone()
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    pub fn stops(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    pub async fn say(&self, line: &impl Serialize) -> Result<(), String> {
        let mut line = golang::json(line).map_err(|err| err.to_string())?;
        line.push('\n');
        self.process.write(line.as_bytes()).await
    }

    pub(super) async fn write_log(self: &Arc<Self>, line: String) {
        if self.log.is_none() {
            return;
        }
        let p = self.clone();
        files::run(move |_| {
            if let Some(mut log) = p.log.as_ref() {
                let _ = log.write_all(line.as_bytes());
            }
        })
        .await;
    }
}

fn program_log_path(store: &modules::Store, key: &ProgramKey) -> String {
    let name = match key.is_at_home() {
        true => format!("{}.log", key.child()),
        false => format!("{}.{}.log", key.child(), key.machine),
    };
    filepath::join(&[&store.program_logs(), &name])
}

/// Why a machine did not start a program.
pub enum NoStart {
    /// It has no command of that name.
    Lacks {
        command: String,
        why: String,
    },
    Failed(String),
}

impl fmt::Display for NoStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (NoStart::Lacks { why, .. } | NoStart::Failed(why)) = self;
        f.write_str(why)
    }
}

impl std::convert::From<String> for NoStart {
    fn from(why: String) -> NoStart {
        NoStart::Failed(why)
    }
}

/// A program that attn keeps running, as its supervisor sees it.
struct Supervised {
    d: Arc<Daemon>,
    p: Arc<ProgramProcess>,
}

impl supervise::Process for Supervised {
    fn wait(&self) -> BoxFuture<Exit> {
        let (d, p) = (self.d.clone(), self.p.clone());
        Box::pin(async move { d.await_program_end(&p).await })
    }

    fn kill(&self) -> Result<(), String> {
        self.d.end_program(&self.p);
        Ok(())
    }
}

/// Go reads a list that holds null as one that holds the zero value there.
fn zeroed_list<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(
    from: D,
) -> Result<Option<Vec<T>>, D::Error> {
    let items = Option::<Vec<Option<T>>>::deserialize(from)?;
    Ok(items.map(|items| items.into_iter().map(Option::unwrap_or_default).collect()))
}

gojson::from_json! {
    struct ProgramChange {
        put: Option<Vec<String>> as "zeroed_list",
        remove: Option<Vec<String>> as "zeroed_list",
        | value,
    }

    struct ProgramLine {
        put: Option<Vec<String>> as "zeroed_list",
        remove: Option<Vec<String>> as "zeroed_list",
        changes: Option<Vec<Raw>>,
        run: String,
        outcome: String,
        reason: String,
        get: Option<Vec<String>> as "zeroed_list",
        surface: String,
        ops: Option<Vec<Raw>>,
        event: String,
        tile: String,
        | value,
        result,
        hello,
        nodes,
    }
}

fn change_of(
    put: Option<Vec<String>>,
    remove: Option<Vec<String>>,
    value: &Raw,
) -> Result<Change, String> {
    match (put, remove) {
        (Some(path), None) => match decode_value(value.text().as_bytes()) {
            Ok(value) => Ok(Change::put(path, value)),
            Err(err) => Err(format!("put {}: {err}", format_path(&path))),
        },
        (None, Some(path)) => Ok(Change::remove(path)),
        _ => Err("a change gives one put or one remove".into()),
    }
}

#[methods]
impl Daemon {
    async fn launch_program(
        self: &Arc<Self>,
        key: &ProgramKey,
        source: &Arc<Source>,
        program: &Program,
    ) -> Result<Arc<ProgramProcess>, String> {
        let (d, of, version) = (self.clone(), key.clone(), source.clone());
        let prepared = files::run(move |fs| {
            let store = &d.modules.store;
            let log = d.open_program_log(fs, &of);
            let dir = store.run_folder(fs, &of.profile, &of.program, &version);
            let dir = dir.map_err(|err| err.to_string())?;
            let kept = store.files_folder(&of.profile, &of.module);
            filepath::mkdir_all(fs, &kept, 0o700).map_err(|err| err.to_string())?;
            Ok::<_, String>((log, dir, kept))
        });
        let (log, dir, kept) = prepared.await?;
        let errors = match &log {
            Some(log) => log.try_clone().map_err(|err| os_error(&err))?.into(),
            None => Stdio::null(),
        };
        let started = self.start_program_process(key, &program.run, &dir, &kept, errors);
        let (process, out) = started.await.map_err(|why| why.to_string())?;
        pausepoint::at(pausepoints::MODULE_PROGRAM_LAUNCHED).await;
        let p = self.keep_process(key, source, Process::Here(Box::new(process)), log);
        let (d, reads) = (self.clone(), p.clone());
        self.transports.go("readProgramLines", async move {
            d.read_program_lines(&reads, out).await;
            reads.read.cancel();
        });
        Ok(p)
    }

    async fn launch_on_outpost(
        self: &Arc<Self>,
        key: &ProgramKey,
        source: &Arc<Source>,
        program: &Program,
        stopped: &CancellationToken,
    ) -> Result<Arc<ProgramProcess>, String> {
        let started = self.start_on_outpost(key, source, program, stopped);
        let (process, line, tell_end) = started.await?;
        let (d, of) = (self.clone(), key.clone());
        let log = files::run(move |fs| d.open_program_log(fs, &of)).await;
        let p = self.keep_process(key, source, Process::OnOutpost(process), log);
        let (d, reads) = (self.clone(), p.clone());
        self.transports.go("readProgramOnOutpost", async move {
            if let Process::OnOutpost(process) = &reads.process {
                let exit = d.read_outpost_program(&reads, process, line).await;
                let _ = tell_end.send(exit);
            }
            reads.read.cancel();
        });
        Ok(p)
    }

    fn keep_process(
        &self,
        key: &ProgramKey,
        source: &Arc<Source>,
        process: Process,
        log: Option<File>,
    ) -> Arc<ProgramProcess> {
        let p = Arc::new(ProgramProcess {
            key: key.clone(),
            source: Mutex::new(source.clone()),
            process,
            started: self.clock.now(),
            log,
            stopped: AtomicBool::new(false),
            read: CancellationToken::new(),
            exited: CancellationToken::new(),
            logged_undeclared: Mutex::default(),
        });
        let mut state = self.modules.programs.state.lock();
        state.processes.insert(key.clone(), p.clone());
        p
    }

    /// Starts a program in the folder that holds its files, in a process group of its own and with a process record.
    pub(super) async fn start_program_process(
        &self,
        key: &ProgramKey,
        run: &[String],
        dir: &str,
        kept: &str,
        errors: Stdio,
    ) -> Result<(LocalProcess, ChildStdout), NoStart> {
        let attn = files::outside(active_attn_executable).await;
        let data_dir = self.data_root.to_string_lossy().into_owned();
        let routing = files::run(move |fs| config::routing_env(fs, &data_dir)).await;
        let mut extra = vec![
            format!("ATTN_MODULE={}", key.module),
            format!("ATTN_MODULE_PROGRAM={}", key.program),
            format!("ATTN_MODULE_FILES={kept}"),
            format!("ATTN_MODULE_PROFILE={}", key.profile),
        ];
        extra.extend(routing);
        if !attn.is_empty() {
            extra.push(format!("ATTN_WRAPPER_PATH={attn}"));
        }
        let env = self.plugin_command_env(&extra).await;
        let env = without(
            &env,
            &[
                "ATTN_TERMINAL_ID",
                "ATTN_SESSION_ID",
                "ATTN_AGENT",
                "ATTN_INSIDE_APP",
            ],
        );
        let env = with_active_attn_first(&env, &attn);
        let name = run.first().cloned().unwrap_or_default();
        let named = name.clone();
        let found = files::outside(move |fs| match named.contains('/') {
            true => Ok(named),
            false => look_path(fs, &named).ok_or_else(|| NoStart::Lacks {
                why: why_no_executable(fs, &named),
                command: named,
            }),
        });
        let found = found.await?;
        let mut command = process::command(&found);
        command.arg0(&name).args(run.iter().skip(1));
        command.current_dir(dir).env_clear().process_group(0);
        command.envs(env.iter().filter_map(|set| set.split_once('=')));
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(errors);
        let started = process::spawn(START_DEADLINE, command).await;
        let mut child = started.map_err(|err| start_error(&found, &err))?;
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
        let (Some(pid), Some(stdin), Some(out)) = (pid, child.stdin.take(), child.stdout.take())
        else {
            return Err(format!("{name} started without its pipes").into());
        };
        let stdin = stdin.into_owned_fd().and_then(pipe::Sender::from_owned_fd);
        let stdin = match stdin {
            Ok(stdin) => stdin,
            Err(err) => {
                process::kill_group(&child);
                let _ = process::reap_group(&mut child).await;
                return Err(os_error(&err).into());
            }
        };
        let records = self.modules.store.process_records();
        let record = filepath::join(&[&records, &format!("{}-{pid}.json", key.child())]);
        let (at, id, args) = (record.clone(), key.child(), run.to_vec());
        let recorded =
            files::run(move |fs| procreap::Entry::new(fs, &id, pid, pid, &args).write(fs, &at));
        if let Err(err) = recorded.await {
            self.logf(&format!(
                "module {} program {}: recording process {pid}: {err}",
                key.module, key.program
            ));
        }
        let process = LocalProcess {
            child: Mutex::new(Some(child)),
            pid,
            record,
            stdin: Stdin {
                turn: tokio::sync::Mutex::default(),
                pipe: Mutex::new(Some(Arc::new(stdin))),
                closed: CancellationToken::new(),
            },
            kill: Arc::default(),
        };
        Ok((process, out))
    }

    fn open_program_log(&self, fs: &Fs, key: &ProgramKey) -> Option<File> {
        let store = &self.modules.store;
        let dir = store.program_logs();
        if let Err(err) = filepath::mkdir_all(fs, &dir, 0o700) {
            self.logf(&format!("module program log {dir}: {err}"));
            return None;
        }
        let path = program_log_path(store, key);
        let mut how = OpenOptions::new();
        how.create(true).append(true);
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        match fs.open(&how, &path) {
            Ok(mut log) => {
                let now = rfc3339_local(self.clock.now());
                let (program, module) = (&key.program, &key.module);
                let _ = writeln!(log, "\n=== {now} starting {program} of {module} ===");
                Some(log)
            }
            Err(err) => {
                let why = os_error(&err);
                self.logf(&format!("module program log: open {path}: {why}"));
                None
            }
        }
    }

    /// Waits for the process and settles what it was still to answer. Called once for each process.
    async fn await_program_end(self: &Arc<Self>, p: &Arc<ProgramProcess>) -> Exit {
        let exit = p.process.wait().await;
        p.read.cancelled().await;
        if let Err(err) = p.process.remove_record().await {
            self.logf(&format!(
                "module {} program {}: removing its process record: {err}",
                p.key.module, p.key.program
            ));
        }
        let now = rfc3339_local(self.clock.now());
        p.write_log(format!("=== {now} ended: {exit} ===\n")).await;
        {
            let mut state = self.modules.programs.state.lock();
            let current = state.processes.get(&p.key);
            if current.is_some_and(|current| Arc::ptr_eq(current, p)) {
                state.processes.remove(&p.key);
            }
            if let Some(o) = state.on_call.get(&p.key) {
                let mut o = o.lock();
                if o.process.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, p)) {
                    o.process = None;
                }
            }
        }
        self.end_unanswered_runs(p).await;
        pausepoint::at(pausepoints::MODULE_PROGRAM_ENDED).await;
        p.exited.cancel();
        exit
    }

    pub(super) fn end_program(&self, p: &Arc<ProgramProcess>) {
        p.stops();
        p.process.end(&self.transports, &self.clock);
    }

    pub(super) fn wait_for_program(self: &Arc<Self>, p: Arc<ProgramProcess>) {
        let d = self.clone();
        self.transports.go("moduleProgram", async move {
            d.await_program_end(&p).await;
        });
    }

    async fn read_program_lines(self: &Arc<Self>, p: &Arc<ProgramProcess>, out: ChildStdout) {
        let mut lines = ProgramLines::new(out);
        loop {
            match lines.next().await {
                Ok(Some(said)) => self.program_said(p, &said).await,
                Ok(None) => return,
                Err(why) => {
                    self.complain(p, &why).await;
                    return self.end_program(p);
                }
            }
        }
    }

    pub(super) async fn program_said(self: &Arc<Self>, p: &Arc<ProgramProcess>, said: &str) {
        let not_an_object = |err| format!("a line that is not a JSON object: {err}");
        let line: ProgramLine = match gojson::parse_in_any_case(said.as_bytes()) {
            Ok(line) => line,
            Err(err) => return self.complain(p, &not_an_object(err)).await,
        };
        if !line.run.is_empty() {
            let answer = (line.outcome.as_str(), line.reason, line.result);
            return self.program_answered(p, &line.run, answer).await;
        }
        if let Some(path) = line.get {
            return self.program_get(p, path).await;
        }
        if line.hello.is_present() {
            return self.program_hello(p).await;
        }
        if !line.surface.is_empty() {
            let drawn = self.program_surface(p, line.surface, line.ops, line.nodes);
            return drawn.await;
        }
        if !line.event.is_empty() {
            let event = self.program_event(p, line.event, line.value, line.tile);
            return event.await;
        }
        if let Some(entries) = line.changes {
            let mut changes = Vec::with_capacity(entries.len());
            for (i, entry) in entries.iter().enumerate() {
                let entry: ProgramChange = match gojson::parse_in_any_case(entry.text().as_bytes())
                {
                    Ok(entry) => entry,
                    Err(err) => return self.complain(p, &not_an_object(err)).await,
                };
                match change_of(entry.put, entry.remove, &entry.value) {
                    Ok(change) => changes.push(change),
                    Err(err) => {
                        let why = format!("changes: change {i}: {err}");
                        return self.complain(p, &why).await;
                    }
                }
            }
            return self.program_changes(p, "changes".into(), changes).await;
        }
        if line.put.is_none() && line.remove.is_none() {
            let why = format!("a line with no one put, remove, changes, event or run: {said}");
            return self.complain(p, &why).await;
        }
        match change_of(line.put, line.remove, &line.value) {
            Ok(change) => {
                let what = format_path(&change.path);
                self.program_changes(p, what, vec![change]).await;
            }
            Err(err) => self.complain(p, &err).await,
        }
    }

    /// Writes a program's changes to its module's data as one: all apply, with one save for each data name and one event,
    /// or none does and the program's log says why.
    async fn program_changes(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        what: String,
        mut changes: Vec<Change>,
    ) {
        let profile = p.key.profile.clone();
        let machine = self.machine_id_of(&p.key.machine);
        for change in &mut changes {
            if let Some(value) = change.value.as_mut() {
                stamp_untyped(value, &machine);
            }
        }
        let written = self.program_writes(p, move |d, fs, trees, manifest| {
            for change in &changes {
                refuse_surface_write(manifest, &change.path)?;
            }
            d.change_module_data(fs, trees, &profile, manifest, |_| Ok(changes))
        });
        if let Some(Err(err)) = written.await {
            self.complain(p, &format!("{what}: {err}")).await;
        }
    }

    /// Runs write with the module's data and the manifest that a program's lines write under, while the program is the
    /// module's own: the version it started from, or the running one once it was stopped.
    pub(super) async fn program_writes<T: Send + 'static>(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        write: impl FnOnce(&Arc<Daemon>, &Fs, &mut Trees, &Manifest) -> T + Send + 'static,
    ) -> Option<T> {
        let p = p.clone();
        self.with_module_data(move |d, fs, trees| {
            if !d.modules.programs.is_current(&p) {
                return None;
            }
            if !p.is_stopped() {
                return Some(write(d, fs, trees, &p.source().manifest));
            }
            let (profile, module) = (&p.key.profile, &p.key.module);
            let source = d.modules.store.running(fs, profile, module).ok()?;
            Some(write(d, fs, trees, &source.manifest))
        })
        .await
    }

    async fn program_event(
        self: &Arc<Self>,
        p: &Arc<ProgramProcess>,
        event: String,
        value: Raw,
        tile: String,
    ) {
        let of = p.key.clone();
        let machine = self.machine_id_of(&p.key.machine);
        let heard = self.program_writes(p, move |d, _, _, manifest| {
            let Some(declared) = manifest.event_named(&event) else {
                return Err(format!(
                    "event {event}, which module.toml does not declare; declare it as [event.{event}]"
                ));
            };
            let stamped = match (&declared.value, value.is_present()) {
                (Some(want), true) if want.takes_located() => {
                    let mut decoded = decode_value(value.text().as_bytes())
                        .map_err(|err| format!("event {event}: {err}"))?;
                    let changed = stamp_program_typed(want, &mut decoded, &machine);
                    want.check("value", &decoded)
                        .map_err(|err| format!("event {event}: {err}"))?;
                    Some(if changed {
                        decoded.to_string()
                    } else {
                        value.text().to_owned()
                    })
                }
                _ => {
                    let raw = value.is_present().then(|| value.text());
                    declared
                        .check_value(raw.map(str::as_bytes))
                        .map_err(|err| format!("event {event}: {err}"))?;
                    raw.map(str::to_owned)
                }
            };
            d.module_event_said(&of.profile, &of.module, &event, &tile, stamped.as_deref());
            Ok(())
        });
        if let Some(Err(why)) = heard.await {
            self.complain(p, &why).await;
        }
    }

    pub(super) async fn complain(&self, p: &Arc<ProgramProcess>, message: &str) {
        let (module, program) = (&p.key.module, &p.key.program);
        self.logf(&format!("module {module} program {program}: {message}"));
        p.write_log(format!("attn: {message}\n")).await;
    }

    async fn run_program(
        self: &Arc<Self>,
        key: &ProgramKey,
        source: &Arc<Source>,
        program: &Program,
        revive: bool,
    ) {
        let programs = &self.modules.programs;
        let ending = {
            let mut state = programs.state.lock();
            state.keys.insert(key.child(), key.clone());
            let of_program = |of: &ProgramKey| of.child() == key.child();
            for (_, p) in state.processes.iter().filter(|(of, _)| of_program(of)) {
                *p.source.lock() = source.clone();
            }
            for (_, o) in state.on_call.iter().filter(|(of, _)| of_program(of)) {
                let mut o = o.lock();
                (o.source, o.program) = (source.clone(), program.clone());
            }
            let running = state.processes.get(key);
            running.filter(|p| p.is_stopped()).cloned()
        };
        if program.when == Some(When::OnCall) {
            return self.run_on_call(key, source, program);
        }
        if let Some(ending) = ending {
            return self.sync_once_ended(ending);
        }
        if !program.every.is_zero() {
            return self.run_every(key, source, program).await;
        }
        let (d, of, version, runs) = (self.clone(), key.clone(), source.clone(), program.clone());
        let start: StartFunc = Arc::new(move |_| {
            let (d, of, version, runs) = (d.clone(), of.clone(), version.clone(), runs.clone());
            Box::pin(async move {
                let p = d.launch_program(&of, &version, &runs).await?;
                Ok(Arc::new(Supervised { d, p }) as Arc<dyn supervise::Process>)
            })
        });
        let child = key.child();
        let ensured = match revive {
            true => programs.sup.ensure(&child, start).await,
            false => programs.sup.ensure_unless_parked(&child, start).await,
        };
        if let Err(err) = ensured
            && !matches!(err, SuperviseError::Parked)
        {
            let (module, program) = (&key.module, &key.program);
            self.logf(&format!("module {module} program {program}: {err}"));
        }
    }

    fn sync_once_ended(self: &Arc<Self>, ending: Arc<ProgramProcess>) {
        let d = self.clone();
        self.transports.go("moduleProgramAfter", async move {
            ending.exited.cancelled().await;
            let ProgramKey {
                profile, module, ..
            } = &ending.key;
            d.sync_module_programs_in_turn(profile, module).await;
        });
    }

    /// Starts a program that is to run but whose process before is still ending or has just ended. One that crashed or that
    /// somebody stopped does not start.
    pub(super) async fn start_after_ending(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        key: &ProgramKey,
        source: &Source,
        program: &Program,
    ) -> Result<(), CtxError> {
        let ending = {
            let state = self.modules.programs.state.lock();
            let current = state.processes.get(key);
            current.filter(|p| p.is_stopped()).cloned()
        };
        if let Some(ending) = ending {
            pausepoint::at(pausepoints::MODULE_CALL_AWAITS_END).await;
            ctx.wait(ending.exited.cancelled()).await?;
        }
        let programs = &self.modules.programs;
        let snapshot = programs.sup.snapshot(&key.child()).await;
        let is_down = snapshot.is_none_or(|snapshot| snapshot.phase == Phase::Stopped);
        let starts = self.program_starts(&key.profile, &key.module).await;
        let start = starts.get(&key.program);
        if !is_down || !start.is_some_and(|start| source.keeps(program, start)) {
            return Ok(());
        }
        let of = ModuleKey::new(&key.profile, &key.module);
        let _turn = ctx.wait(self.modules.turns.queue(&of).turn()).await?;
        self.sync_module_programs(&key.profile, &key.module).await;
        Ok(())
    }

    async fn run_every(
        self: &Arc<Self>,
        key: &ProgramKey,
        source: &Arc<Source>,
        program: &Program,
    ) {
        let e = {
            let mut state = self.modules.programs.state.lock();
            let e = state.every.entry(key.clone()).or_insert_with(|| {
                Arc::new(Mutex::new(EveryProgram {
                    source: source.clone(),
                    program: program.clone(),
                    stopped: false,
                    starting: false,
                    process: None,
                    timer: None,
                    next: None,
                    last_exit: None,
                }))
            });
            let e = e.clone();
            let mut of = e.lock();
            (of.source, of.program) = (source.clone(), program.clone());
            drop(of);
            e
        };
        self.every_run(key.clone(), e).await;
    }

    /// Starts a run of each timed program of the module that was due while no screen of the module was shown.
    pub async fn module_shows(self: &Arc<Self>, profile: &str, module: &str) {
        let timed: Vec<_> = {
            let state = self.modules.programs.state.lock();
            let of_module = state
                .every
                .iter()
                .filter(|(key, _)| key.profile == profile && key.module == module);
            of_module.map(|(key, e)| (key.clone(), e.clone())).collect()
        };
        for (key, e) in timed {
            self.every_run(key, e).await;
        }
    }

    fn run_on_call(&self, key: &ProgramKey, source: &Arc<Source>, program: &Program) {
        let mut state = self.modules.programs.state.lock();
        let o = state.on_call.entry(key.clone()).or_insert_with(|| {
            Arc::new(Mutex::new(OnCallProgram {
                source: source.clone(),
                program: program.clone(),
                stopped: CancellationToken::new(),
                process: None,
                starting: None,
            }))
        });
        let mut o = o.lock();
        (o.source, o.program) = (source.clone(), program.clone());
    }

    /// The version whose program answers the next call on this outpost. None when the program is stopped or crashed at the
    /// home, which holds for every machine.
    pub(super) async fn started_for_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        key: &ProgramKey,
    ) -> Result<bool, CtxError> {
        let programs = &self.modules.programs;
        let snapshot = programs.sup.snapshot(&key.child()).await;
        if snapshot.is_some_and(|snapshot| snapshot.phase == Phase::Parked) {
            return Ok(false);
        }
        if programs.state.lock().on_call.contains_key(key) {
            return Ok(true);
        }
        let of = ModuleKey::new(&key.profile, &key.module);
        let _turn = ctx.wait(self.modules.turns.queue(&of).turn()).await?;
        let Some((source, started)) = self.started_programs(&key.profile, &key.module).await else {
            return Ok(false);
        };
        let program = started.iter().find(|program| program.name == key.program);
        if let Some(program) = program {
            self.run_on_call(key, &source, program);
        }
        Ok(program.is_some())
    }

    /// Gives the run the process that answers it, and starts one when none runs. A process that is about to end takes no
    /// call: the next one starts once it has ended.
    pub(super) async fn call_process(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        key: &ProgramKey,
        run: &CommandRun,
    ) -> Result<(), String> {
        enum Next {
            Wait(CancellationToken),
            Attach(Arc<ProgramProcess>),
            Start(Arc<Mutex<OnCallProgram>>, Arc<Source>, Program),
        }
        let stopped = || super::module_commands::CALL_PROGRAM_STOPPED.to_owned();
        let mut links = self.machines.outposts.changes();
        loop {
            links.mark_unchanged();
            if !key.is_at_home() && !self.has_link_to(&key.machine) {
                return Err(not_connected(&self.outpost_name(&key.machine).await));
            }
            let next = {
                let state = self.modules.programs.state.lock();
                let current = state.processes.get(key);
                let shared = state.on_call.get(key).ok_or_else(stopped)?;
                let mut o = shared.lock();
                if o.process.as_ref().map(Arc::as_ptr) != current.map(Arc::as_ptr) {
                    o.process = None;
                }
                match (&o.process, &o.starting, current) {
                    (Some(p), ..) if !p.is_stopped() && !p.process.is_away() => {
                        run.given_to(p);
                        return Ok(());
                    }
                    (Some(p), ..) if !p.is_stopped() => Next::Attach(p.clone()),
                    (Some(p), ..) => Next::Wait(p.exited.clone()),
                    (None, Some(starting), _) => Next::Wait(starting.clone()),
                    (None, None, Some(p)) => Next::Wait(p.exited.clone()),
                    (None, None, None) => {
                        o.starting = Some(CancellationToken::new());
                        Next::Start(shared.clone(), o.source.clone(), o.program.clone())
                    }
                }
            };
            let (shared, source, program) = match next {
                Next::Start(shared, source, program) => (shared, source, program),
                Next::Attach(p) => {
                    let settled = async {
                        tokio::select! {
                            () = p.process.until_attached() => {}
                            () = p.exited.cancelled() => {}
                            _ = links.changed() => {}
                        }
                    };
                    ctx.wait(settled).await.map_err(|err| err.to_string())?;
                    continue;
                }
                Next::Wait(before) => {
                    pausepoint::at(pausepoints::MODULE_CALL_AWAITS_END).await;
                    let ended = ctx.wait(before.cancelled()).await;
                    ended.map_err(|err| err.to_string())?;
                    continue;
                }
            };
            let launched = match key.is_at_home() {
                true => {
                    let launched = self.launch_program(key, &source, &program).await;
                    launched.map_err(|err| format!("attn could not start the program: {err}"))
                }
                false => {
                    let stopped = shared.lock().stopped.clone();
                    self.launch_on_outpost(key, &source, &program, &stopped)
                        .await
                }
            };
            let (p, is_wanted) = {
                let _state = self.modules.programs.state.lock();
                let mut o = shared.lock();
                if let Some(starting) = o.starting.take() {
                    starting.cancel();
                }
                let is_wanted = !o.stopped.is_cancelled();
                let p = launched.map_err(|err| match is_wanted {
                    true => err,
                    false => stopped(),
                })?;
                if is_wanted {
                    o.process = Some(p.clone());
                    run.given_to(&p);
                }
                (p, is_wanted)
            };
            if !is_wanted {
                self.end_program(&p);
            }
            self.wait_for_program(p);
            return is_wanted.then_some(()).ok_or_else(stopped);
        }
    }

    pub(super) fn end_idle_call_process(&self, p: &Arc<ProgramProcess>) {
        let is_idle = {
            let state = self.modules.programs.state.lock();
            let o = state.on_call.get(&p.key).map(|o| o.lock());
            let is_its_own = o.is_some_and(|o| {
                let process = o.process.as_ref();
                let is_its = process.is_some_and(|process| Arc::ptr_eq(process, p));
                is_its && o.program.when == Some(When::OnCall)
            });
            let is_idle =
                is_its_own && !p.is_stopped() && !state.runs.values().any(|run| run.is_given_to(p));
            if is_idle {
                p.stops();
            }
            is_idle
        };
        if is_idle {
            self.end_program(p);
        }
    }

    /// Starts a run of a timed program unless one is going or its timer is set. A program that runs only while its module is
    /// shown stays due, with neither, until module_shows.
    fn every_run(
        self: &Arc<Self>,
        key: ProgramKey,
        shared: Arc<Mutex<EveryProgram>>,
    ) -> BoxFuture<()> {
        let d = self.clone();
        Box::pin(async move {
            let (source, program) = {
                let mut e = shared.lock();
                let is_busy = e.starting || e.process.is_some() || e.timer.is_some();
                let reports = &d.modules.screen_reports;
                let is_unseen = e.program.when == Some(When::Shown)
                    && !reports.shows_module(&key.profile, &key.module);
                if e.stopped || is_busy || is_unseen {
                    return;
                }
                e.starting = true;
                (e.source.clone(), e.program.clone())
            };
            let launched = d.launch_program(&key, &source, &program).await;
            let (p, is_wanted) = {
                let mut e = shared.lock();
                e.starting = false;
                match launched {
                    Err(err) => {
                        let (module, program) = (&key.module, &key.program);
                        d.logf(&format!("module {module} program {program}: {err}"));
                        e.last_exit = Some(Exit {
                            at: Some(d.clock.now()),
                            error: err,
                            ..Exit::default()
                        });
                        return d.schedule_every(&key, &shared, &mut e);
                    }
                    Ok(p) => {
                        let is_wanted = !e.stopped;
                        e.process = is_wanted.then(|| p.clone());
                        (p, is_wanted)
                    }
                }
            };
            if !is_wanted {
                d.end_program(&p);
                return d.wait_for_program(p);
            }
            let waits = d.clone();
            d.transports.go("moduleProgram", async move {
                let exit = waits.await_program_end(&p).await;
                let mut e = shared.lock();
                e.process = None;
                e.last_exit = Some(Exit {
                    at: Some(waits.clock.now()),
                    ..exit
                });
                if !e.stopped {
                    waits.schedule_every(&key, &shared, &mut e);
                }
            });
        })
    }

    fn schedule_every(
        self: &Arc<Self>,
        key: &ProgramKey,
        shared: &Arc<Mutex<EveryProgram>>,
        e: &mut EveryProgram,
    ) {
        let every = e.program.every;
        let (d, key, due) = (self.clone(), key.clone(), shared.clone());
        e.next = Some(self.clock.now() + every);
        let timer = self
            .transports
            .after_func(&self.clock, EVERY_TIMER, every, move || {
                {
                    let mut e = due.lock();
                    e.next = None;
                    if let Some(timer) = e.timer.take() {
                        timer.detach();
                    }
                }
                d.every_run(key, due)
            });
        e.timer = Some(timer);
    }

    /// Stops the program at the home and on every outpost.
    pub(super) async fn stop_program(&self, key: &ProgramKey) {
        let programs = &self.modules.programs;
        programs.sup.stop(&key.child()).await;
        let running = {
            let mut state = programs.state.lock();
            let every = state.every.remove(key).and_then(|e| {
                let mut e = e.lock();
                e.stopped = true;
                e.timer = None;
                e.process.clone()
            });
            let on_call = stop_on_call(&mut state, &key.child());
            every.into_iter().chain(on_call).collect::<Vec<_>>()
        };
        for p in running {
            self.end_program(&p);
        }
    }

    /// The version of the module that runs, and its programs that are to run from it.
    async fn started_programs(
        &self,
        profile: &str,
        module: &str,
    ) -> Option<(Arc<Source>, Vec<Program>)> {
        let source = self.running_module(profile, module).await.ok()?;
        let is_own = source.version > 0 || !source.plugin.is_empty();
        if !is_own || !self.role.active() || !self.on(&MODULES_ENABLED) {
            return None;
        }
        let starts = self.program_starts(profile, module).await;
        let programs = source.manifest.programs.iter().filter(|program| {
            let start = starts.get(&program.name);
            start.is_some_and(|start| source.keeps(program, start))
        });
        let started = programs.cloned().collect();
        Some((Arc::new(source), started))
    }

    /// Syncs the module's programs once no other change of the module is under way, so a start that read the version before
    /// is stopped and not missed.
    pub async fn sync_module_programs_in_turn(self: &Arc<Self>, profile: &str, module: &str) {
        let of = ModuleKey::new(profile, module);
        let _turn = self.modules.turns.queue(&of).turn().await;
        self.sync_module_programs(profile, module).await;
    }

    /// Runs each started program on what it runs from now, and stops the others of the module. The caller has the module's
    /// turn.
    pub(super) async fn sync_module_programs(self: &Arc<Self>, profile: &str, module: &str) {
        let mut wanted = BTreeSet::new();
        if let Some((source, started)) = self.started_programs(profile, module).await {
            pausepoint::at(pausepoints::MODULE_PROGRAMS_STARTING).await;
            for program in &started {
                let key = ProgramKey::on(profile, module, &program.name, AT_HOME);
                self.run_program(&key, &source, program, false).await;
                wanted.insert(key);
            }
        }
        let others = self
            .modules
            .programs
            .keys(|key| key.profile == profile && key.module == module && !wanted.contains(key));
        for key in others {
            self.stop_program(&key).await;
        }
        self.send_module_programs(profile, module).await;
    }

    /// The start of each program of the module, as far as the file reads.
    pub(super) async fn program_starts(
        &self,
        profile: &str,
        module: &str,
    ) -> BTreeMap<String, Start> {
        let (of, name) = (profile.to_owned(), module.to_owned());
        let read = self
            .modules
            .on_disk(move |store, fs| store.starts(fs, &of, &name));
        read.await.unwrap_or_else(|err| {
            self.logf(&format!(
                "module {module}: reading its programs' starts: {err}"
            ));
            BTreeMap::new()
        })
    }

    /// Starts what was started before, once the module is set up.
    pub async fn start_module_programs(self: &Arc<Self>, key: &ModuleKey) {
        let starts = self.program_starts(&key.profile, &key.module).await;
        if !starts.is_empty() {
            self.sync_module_programs(&key.profile, &key.module).await;
        }
    }

    pub async fn stop_modules(self: &Arc<Self>) {
        self.stop_module_programs(|_| true).await;
        self.recheck_tile_waits();
    }

    pub async fn stop_module_programs(&self, which: impl Fn(&ProgramKey) -> bool) {
        for key in self.modules.programs.keys(which) {
            self.stop_program(&key).await;
        }
    }

    async fn reap_module_programs(&self) {
        let records = self.modules.store.process_records();
        let results = procreap::reap_dir(&Clock::default(), &records, STOP_GRACE).await;
        if results.is_empty() {
            return;
        }
        let count = |outcome| {
            let of = results.iter().filter(|result| result.outcome == outcome);
            of.count()
        };
        let summary = format!(
            "module program reap: entries={} terminated={} killed={} already_gone={} unidentified={} survived={} unreadable={}",
            results.len(),
            count(ReapOutcome::Terminated),
            count(ReapOutcome::Killed),
            count(ReapOutcome::AlreadyGone),
            count(ReapOutcome::Unidentified),
            count(ReapOutcome::Survived),
            count(ReapOutcome::Unreadable),
        );
        let settled = results
            .into_iter()
            .filter(|result| result.outcome != ReapOutcome::Survived && !result.path.is_empty());
        let paths: Vec<String> = settled.map(|result| result.path).collect();
        let kept = files::run(move |fs| {
            let removed = paths.into_iter().map(|path| {
                let err = procreap::remove_entry(fs, &path).err()?;
                Some(format!("module program reap: retire {path}: {err}"))
            });
            removed.flatten().collect::<Vec<_>>()
        });
        for failed in kept.await {
            self.logf(&failed);
        }
        self.logf(&summary);
    }

    async fn notify_program_parked(self: &Arc<Self>, child: &str, snapshot: Snapshot) {
        let (key, running) = {
            let mut state = self.modules.programs.state.lock();
            (
                state.keys.get(child).cloned(),
                stop_on_call(&mut state, child),
            )
        };
        for p in running {
            self.end_program(&p);
        }
        let Some(ProgramKey {
            profile,
            module,
            program,
            ..
        }) = key
        else {
            return;
        };
        let detail = snapshot.last_exit.map(|exit| exit.to_string());
        let detail = detail.unwrap_or_default();
        let restarts = snapshot.restart_attempt;
        self.logf(&format!(
            "module {module} program {program} parked after {restarts} restarts: {detail}"
        ));
        self.send_module_programs(&profile, &module).await;
        let notification = NotificationRecord {
            kind: NOTIFICATION_PROGRAM_PARKED.into(),
            severity: NotificationSeverity::Critical,
            title: format!("Program stopped: {program} of {module}"),
            body: format!(
                "attn restarted it {restarts} times without it ever staying up, and has stopped trying. Fix it, then start it again with attn module start {module} {program}."
            ),
            detail,
            source_kind: "module_program".into(),
            source_id: child.into(),
            ..NotificationRecord::default()
        };
        let now = self.clock.wall();
        let added = self
            .store
            .add_notification(notification, now, NOTIFICATION_CREATED);
        if let Err(err) = added.await {
            return self.logf(&format!(
                "notifications: add module-program-parked notification for {child}: {err}"
            ));
        }
        self.announce_committed().await;
    }

    /// The process that leads each program that runs on this machine.
    pub fn module_program_processes(&self) -> Vec<(ProgramKey, i32)> {
        let state = self.modules.programs.state.lock();
        let running = state.processes.iter();
        running
            .filter(|(key, _)| key.is_at_home())
            .map(|(key, p)| (key.clone(), p.process.pid()))
            .collect()
    }

    async fn run_module_programs(
        self: Arc<Self>,
        _: CancelCtx,
        caller: command::Caller,
        a: ModuleProgramsArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.modules_profile(&caller).await?;
        let of = profile.clone();
        let read = self.modules.on_disk(move |store, fs| {
            let sources = match a.module.is_empty() {
                true => store.sources(fs, of.as_str()),
                false => store
                    .running(fs, of.as_str(), &a.module)
                    .map(|source| vec![source]),
            };
            let sources = sources.map_err(refused_module)?.into_iter();
            let with_starts = sources.map(|source| {
                let starts = store.starts(fs, of.as_str(), &source.name)?;
                Ok::<_, HandlerError>((source, starts))
            });
            with_starts.collect::<Result<Vec<_>, _>>()
        });
        let mut programs = Vec::new();
        for (source, starts) in read.await? {
            for program in &source.manifest.programs {
                let start = starts.get(&program.name);
                let at_home = self
                    .program_listing(profile.as_str(), &source, program, start)
                    .await;
                let on_outposts = self.listings_on_outposts(profile.as_str(), &at_home).await;
                programs.push(at_home);
                programs.extend(on_outposts);
            }
        }
        Then::answer(&ModuleProgramsResult { programs })
    }

    async fn run_module_files(
        self: Arc<Self>,
        _: CancelCtx,
        caller: command::Caller,
        a: ModuleFilesArgs,
    ) -> Result<Then, HandlerError> {
        let profile = self.modules_profile(&caller).await?;
        let (of, name) = (profile.clone(), a.module.clone());
        let found = self
            .modules
            .on_disk(move |store, fs| store.get(fs, of.as_str(), &name));
        found.await.map_err(refused_module)?;
        let path = self.modules.store.files_folder(profile.as_str(), &a.module);
        Then::answer(&ModuleFilesResult { path })
    }

    /// One listing for each outpost on which a process of the program runs.
    async fn listings_on_outposts(
        &self,
        profile: &str,
        at_home: &ModuleProgramListing,
    ) -> Vec<ModuleProgramListing> {
        let home = ProgramKey::on(profile, &at_home.module, &at_home.program, AT_HOME);
        let running: Vec<Arc<ProgramProcess>> = {
            let state = self.modules.programs.state.lock();
            let processes = state.processes.values();
            let of_program =
                processes.filter(|p| !p.key.is_at_home() && p.key.child() == home.child());
            of_program.cloned().collect()
        };
        let mut listed = Vec::new();
        for p in running {
            let now = match p.is_stopped() {
                true => attn_protocol::ModuleProgramState::Stopped,
                false => attn_protocol::ModuleProgramState::Running,
            };
            listed.push(ModuleProgramListing {
                machine: Some(self.outpost_name(&p.key.machine).await),
                state: now,
                pid: Some(p.process.pid().into()),
                started_at: Some(golang::rfc3339(p.started)),
                log: program_log_path(&self.modules.store, &p.key),
                module: at_home.module.clone(),
                program: at_home.program.clone(),
                run: at_home.run.clone(),
                every: at_home.every.clone(),
                on_call: at_home.on_call,
                when: at_home.when.clone(),
                ..ModuleProgramListing::default()
            });
        }
        listed.sort_by(|a, b| a.machine.cmp(&b.machine));
        listed
    }

    async fn program_listing(
        &self,
        profile: &str,
        source: &Source,
        program: &Program,
        started: Option<&Start>,
    ) -> ModuleProgramListing {
        let key = ProgramKey::on(profile, &source.name, &program.name, AT_HOME);
        let programs = &self.modules.programs;
        let snapshot = programs.sup.snapshot(&key.child()).await;
        let is_on_call = program.when == Some(When::OnCall);
        let mut listing = ModuleProgramListing {
            module: key.module.clone(),
            program: key.program.clone(),
            run: program.run.clone(),
            on_call: is_on_call,
            state: attn_protocol::ModuleProgramState::Stopped,
            log: program_log_path(&self.modules.store, &key),
            every: (!program.every.is_zero()).then(|| duration_string(program.every)),
            when: program
                .when
                .map(|when| attn_protocol::ModuleProgramWhen::from_wire(when.text())),
            ..ModuleProgramListing::default()
        };
        let state = programs.state.lock();
        let running = state.processes.get(&key);
        if let Some(p) = running {
            listing.pid = Some(p.process.pid().into());
            listing.started_at = Some(golang::rfc3339(p.started));
        }
        let (mut last_exit, mut next) = (None, None);
        let started = started.filter(|start| !start.hash.is_empty());
        let now = match started {
            None => attn_protocol::ModuleProgramState::Stopped,
            Some(start) if !source.keeps(program, start) => {
                attn_protocol::ModuleProgramState::Changed
            }
            Some(_) if is_on_call => {
                let own = state
                    .on_call
                    .get(&key)
                    .and_then(|o| o.lock().process.clone());
                match own.zip(running) {
                    Some((own, running)) if Arc::ptr_eq(&own, running) => {
                        attn_protocol::ModuleProgramState::Running
                    }
                    _ => attn_protocol::ModuleProgramState::Waiting,
                }
            }
            Some(_) if !program.every.is_zero() => {
                let e = state.every.get(&key).map(|e| e.lock());
                let is_running = e.as_ref().is_some_and(|e| e.process.is_some());
                if let Some(e) = e {
                    (last_exit, next) = (e.last_exit.clone(), e.next);
                }
                if is_running {
                    attn_protocol::ModuleProgramState::Running
                } else {
                    attn_protocol::ModuleProgramState::Waiting
                }
            }
            Some(_) if running.is_some_and(|p| p.is_stopped()) => {
                attn_protocol::ModuleProgramState::Starting
            }
            Some(_) => snapshot
                .filter(|snapshot| snapshot.phase != Phase::Stopped)
                .map_or(attn_protocol::ModuleProgramState::Starting, |snapshot| {
                    listing.restarts = snapshot.restart_attempt as i64;
                    (last_exit, next) = (snapshot.last_exit, snapshot.next_restart_at);
                    state_of_phase(snapshot.phase)
                }),
        };
        listing.state = now;
        listing.last_exit = last_exit.map(|exit| exit.to_string());
        listing.next_start_at = next.map(golang::rfc3339);
        listing
    }

    /// Whether a program of the module is started, waiting for its next run included.
    pub async fn runs_a_module_program(&self, profile: &str, source: &Source) -> bool {
        let listed = self.module_programs_event(profile, source).await;
        let mut programs = listed.programs.iter();
        programs.any(|program| program.state == attn_protocol::ModuleProgramStatus::Started)
    }

    pub async fn module_programs_event(
        &self,
        profile: &str,
        source: &Source,
    ) -> ModuleProgramsEvent {
        let mut programs = Vec::new();
        if !source.manifest.programs.is_empty() {
            let starts = self.program_starts(profile, &source.name).await;
            for program in &source.manifest.programs {
                let start = starts.get(&program.name);
                let listing = self.program_listing(profile, source, program, start);
                programs.push(ModuleScreenProgram {
                    program: program.name.clone(),
                    state: screen_status(&listing.await.state),
                });
            }
        }
        ModuleProgramsEvent {
            profile_id: ProfileID::new(profile),
            module: source.name.clone(),
            programs,
            ..Default::default()
        }
    }

    async fn send_module_programs(self: &Arc<Self>, profile: &str, module: &str) {
        self.recheck_tile_waits();
        if !self.on(&MODULES_ENABLED) {
            return;
        }
        let Ok(source) = self.running_module(profile, module).await else {
            return;
        };
        let event = self.module_programs_event(profile, &source).await;
        self.to_profile_clients(profile, &event);
        self.card_module_changed(RESERVED_NAME);
    }

    async fn start_programs(
        self: &Arc<Self>,
        caller: &command::Caller,
        module: &str,
        program: &str,
    ) -> Result<ModuleProgramsResult, HandlerError> {
        let (key, _turn) = self.module_turn(caller, module).await?;
        let named = self.named_programs(caller, module, program).await?;
        let NamedPrograms {
            profile, source, ..
        } = &named;
        if source.version == 0 && source.plugin.is_empty() {
            let message = format!(
                "{module} runs as attn ships it, and a program runs only from a version of the profile's own"
            );
            return Err(refuse(codes::BUILT_IN, message).into());
        }
        let mut result = ModuleProgramsResult::default();
        for program in &named.programs {
            let start = source.start_of(program);
            self.set_program_start(&key, &program.name, Some(start.clone()))
                .await?;
            let of = ProgramKey::on(profile, module, &program.name, AT_HOME);
            self.run_program(&of, source, program, true).await;
            let listing = self.program_listing(profile, source, program, Some(&start));
            result.programs.push(listing.await);
        }
        self.send_module_programs(profile, module).await;
        Ok(result)
    }

    async fn stop_programs(
        self: &Arc<Self>,
        caller: &command::Caller,
        module: &str,
        program: &str,
    ) -> Result<ModuleProgramsResult, HandlerError> {
        let (key, _turn) = self.module_turn(caller, module).await?;
        let named = self.named_programs(caller, module, program).await?;
        let mut result = ModuleProgramsResult::default();
        for program in &named.programs {
            self.set_program_start(&key, &program.name, None).await?;
            let of = ProgramKey::on(&named.profile, module, &program.name, AT_HOME);
            self.stop_program(&of).await;
            let listing = self.program_listing(&named.profile, &named.source, program, None);
            result.programs.push(listing.await);
        }
        self.send_module_programs(&named.profile, module).await;
        Ok(result)
    }

    pub(super) async fn set_program_start(
        &self,
        key: &ModuleKey,
        program: &str,
        start: Option<Start>,
    ) -> Result<(), HandlerError> {
        let (key, program) = (key.clone(), program.to_owned());
        let kept = self.modules.on_disk(move |store, fs| {
            store.set_start(fs, &key.profile, &key.module, &program, start)
        });
        kept.await.map_err(refused_module)
    }

    async fn run_module_start(
        self: Arc<Self>,
        _: CancelCtx,
        caller: command::Caller,
        a: ModuleStartArgs,
    ) -> Result<Then, HandlerError> {
        Then::answer(&self.start_programs(&caller, &a.module, &a.program).await?)
    }

    async fn run_module_stop(
        self: Arc<Self>,
        _: CancelCtx,
        caller: command::Caller,
        a: ModuleStopArgs,
    ) -> Result<Then, HandlerError> {
        Then::answer(&self.stop_programs(&caller, &a.module, &a.program).await?)
    }

    async fn handle_module_program_set(
        self: Arc<Self>,
        from: From<Daemon>,
        msg: ModuleProgramSetMessage,
    ) {
        let person = command::Caller {
            profile: from.profile,
            ..command::Caller::default()
        };
        let result = match msg.running {
            true => {
                self.start_programs(&person, &msg.module, &msg.program)
                    .await
            }
            false => self.stop_programs(&person, &msg.module, &msg.program).await,
        };
        let mut event = ModuleProgramSetResultEvent {
            request_id: msg.request_id,
            success: result.is_ok(),
            ..Default::default()
        };
        match result {
            Ok(listed) => event.program = listed.programs.into_iter().next(),
            Err(err) => event.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &event);
    }

    /// The program that the running version of the module declares under a name, or every one that it declares when the
    /// name is empty.
    async fn named_programs(
        &self,
        caller: &command::Caller,
        module: &str,
        name: &str,
    ) -> Result<NamedPrograms, HandlerError> {
        let profile = self.modules_profile(caller).await?;
        let source = self.running_module(profile.as_str(), module).await;
        let source = Arc::new(source?);
        let undeclared = |what: String| {
            let message = format!("the running version of {module} declares no program{what}");
            Err(refuse(codes::NOT_DECLARED, message).into())
        };
        let programs = match name {
            "" if source.manifest.programs.is_empty() => return undeclared(String::new()),
            "" => source.manifest.programs.clone(),
            name => match source.manifest.program_named(name) {
                Some(program) => vec![program.clone()],
                None => return undeclared(format!(" {name}")),
            },
        };
        Ok(NamedPrograms {
            profile: profile.into_inner(),
            source,
            programs,
        })
    }
}

fn stop_on_call(state: &mut State, child: &str) -> Vec<Arc<ProgramProcess>> {
    state
        .on_call
        .extract_if(|of, _| of.child() == child)
        .filter_map(|(_, o)| {
            let o = o.lock();
            o.stopped.cancel();
            o.process.clone()
        })
        .collect()
}

pub fn is_person(caller: &command::Caller) -> bool {
    caller.session.is_empty()
}

fn state_of_phase(phase: Phase) -> attn_protocol::ModuleProgramState {
    match phase {
        Phase::Starting => attn_protocol::ModuleProgramState::Starting,
        Phase::Connected => attn_protocol::ModuleProgramState::Running,
        Phase::Backoff => attn_protocol::ModuleProgramState::Backoff,
        Phase::Parked => attn_protocol::ModuleProgramState::Crashed,
        Phase::Stopped => attn_protocol::ModuleProgramState::Stopped,
    }
}

/// What a screen is told of the state of a program.
fn screen_status(state: &attn_protocol::ModuleProgramState) -> attn_protocol::ModuleProgramStatus {
    match state {
        attn_protocol::ModuleProgramState::Stopped => attn_protocol::ModuleProgramStatus::Stopped,
        attn_protocol::ModuleProgramState::Changed => attn_protocol::ModuleProgramStatus::Changed,
        attn_protocol::ModuleProgramState::Crashed => attn_protocol::ModuleProgramStatus::Crashed,
        _ => attn_protocol::ModuleProgramStatus::Started,
    }
}

/// The programs that a caller named, of the version of the module that runs.
pub struct NamedPrograms {
    profile: String,
    source: Arc<Source>,
    programs: Vec<Program>,
}

pub fn register(f: &mut Features) {
    f.catalog_legacy("module programs", Daemon::run_module_programs);
    f.catalog_legacy("module files", Daemon::run_module_files);
    f.catalog_legacy("module start", Daemon::run_module_start);
    f.catalog_legacy("module stop", Daemon::run_module_stop);
    f.commands.app(
        Daemon::handle_module_program_set,
        Beside,
        own_view(),
        Recovery::Served,
        Rules::default(),
    );
    f.step(Step::ReapModulePrograms, |d, _| async move {
        d.reap_module_programs().await;
        d.remove_leftovers_of_home_programs().await;
        Ok(())
    });
    f.step(Step::StopModules, |d, _| async move {
        d.stop_modules().await;
        if !d.enrollment_status().is_home() {
            d.forget_all_module_data().await;
        }
        Ok(())
    });
}
