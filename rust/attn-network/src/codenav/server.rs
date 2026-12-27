use std::collections::HashMap;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_machine::procreap::{self, Entry};
use attn_machine::run::start_error;
use attn_machine::supervise::{START_DEADLINE, exit_of};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, join};
use attn_rt::golang::tolerant_text;
use attn_rt::golang::url::Url;
use attn_rt::{CancelCtx, clock, process};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};
use tokio::process::Child;
use tokio::sync::Mutex as Turn;
use tokio_util::sync::CancellationToken;

use super::conn::{CallError, Conn, Handle, Outbox};
use super::manager::AskError;
use super::{Definition, Host, Key, Location, State};
use crate::disk;
use crate::json::{Raw, record};

/// How long a server has to exit after shutdown before it is killed. gopls exits on attn 12 to 19 ms after it is asked.
pub(super) const SHUTDOWN_GRACE: Duration = Duration::from_secs(5);

/// How long what a program started can hold its pipes open once the program has exited. At the end of 117 programs
/// the pipes were empty 0.13 ms after the exit at the latest.
pub(super) const PIPE_DRAIN_LIMIT: Duration = Duration::from_secs(5);

/// Keeps the end of what a program wrote for the reason it failed.
const TAIL_BYTES: usize = 4 << 10;

/// What git says of a folder: its commit, the files that differ from it, and those that moved since the commit asked about.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Worktree {
    pub head: String,
    pub dirty: Vec<String>,
    pub moved: Vec<String>,
}

/// Nothing for a file that is not there.
type Stamp = Option<(u64, u128)>;

pub(super) fn stamp_of(fs: &Fs, path: &str) -> Stamp {
    let info = fs.metadata(path).ok()?;
    let modified = info.modified().ok()?.duration_since(UNIX_EPOCH);
    Some((info.len(), modified.unwrap_or_default().as_nanos()))
}

pub(super) struct Server {
    pub key: Key,
    pub def: Definition,
    pub program: String,
    pub pid: i32,
    conn: Conn,
    record: String,
    /// Asks the owner of the process to kill it.
    killed: CancellationToken,
    exited: CancellationToken,
    ready: CancellationToken,
    progress: Mutex<Progress>,
    /// Held while the server is told what changed, so it hears of each change once and in order.
    told: Turn<Told>,
    changed: Box<dyn Fn() + Send + Sync>,
}

#[derive(Default)]
struct Progress {
    state: State,
    detail: String,
    reloaded: Option<SystemTime>,
    /// The titles of the work the server says it is doing, by token.
    running: HashMap<String, String>,
}

/// What the server knows of the disk.
#[derive(Default)]
struct Told {
    head: String,
    dirty: HashMap<String, Stamp>,
    opened: HashMap<String, OpenFile>,
}

#[derive(Clone, Copy)]
struct OpenFile {
    version: i64,
    sum: [u8; 32],
}

/// The process of a server that has started. Its task runs it to its exit.
pub(super) struct Started {
    child: Child,
    outbox: Outbox,
}

record! {
    ConfigurationParams {
        items: Vec<Raw> = "items",
    }

    ProgressParams {
        token: Raw = "token",
        value: ProgressValue = "value",
    }

    ProgressValue {
        kind: String = "kind",
        title: String = "title",
    }

    Position {
        line: i64 = "line",
        character: i64 = "character",
    }

    Span {
        start: Position = "start",
        end: Position = "end",
    }

    SentLocation {
        uri: String = "uri",
        target_uri: String = "targetUri",
        range: Span = "range",
        target_selection_range: Option<Span> = "targetSelectionRange",
    }

    Hover {
        contents: Raw = "contents",
    }

    Markup {
        value: String = "value",
    }
}

fn file_uri(path: &str) -> String {
    let mut url = Url::default();
    url.scheme = "file".into();
    url.path = path.into();
    url.to_string()
}

fn uri_path(uri: &str) -> Option<String> {
    let url = Url::parse(uri).ok().filter(|url| url.scheme == "file")?;
    (!url.path.is_empty()).then(|| tolerant_text(&url.path).into_owned())
}

/// The last bytes of a stream.
#[derive(Default)]
pub(super) struct Tail(Vec<u8>);

impl Tail {
    pub async fn read_from(&mut self, mut from: impl AsyncRead + Unpin) {
        let mut chunk = [0; TAIL_BYTES];
        while let Ok(read @ 1..) = from.read(&mut chunk).await {
            self.0.extend_from_slice(&chunk[..read]);
            let excess = self.0.len().saturating_sub(TAIL_BYTES);
            self.0.drain(..excess);
        }
    }

    pub fn text(&self) -> String {
        tolerant_text(&self.0).trim().to_string()
    }
}

impl Handle for Server {
    fn answer(&self, method: &str, params: &Raw) -> Raw {
        match method {
            "workspace/configuration" => {
                let asked: ConfigurationParams = params.read_object().unwrap_or_default();
                Raw::of(&vec![&self.def.settings; asked.items.len()])
            }
            "workspace/workspaceFolders" => Raw::of(&self.folders()),
            _ => Raw::of(&()),
        }
    }

    fn heard(&self, method: &str, params: &Raw) {
        if method != "$/progress" {
            return;
        }
        let Ok(ProgressParams { token, value }) = params.read_object() else {
            return;
        };
        let moved = {
            let mut progress = self.progress.lock();
            let before = (progress.state, progress.detail.clone());
            match &value.kind[..] {
                "begin" => {
                    progress.running.insert(token.text().into(), value.title);
                }
                "end" => {
                    progress.running.remove(token.text());
                }
                _ => {}
            }
            self.settle(&mut progress);
            before != (progress.state, progress.detail.clone())
        };
        if moved {
            (self.changed)();
        }
    }
}

impl Server {
    pub async fn start(
        key: Key,
        def: Definition,
        program: String,
        reap_dir: &str,
        changed: Box<dyn Fn() + Send + Sync>,
    ) -> Result<(Server, Started), String> {
        let mut command = process::command(&program);
        command
            .args(&def.command[1..])
            .current_dir(&key.folder)
            .process_group(0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = process::spawn(START_DEADLINE, command).await;
        let child =
            child.map_err(|err| format!("start {program}: {}", start_error(&program, &err)))?;
        let pid = child.id().and_then(|pid| i32::try_from(pid).ok());
        let pid = pid.unwrap_or_default();
        let record = join(&[reap_dir, &format!("{pid}.json")]);
        let (path, id) = (record.clone(), key.to_string());
        let mut argv = def.command.clone();
        argv[0].clone_from(&program);
        files::run(move |fs| {
            let _ = Entry::new(fs, &id, pid, pid, &argv).write(fs, &path);
        })
        .await;
        let (conn, outbox) = Conn::new();
        let server = Server {
            key,
            def,
            program,
            pid,
            conn,
            record,
            killed: CancellationToken::new(),
            exited: CancellationToken::new(),
            ready: CancellationToken::new(),
            progress: Mutex::default(),
            told: Turn::default(),
            changed,
        };
        Ok((server, Started { child, outbox }))
    }

    /// Carries the conversation until the process has exited. What the process started then ends too, except what left its
    /// group, and that is not waited for.
    pub async fn run(&self, started: Started) {
        let Started {
            mut child,
            mut outbox,
        } = started;
        let (Some(stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return;
        };
        let mut stdout = BufReader::new(stdout);
        let exiting = async {
            tokio::select! {
                ended = process::reap_group(&mut child) => return ended,
                () = self.killed.cancelled() => {}
            }
            process::kill_group(&child);
            process::reap_group(&mut child).await
        };
        let mut said = Tail::default();
        let talking =
            async { tokio::join!(self.conn.serve(&mut stdout, self), said.read_from(stderr)) };
        let (ended, talked) = tokio::select! {
            ended = process::drained(PIPE_DRAIN_LIMIT, exiting, talking) => ended,
            () = async {
                outbox.write_to(stdin).await;
                std::future::pending().await
            } => return,
        };
        let record = self.record.clone();
        files::run(move |fs| {
            let _ = procreap::remove_entry(fs, &record);
        })
        .await;
        let lost = talked.map_or_else(
            || "what it started still holds its output".to_string(),
            |(lost, ())| lost,
        );
        self.conn.close(&lost);
        let mut reason = said.text();
        if reason.is_empty() {
            let ended = exit_of(&ended).error;
            reason = format!("exited: {}", if ended.is_empty() { lost } else { ended });
        }
        self.fail(reason);
        self.exited.cancel();
    }

    fn folders(&self) -> Value {
        let folder = &self.key.folder;
        json!([{"uri": file_uri(folder), "name": base(folder)}])
    }

    pub async fn initialize(&self, ctx: &CancelCtx, host: &dyn Host) {
        let folder = &self.key.folder;
        let read = {
            let mut told = self.told.lock().await;
            let changes = self.disk_changes(ctx, host, &told).await;
            changes.map(|(_, head, dirty)| {
                told.head = head;
                told.dirty = dirty;
            })
        };
        if let Err(err) = read {
            return self.abandon(format!("read what changed in {folder}: {err}"));
        }
        let mut params = json!({
            "processId": std::process::id(),
            "rootUri": file_uri(folder),
            "workspaceFolders": self.folders(),
            "capabilities": {
                "window": {"workDoneProgress": true},
                "textDocument": {
                    "definition": {},
                    "references": {},
                    "hover": {"contentFormat": ["plaintext", "markdown"]},
                    "synchronization": {"didSave": false},
                },
                "workspace": {"configuration": true, "workspaceFolders": true},
            },
        });
        params["initializationOptions"] = self.def.settings.read().unwrap_or_default();
        if let Err(err) = self.conn.call(ctx, "initialize", &params).await {
            return self.abandon(format!("initialize: {err}"));
        }
        if let Err(err) = self.conn.notify("initialized", &json!({})).await {
            return self.abandon(format!("initialized: {err}"));
        }
        self.ready.cancel();
        self.settle(&mut self.progress.lock());
        (self.changed)();
    }

    fn settle(&self, progress: &mut Progress) {
        if progress.state == State::Failed || !self.ready.is_cancelled() {
            return;
        }
        if progress.running.is_empty() {
            progress.state = State::Ready;
            progress.detail.clear();
            return;
        }
        let mut titles: Vec<&str> = progress.running.values().map(String::as_str).collect();
        titles.sort_unstable();
        let detail = titles.join("; ");
        if progress.state == State::Ready {
            progress.reloaded = Some(clock::process().now());
        }
        progress.state = State::Starting;
        progress.detail = detail;
    }

    fn fail(&self, reason: String) {
        {
            let mut progress = self.progress.lock();
            if progress.state == State::Failed {
                return;
            }
            progress.state = State::Failed;
            progress.detail = reason;
        }
        (self.changed)();
    }

    fn abandon(&self, reason: String) {
        self.fail(reason);
        self.killed.cancel();
    }

    pub fn status(&self) -> (State, String) {
        let progress = self.progress.lock();
        (progress.state, progress.detail.clone())
    }

    pub fn reloaded_at(&self) -> Option<SystemTime> {
        self.progress.lock().reloaded
    }

    /// Asks the server to exit, and kills it when it does not.
    #[expect(clippy::disallowed_methods, reason = "it limits a process")]
    pub async fn stop(&self) {
        if self.ready.is_cancelled() {
            let ctx = CancelCtx::background();
            let asking = async {
                let shutdown = self.conn.call(&ctx, "shutdown", &());
                let _ = tokio::time::timeout(SHUTDOWN_GRACE, shutdown).await;
                let exit = self.conn.notify("exit", &());
                let _ = tokio::time::timeout(SHUTDOWN_GRACE, exit).await;
            };
            tokio::select! {
                () = asking => {}
                () = self.exited.cancelled() => return,
            }
        }
        let exited = tokio::time::timeout(SHUTDOWN_GRACE, self.exited.cancelled());
        if exited.await.is_err() {
            self.killed.cancel();
            self.exited.cancelled().await;
        }
    }

    pub async fn await_ready(&self, ctx: &CancelCtx) -> Result<(), AskError> {
        tokio::select! {
            biased;
            () = self.ready.cancelled() => Ok(()),
            () = self.exited.cancelled() => {
                let (_, detail) = self.status();
                Err(AskError::Failed(format!("{} failed: {detail}", self.program)))
            }
            ended = ctx.done() => Err(AskError::Ended(ended)),
        }
    }

    /// Tells the server what changed on the disk since it was last told, and opens the file it is asked about.
    pub async fn bring_up_to_date(
        &self,
        ctx: &CancelCtx,
        host: &dyn Host,
        path: &str,
    ) -> Result<(), AskError> {
        let mut told = self.told.lock().await;
        let changes = self.disk_changes(ctx, host, &told).await;
        let (changed, head, dirty) = changes.map_err(|err| match ctx.err() {
            Some(ended) => AskError::Ended(ended),
            None => {
                let folder = &self.key.folder;
                AskError::Failed(format!("read what changed in {folder}: {err}"))
            }
        })?;
        let mut events = Vec::new();
        for path in changed {
            let uri = file_uri(&path);
            if told.opened.contains_key(&path) {
                match self.open(&mut told, &path).await {
                    Ok(()) => continue,
                    Err(OpenError::Unread(_)) => {}
                    Err(OpenError::Untold(why)) => return Err(AskError::Failed(why)),
                }
                let closing = self.conn.notify_made("textDocument/didClose", || {
                    told.opened.remove(&path);
                    Raw::of(&json!({"textDocument": {"uri": &uri}}))
                });
                closing.await.map_err(AskError::Failed)?;
            }
            let exists = files::outside(move |fs| stamp_of(fs, &path).is_some()).await;
            events.push(json!({"uri": uri, "type": if exists { 2 } else { 3 }}));
        }
        if !events.is_empty() {
            let events = json!({ "changes": events });
            let telling = self.conn.notify("workspace/didChangeWatchedFiles", &events);
            telling.await.map_err(AskError::Failed)?;
        }
        told.head = head;
        told.dirty = dirty;
        self.open(&mut told, path).await.map_err(|err| match err {
            OpenError::Unread(why) | OpenError::Untold(why) => AskError::Failed(why),
        })
    }

    async fn open(&self, told: &mut Told, path: &str) -> Result<(), OpenError> {
        let at = path.to_string();
        let read = files::outside(move |fs| disk::read(fs, &at)).await;
        let text = read.map_err(|err| OpenError::Unread(err.to_string()))?;
        let sum: [u8; 32] = Sha256::digest(&text).into();
        let known = told.opened.get(path).copied();
        if known.is_some_and(|known| known.sum == sum) {
            return Ok(());
        }
        let version = known.map_or(1, |known| known.version + 1);
        let (uri, text) = (file_uri(path), tolerant_text(&text));
        let (method, params) = if known.is_some() {
            let params = json!({
                "textDocument": {"uri": uri, "version": version},
                "contentChanges": [{"text": text}],
            });
            ("textDocument/didChange", params)
        } else {
            let language = self.def.language_id(&self.key.language, path);
            let params = json!({"textDocument": {
                "uri": uri, "languageId": language, "version": version, "text": text,
            }});
            ("textDocument/didOpen", params)
        };
        let telling = self.conn.notify_made(method, || {
            told.opened.insert(path.into(), OpenFile { version, sum });
            Raw::of(&params)
        });
        telling.await.map_err(OpenError::Untold)
    }

    /// The files that changed since the server was last told, and what to remember once it has been told of them.
    async fn disk_changes(
        &self,
        ctx: &CancelCtx,
        host: &dyn Host,
        told: &Told,
    ) -> Result<(Vec<String>, String, HashMap<String, Stamp>), String> {
        let now = host.worktree(ctx, &self.key.folder, &told.head).await?;
        let paths = now.dirty;
        let dirty: HashMap<String, Stamp> = files::outside(move |fs| {
            let stamped = paths.into_iter().map(|path| {
                let stamp = stamp_of(fs, &path);
                (path, stamp)
            });
            stamped.collect()
        })
        .await;
        let mut changed = now.moved;
        let is_new = |(path, stamp): &(&String, &Stamp)| told.dirty.get(*path) != Some(stamp);
        changed.extend(dirty.iter().filter(is_new).map(|(path, _)| path.clone()));
        let is_clean = |path: &&String| !dirty.contains_key(*path);
        changed.extend(told.dirty.keys().filter(is_clean).cloned());
        changed.sort();
        changed.dedup();
        Ok((changed, now.head, dirty))
    }

    pub fn position(path: &str, line: i64, character: i64) -> Value {
        json!({
            "textDocument": {"uri": file_uri(path)},
            "position": {"line": line - 1, "character": character},
        })
    }

    pub async fn locations(
        &self,
        ctx: &CancelCtx,
        method: &str,
        params: &impl Serialize,
    ) -> Result<Vec<Location>, AskError> {
        let raw = self.conn.call(ctx, method, params).await?;
        let sent = raw.read::<Vec<SentLocation>>();
        let sent = sent.or_else(|_| raw.read_object().map(|one| vec![one]));
        let found = sent.unwrap_or_default().into_iter();
        Ok(found.filter_map(SentLocation::location).collect())
    }

    pub async fn hover(&self, ctx: &CancelCtx, params: &Value) -> Result<String, AskError> {
        let raw = self.conn.call(ctx, "textDocument/hover", params).await?;
        if raw.is_missing() {
            return Ok(String::new());
        }
        let hover: Hover = raw.read_object().map_err(AskError::Failed)?;
        Ok(hover_text(hover.contents))
    }
}

enum OpenError {
    /// The file cannot be read.
    Unread(String),
    /// The server did not get the message.
    Untold(String),
}

impl From<CallError> for AskError {
    fn from(err: CallError) -> AskError {
        match err {
            CallError::Ended(ended) => AskError::Ended(ended),
            err => AskError::Failed(err.to_string()),
        }
    }
}

impl SentLocation {
    fn location(self) -> Option<Location> {
        let (mut uri, mut range) = (self.uri, self.range);
        if !self.target_uri.is_empty() {
            uri = self.target_uri;
            range = self.target_selection_range.unwrap_or(range);
        }
        Some(Location {
            path: uri_path(&uri)?,
            line: range.start.line + 1,
            character: range.start.character,
            end_line: range.end.line + 1,
            end_char: range.end.character,
        })
    }
}

/// The text of what a server shows of a name, in any of the forms the protocol has had. Lists may hold lists.
fn hover_text(contents: Raw) -> String {
    let mut texts: Vec<String> = Vec::new();
    let mut left = vec![contents];
    while let Some(raw) = left.pop() {
        let markup = raw.read_object::<Markup>().unwrap_or_default().value;
        let text = if markup.is_empty() {
            raw.read::<String>().unwrap_or_default()
        } else {
            markup
        };
        let text = text.trim();
        if !text.is_empty() {
            texts.push(text.into());
        } else if let Ok(parts) = raw.read::<Vec<Raw>>() {
            left.extend(parts.into_iter().rev());
        }
    }
    texts.join("\n\n")
}
