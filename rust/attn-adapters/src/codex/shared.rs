//! The Codex app-server of each profile, which every Codex terminal of the profile uses.

mod view;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::ErrorKind;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_foundation::{launchenv, unixsock};
use attn_harness::Error;
use attn_harness::harness::{
    EnqueueNow, Exited, Host, ServerCaller, SessionID, SnapshotChanged, TerminalID, TerminalSpec,
    TerminalView, Turn,
};
use attn_network::codexshared::{CallError, Client, ClientInfo, Message, socket_dir};
use attn_network::json::Raw;
use attn_rt::golang::filepath::join;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{duration_string, round};
use attn_rt::{BoxFuture, CancelCtx, CtxError, files, gojson};
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::json;
use tokio_util::sync::CancellationToken;

pub use view::{CodexProxy, CodexView, Params};
pub(super) use view::{Launching, grant_approvals, set, text};

use super::compact::Compactions;
use super::harness::{CODEX_SERVER_TERMINAL_PREFIX, codex_server_terminal};
use super::hidden::{CODEX_LINK_KIND, ThreadStatus};
use super::hooks::generate_codex_server_config_overrides;
use super::restart::{RESTART_GRACE, START_COOLDOWN};
use crate::server::{
    self, Adopted, Config, EnsureOps, Instance, Probe, ServerProcesses, Supervisor, Waited,
};

const SERVER_AGENT: &str = "codex-app-server";
pub const CLIENT_NAME: &str = "codex-tui";
pub const SERVER_START_LIMIT: Duration = Duration::from_secs(30);
pub const SERVER_CALL_LIMIT: Duration = Duration::from_secs(5);
const EXIT_HANDLED: &str = "codex-server-exit-handled";
pub const STOPPING: &str = "daemon stopping";

const SERVER_LAUNCH_SCRIPT: &str = r#"
ulimit -Sn "$1"
shift
exec "$@"
"#;

/// The app-server of one profile.
pub type Link = Arc<Instance<CodexServer>>;

pub struct CodexShared {
    pub host: Arc<dyn Host>,
    pub(super) servers: Supervisor<CodexServer>,
    pub(super) known: Mutex<Known>,
    /// Held while a view opens or closes.
    pub(super) opening: tokio::sync::Mutex<()>,
    pub(super) probing: tokio::sync::Mutex<()>,
    pub(super) snapshot_changed: OnceLock<SnapshotChanged>,
    pub(super) update_check: OnceLock<EnqueueNow>,
}

#[derive(Default)]
pub(super) struct Known {
    pub views: HashMap<TerminalID, Arc<CodexView>>,
    /// How many times a view showed a conversation, to tell the latest.
    shown: u64,
    pub installed: String,
    pub latest: String,
    own_interrupts: HashSet<String>,
}

/// What attn knows of an app-server from the messages it sends.
pub struct CodexServer {
    pub socket: String,
    pub(super) seen: Mutex<ServerSeen>,
    pub events: ServerEvents,
}

#[derive(Default)]
pub(super) struct ServerSeen {
    pub control: Option<Arc<Client>>,
    /// The conversations that the server has loaded.
    pub held: HashMap<String, ThreadStatus>,
    pub compacting: Compactions,
    pub idle_waits: HashMap<String, Arc<CancellationToken>>,
    pub parents: HashMap<String, String>,
    attempt: Option<Attempt>,
    attempts: u64,
}

/// One connection to the server. What arrives before it is taken up waits.
struct Attempt {
    number: u64,
    connected: bool,
    early: Vec<Message>,
}

/// Work on what a server reported, one after the other.
#[derive(Default)]
pub struct ServerEvents(Arc<Mutex<Queue>>);

#[derive(Default)]
struct Queue {
    waiting: VecDeque<BoxFuture<()>>,
    running: bool,
}

impl ServerEvents {
    pub fn run(&self, host: &dyn Host, work: impl Future<Output = ()> + Send + 'static) {
        {
            let mut queue = self.0.lock();
            queue.waiting.push_back(Box::pin(work));
            if queue.running {
                return;
            }
            queue.running = true;
        }
        let queue = self.0.clone();
        let next = move || {
            let mut queue = queue.lock();
            let next = queue.waiting.pop_front();
            queue.running = next.is_some();
            next
        };
        let drain = async move {
            while let Some(work) = next() {
                work.await;
            }
        };
        if !host.life().go("codexServerEvents", drain) {
            *self.0.lock() = Queue::default();
        }
    }
}

impl CodexServer {
    pub fn client(&self) -> Option<Arc<Client>> {
        let seen = self.seen.lock();
        seen.control.clone().filter(|client| client.connected())
    }
}

impl ServerSeen {
    /// Takes the loaded conversations, and answers those that are gone.
    pub fn hold(&mut self, loaded: Vec<String>) -> Vec<String> {
        let fresh: HashMap<String, ThreadStatus> = loaded
            .into_iter()
            .map(|id| (id, ThreadStatus::default()))
            .collect();
        let before = std::mem::replace(&mut self.held, fresh);
        let gone: Vec<String> = before
            .into_keys()
            .filter(|id| !self.held.contains_key(id))
            .collect();
        for conversation in &gone {
            self.parents.remove(conversation);
        }
        gone
    }

    pub fn adopt(&mut self, subagent: &str, parent: &str) {
        if self.held.contains_key(subagent) {
            self.parents.insert(subagent.into(), parent.into());
        }
    }

    /// Follows which conversations are loaded. Answers one that is gone and one that is new, if any.
    fn track(&mut self, message: &Message) -> (Option<String>, Option<String>) {
        let Ok(said) = message.params.read_object::<Tracked>() else {
            return (None, None);
        };
        let Tracked {
            thread_id,
            thread,
            status,
        } = said;
        match &message.method[..] {
            "thread/started" if !thread.ephemeral && !thread.id.is_empty() => {
                self.held.insert(thread.id.clone(), thread.status);
                if !thread.parent.is_empty() {
                    self.adopt(&thread.id, &thread.parent);
                }
                (None, None)
            }
            "thread/status/changed" if status.kind != "notLoaded" && !thread_id.is_empty() => {
                let known = self.held.insert(thread_id.clone(), status).is_some();
                (None, (!known).then_some(thread_id))
            }
            method if method == "thread/closed" || status.kind == "notLoaded" => {
                self.parents.remove(&thread_id);
                let gone = self.held.remove(&thread_id).is_some();
                (gone.then_some(thread_id), None)
            }
            _ => (None, None),
        }
    }
}

gojson::from_json! {
    struct Tracked {
        #[serde(rename = "threadId")]
        thread_id: String,
        thread: TrackedThread,
        status: ThreadStatus,
    }

    struct TrackedThread {
        id: String,
        ephemeral: bool,
        #[serde(rename = "parentThreadId")]
        parent: String,
        status: ThreadStatus,
    }

    #[derive(Clone)]
    pub(super) struct Loaded {
        pub data: Vec<String>,
    }

    pub(super) struct ThreadRead {
        pub thread: ReadThread,
    }

    pub(super) struct ReadThread {
        #[serde(rename = "parentThreadId")]
        pub parent: String,
        pub path: String,
        pub status: ThreadStatus,
    }
}

/// The context ends the call, and so does the limit of every call.
pub(super) async fn call(
    ctx: &CancelCtx,
    client: &Client,
    method: &str,
    params: &impl Serialize,
) -> Result<Raw, CallError> {
    let (ctx, _limit) = ctx.with_timeout(SERVER_CALL_LIMIT);
    client.call(&ctx, method, params).await
}

pub(super) async fn ask<T: DeserializeOwned + Default>(
    ctx: &CancelCtx,
    client: &Client,
    method: &str,
    params: &impl Serialize,
) -> Result<T, CallError> {
    let answer = call(ctx, client, method, params).await?;
    Ok(answer.read_object()?)
}

pub(super) async fn read_thread(
    ctx: &CancelCtx,
    client: &Client,
    conversation: &str,
) -> Result<ReadThread, CallError> {
    let params = json!({"threadId": conversation});
    let read: ThreadRead = ask(ctx, client, "thread/read", &params).await?;
    Ok(read.thread)
}

fn words(last: Option<Error>) -> String {
    last.map_or("<nil>".into(), |last| last.to_string())
}

/// What brings up the app-server of a profile.
struct Bringing {
    shared: Arc<CodexShared>,
    link: Link,
    ctx: CancelCtx,
    executable: String,
}

impl Waited for Bringing {
    async fn probe(&mut self) -> Probe {
        self.shared.connect_once(&self.ctx, &self.link).await
    }

    async fn exited(&mut self, last: Option<Error>) -> Error {
        let version = self.shared.version_label(&self.ctx).await;
        let (profile, last) = (&self.link.profile, words(last));
        format!("the shared Codex app-server of profile {profile} exited before answering ({version}): {last}").into()
    }

    async fn timed_out(&mut self, last: Option<Error>) -> Error {
        let version = self.shared.version_label(&self.ctx).await;
        let (profile, last) = (&self.link.profile, words(last));
        let limit = duration_string(SERVER_START_LIMIT);
        format!("the shared Codex app-server of profile {profile} did not answer within {limit} ({version}): {last}").into()
    }
}

impl EnsureOps<CodexShared> for Bringing {
    fn already_connected(&mut self) -> bool {
        self.link.state.client().is_some()
    }

    async fn adopt(&mut self, ctx: &CancelCtx, running: bool) -> Result<Adopted, Error> {
        if !running {
            return Ok(Adopted::Restart);
        }
        let terminals = self.shared.host.terminals();
        terminals.adopt(ctx, self.link.terminal.as_str()).await;
        self.shared.recall_binary(ctx, &self.link).await;
        Ok(Adopted::NeedsProbe)
    }

    async fn start(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        let shared = self.shared.clone();
        shared.start_server(ctx, &self.link, &self.executable).await
    }

    fn cooling_down(&mut self, elapsed: Duration, failure: String) -> Error {
        let elapsed = duration_string(round(elapsed, Duration::from_secs(1)));
        let (profile, cooldown) = (&self.link.profile, duration_string(START_COOLDOWN));
        format!("the shared Codex app-server of profile {profile} exited before answering {elapsed} ago, and attn starts it again {cooldown} after that: {failure}").into()
    }
}

impl CodexShared {
    pub fn new(host: Arc<dyn Host>) -> Arc<CodexShared> {
        let shared = Arc::new(CodexShared {
            servers: Supervisor::new(Config {
                name: "shared Codex",
                terminal_prefix: CODEX_SERVER_TERMINAL_PREFIX,
                host: host.clone(),
                stop_grace: RESTART_GRACE,
                start_timeout: SERVER_START_LIMIT,
                start_cooldown: START_COOLDOWN,
                idle_pause_point: None,
                exit_pause_point: Some(EXIT_HANDLED),
            }),
            host,
            known: Mutex::default(),
            opening: tokio::sync::Mutex::default(),
            probing: tokio::sync::Mutex::default(),
            snapshot_changed: OnceLock::new(),
            update_check: OnceLock::new(),
        });
        let snapshot = shared.snapshot();
        let changed = shared.host.register_profile_snapshot(snapshot);
        let _ = shared.snapshot_changed.set(changed);
        shared
    }

    pub(super) fn logf(&self, line: &str) {
        self.host.logf(&format!("shared Codex: {line}"));
    }

    pub(super) fn dir(&self) -> String {
        socket_dir(self.host.data_dir())
    }

    pub(super) async fn ensure_dir(&self) -> Result<(), Error> {
        let dir = self.dir();
        Ok(files::run(move |fs| unixsock::ensure_private_dir(fs, &dir)).await?)
    }

    fn config_hash_path(&self, profile: &str) -> String {
        let name = format!("{}.config", server::profile_key(profile));
        join(&[&self.dir(), &name])
    }

    async fn config_overrides(&self, profile: &str) -> Vec<String> {
        let attn = files::outside(launchenv::active_attn_executable).await;
        generate_codex_server_config_overrides(&attn, self.host.daemon_socket(), profile)
    }

    pub(super) async fn config_hash(&self, profile: &str) -> String {
        server::digest(&self.config_overrides(profile).await)
    }

    pub(super) fn server(&self, profile: &str) -> Link {
        server::instance(self, profile)
    }

    /// Refuses a conversation that another profile's server holds.
    pub fn admit(&self, profile: &str, conversation: &str) -> Result<(), Error> {
        match self.loaded_elsewhere(profile, conversation) {
            Some(other) if !conversation.is_empty() => Err(format!("conversation {conversation} is open in the shared Codex of profile {other}; it can open here once that profile lets it go, about a minute after no terminal shows it").into()),
            _ => Ok(()),
        }
    }

    pub(super) async fn ensure_server(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        executable: &str,
    ) -> Result<Link, Error> {
        let bringing = |link| Bringing {
            shared: self.clone(),
            link,
            ctx: ctx.clone(),
            executable: executable.into(),
        };
        let ensured = server::ensure(self, ctx, profile, false, bringing).await?;
        Ok(ensured.server)
    }

    pub(super) async fn start_server(
        &self,
        ctx: &CancelCtx,
        link: &Link,
        executable: &str,
    ) -> Result<(), Error> {
        let terminals = self.host.terminals();
        let cleared = terminals.remove(ctx, link.terminal.as_str()).await;
        cleared.map_err(|err| format!("clear the exited Codex app-server: {err}"))?;
        self.ensure_dir().await?;
        remove_socket(&link.state.socket).await?;
        let limit = open_file_limit().map_err(|err| {
            format!("read the open-file limit for the shared Codex app-server: {err}")
        })?;
        let binary = self.binary(executable).await?;
        let config_hash = self.config_hash(&link.profile).await;
        let (path, hash) = (self.config_hash_path(&link.profile), config_hash.clone());
        let written = files::run(move |fs| {
            server::write_config_hash(fs, &path, &hash)
                .map_err(|err| PathError::new("open", &path, err).to_string())
        });
        written.await?;
        let limit = limit.to_string();
        let mut argv: Vec<String> = [
            "/bin/sh",
            "-c",
            SERVER_LAUNCH_SCRIPT,
            "attn-codex-server",
            &limit,
            &binary,
        ]
        .map(String::from)
        .into();
        argv.extend(self.server_args(&link.profile, &link.state.socket).await);
        let resolved = super::versions::resolved_binary(&binary).await;
        let spec = TerminalSpec {
            id: link.terminal.clone(),
            agent: SERVER_AGENT.into(),
            label: "Codex app-server".into(),
            dir: self.dir(),
            executable: resolved.clone(),
            argv,
            env: Vec::new(),
        };
        let started = terminals.start(ctx, spec).await;
        started.map_err(|err| format!("start the shared Codex app-server: {err}"))?;
        link.update_applied(|applied| {
            applied.binary = resolved;
            applied.config_hash = config_hash;
        });
        self.logf(&format!(
            "started the app-server of profile {} in terminal {} with an open-file limit of {limit}",
            link.profile, link.terminal
        ));
        Ok(())
    }

    pub(super) async fn server_args(&self, profile: &str, socket: &str) -> Vec<String> {
        let mut args = vec!["app-server".to_string()];
        for setting in self.config_overrides(profile).await {
            args.extend(["-c".into(), setting]);
        }
        args.extend(["--listen".into(), format!("unix://{socket}")]);
        args
    }

    pub(super) async fn connect(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        link: &Link,
    ) -> Result<(), Error> {
        let mut bringing = Bringing {
            shared: self.clone(),
            link: link.clone(),
            ctx: ctx.clone(),
            executable: String::new(),
        };
        let terminal = link.terminal.as_str();
        server::poll_ready(&**self, ctx, terminal, SERVER_START_LIMIT, &mut bringing).await
    }

    async fn connect_once(self: &Arc<Self>, ctx: &CancelCtx, link: &Link) -> Probe {
        let number = {
            let mut seen = link.state.seen.lock();
            seen.attempts += 1;
            let number = seen.attempts;
            seen.attempt = Some(Attempt {
                number,
                connected: false,
                early: Vec::new(),
            });
            number
        };
        let (client, loaded) = match self.open_control(ctx, link, number).await {
            Ok(opened) => opened,
            Err(err) => {
                let mut seen = link.state.seen.lock();
                let unused = |attempt: &mut Attempt| attempt.number == number && !attempt.connected;
                seen.attempt.take_if(unused);
                return match self.host.life().done().is_cancelled() {
                    true => Probe::Failed(STOPPING.into()),
                    false => Probe::Waiting(Some(err.into())),
                };
            }
        };
        let mut applied = link.applied();
        if applied.config_hash.is_empty() {
            let path = self.config_hash_path(&link.profile);
            let read = files::run(move |fs| server::read_config_hash(fs, &path)).await;
            applied.config_hash = read.unwrap_or_default();
        }
        applied.version = client.server_version().into();
        let refusal_key = server::Server::refusal_key(&**self, &applied);
        let (gone, held) = link.state.seen.lock().take_up(&client, loaded);
        link.connect(CtxError::Canceled, applied);
        link.clear_refusal(&refusal_key);
        self.lose(link, gone);
        self.versions_changed(&[&link.profile]).await;
        let watching = self.clone().watch_control(link.clone(), client.clone());
        if !self.host.life().go("codexServerControl", watching) {
            link.state.seen.lock().let_go(&client);
            link.clear(CtxError::Cause(STOPPING.into()));
            client.close();
            return Probe::Failed(STOPPING.into());
        }
        self.read_loaded(link, &client, &held).await;
        let (shared, read) = (self.clone(), link.clone());
        link.state.events.run(&*self.host, async move {
            shared.read_hidden(&read, &client).await;
        });
        let (shared, profile) = (self.clone(), link.profile.clone());
        link.state.events.run(&*self.host, async move {
            shared.refresh_installed().await;
            server::reconcile_when_quiet(&shared, &profile).await;
        });
        Probe::Ready
    }

    async fn open_control(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        link: &Link,
        attempt: u64,
    ) -> Result<(Arc<Client>, Vec<String>), CallError> {
        let (shared, observed) = (Arc::downgrade(self), link.clone());
        let observe = move |message| -> BoxFuture<()> {
            if let Some(shared) = shared.upgrade() {
                shared.observe_server(&observed, attempt, message);
            }
            Box::pin(std::future::ready(()))
        };
        let (ctx, _limit) = ctx.with_timeout(SERVER_CALL_LIMIT);
        let info = ClientInfo {
            name: CLIENT_NAME.into(),
            version: "1".into(),
        };
        let (life, socket) = (self.host.life(), &link.state.socket);
        let client = Client::connect(&ctx, life, socket, &info, Some(Box::new(observe))).await?;
        match client.call(&ctx, "thread/loaded/list", &json!({})).await {
            Ok(loaded) => {
                let loaded: Loaded = loaded.read_object().unwrap_or_default();
                Ok((client, loaded.data))
            }
            Err(err) => {
                client.close();
                Err(err)
            }
        }
    }

    fn watch_control(self: Arc<Self>, link: Link, client: Arc<Client>) -> BoxFuture<()> {
        Box::pin(async move {
            tokio::select! {
                () = self.host.life().done().cancelled() => {
                    client.close();
                    client.done().cancelled().await;
                }
                () = client.done().cancelled() => {}
            }
            link.state.seen.lock().let_go(&client);
            self.reconnect(&link).await;
        })
    }

    async fn reconnect(self: &Arc<Self>, link: &Link) {
        let ctx = self.host.life().ctx();
        let _ensuring = link.ensuring.lock().await;
        if ctx.err().is_some()
            || link.state.client().is_some()
            || !server::running(&**self, ctx, link.terminal.as_str()).await
        {
            return;
        }
        if let Err(err) = self.connect(ctx, link).await {
            self.logf(&format!(
                "reconnecting to the app-server of profile {}: {err}",
                link.profile
            ));
        }
    }

    pub(super) fn lose(self: &Arc<Self>, link: &Link, conversations: Vec<String>) {
        for conversation in conversations {
            let (shared, lost) = (self.clone(), link.clone());
            link.state.events.run(&*self.host, async move {
                shared.lost(&lost, &conversation).await;
            });
        }
    }

    fn observe_server(self: &Arc<Self>, link: &Link, attempt: u64, message: Message) {
        let (gone, discovered) = {
            let mut seen = link.state.seen.lock();
            let connected = match &seen.attempt {
                Some(current) if current.number == attempt => current.connected,
                _ => return,
            };
            match &message.method[..] {
                "thread/name/updated" => return self.observe_name(link, &message),
                "thread/status/changed" => self.observe_status(link, &mut seen, &message),
                "thread/started" | "thread/closed" => {}
                _ => return,
            }
            if !connected {
                if let Some(attempt) = &mut seen.attempt {
                    attempt.early.push(message);
                }
                return;
            }
            seen.track(&message)
        };
        self.lose(link, gone.into_iter().collect());
        let (shared, link) = (self.clone(), link.clone());
        link.clone().state.events.run(&*self.host, async move {
            if let Some(discovered) = discovered
                && let Some(client) = link.state.client()
            {
                shared.read_loaded(&link, &client, &[discovered]).await;
            }
            shared.blockers_changed(&link).await;
        });
    }

    async fn lost(self: &Arc<Self>, link: &Link, conversation: &str) {
        let again = link.state.seen.lock().held.contains_key(conversation);
        let session = self.holder(&link.profile, conversation).await;
        let sessions = self.host.sessions();
        if again || sessions.get(session.as_str()).await.is_none() {
            return;
        }
        sessions.finish_usage(session.as_str()).await;
        self.observe(session.as_str(), Turn::Ended).await;
    }

    /// Asks the server for the parent and the status of conversations that it has loaded.
    pub(super) async fn read_loaded(&self, link: &Link, client: &Client, loaded: &[String]) {
        for id in loaded {
            let thread = match read_thread(self.host.life().ctx(), client, id).await {
                Ok(thread) => thread,
                Err(err) => {
                    self.logf(&format!(
                        "reading conversation {id} from the app-server of profile {}: {err}",
                        link.profile
                    ));
                    continue;
                }
            };
            let mut seen = link.state.seen.lock();
            if !thread.parent.is_empty() {
                seen.adopt(id, &thread.parent);
            }
            if let Some(known) = seen.held.get_mut(id)
                && known.kind.is_empty()
            {
                *known = thread.status;
            }
        }
    }

    pub(super) fn adopt(&self, profile: &str, subagent: &str, parent: &str) {
        if let Some(link) = self.servers.get(profile) {
            link.state.seen.lock().adopt(subagent, parent);
        }
    }

    async fn resolve_parent(&self, profile: &str, conversation: &str) -> Option<String> {
        let link = self.servers.get(profile)?;
        let parent = || link.state.seen.lock().parents.get(conversation).cloned();
        if let Some(known) = parent() {
            return Some(known);
        }
        let client = link.state.client()?;
        self.read_loaded(&link, &client, &[conversation.into()])
            .await;
        parent()
    }

    /// The session and the terminal that a call of a conversation comes from. The session is empty when none holds it.
    pub async fn resolve_caller(&self, caller: &ServerCaller) -> (SessionID, TerminalID) {
        let profile = &caller.scope;
        let mut conversation = caller.conversation.trim().to_string();
        if conversation.is_empty() {
            return Default::default();
        }
        let shown = self.terminal_showing(profile, &conversation);
        let view = shown.unwrap_or_default();
        for _ in 0..8 {
            if let Some(shown) = self.terminal_showing(profile, &conversation)
                && let Some(session) = self.host.sessions().showing(shown.as_str())
            {
                return (session, view);
            }
            let session = self.holder(profile, &conversation).await;
            if !session.is_empty() {
                return (session, view);
            }
            match self.resolve_parent(profile, &conversation).await {
                Some(parent) => conversation = parent,
                None => break,
            }
        }
        (SessionID::default(), view)
    }

    pub(super) fn connected_client(&self, profile: &str) -> Option<Arc<Client>> {
        self.servers.get(profile)?.state.client()
    }

    pub async fn terminal_exited(self: &Arc<Self>, terminal: &str, exited: Exited) {
        match self.servers.runs_terminal(terminal) {
            true => server::terminal_exited(self, terminal, exited).await,
            false => self.terminal_dropped(terminal).await,
        }
    }

    pub async fn recover_processes(self: &Arc<Self>, ctx: &CancelCtx) {
        let servers = Recovering(self.clone());
        server::recover_processes(ctx, &*self.host, "shared Codex", &servers).await;
    }

    pub async fn recover_views(self: &Arc<Self>, ctx: &CancelCtx) {
        let reopen = |view: TerminalView| {
            let shared = self.clone();
            async move {
                shared
                    .open_view(view.terminal.as_str(), &view.profile)
                    .await?;
                if let Some(view) = shared.view(view.terminal.as_str()) {
                    view.seen.lock().started = true;
                }
                Ok(())
            }
        };
        server::recover_views(ctx, &*self.host, "shared Codex", CODEX_LINK_KIND, reopen).await;
        for profile in self.servers.profiles() {
            server::idle_soon(self, &profile);
        }
    }

    pub fn check_updates_with(&self, enqueue: EnqueueNow) {
        let _ = self.update_check.set(enqueue);
    }

    pub fn interrupting(&self, turn: &str) {
        self.known.lock().own_interrupts.insert(turn.into());
    }

    /// Whether attn itself stopped the turn. It answers so once.
    pub fn took_own_interrupt(&self, turn: &str) -> bool {
        self.known.lock().own_interrupts.remove(turn)
    }

    /// Closes the sockets of the views and the connections to the servers, which run on.
    pub async fn close(&self) {
        let views: Vec<_> = self.known.lock().views.values().cloned().collect();
        for view in views {
            view.close().await;
        }
        for link in self.servers.all() {
            if let Some(client) = link.state.client() {
                client.close();
            }
        }
    }
}

impl ServerSeen {
    /// Makes the connection the one that attn uses. Answers the conversations that are gone, and those that are held.
    fn take_up(&mut self, client: &Arc<Client>, loaded: Vec<String>) -> (Vec<String>, Vec<String>) {
        self.control = Some(client.clone());
        let mut gone = self.hold(loaded);
        let early = self.attempt.as_mut().map(|attempt| {
            attempt.connected = true;
            std::mem::take(&mut attempt.early)
        });
        for message in early.unwrap_or_default() {
            gone.extend(self.track(&message).0);
        }
        (gone, self.held.keys().cloned().collect())
    }

    fn let_go(&mut self, client: &Arc<Client>) {
        self.control.take_if(|control| Arc::ptr_eq(control, client));
    }
}

struct Recovering(Arc<CodexShared>);

impl ServerProcesses for Recovering {
    fn terminal(&self, profile: &str) -> TerminalID {
        codex_server_terminal(profile)
    }

    async fn launched(&self, session: &str) -> bool {
        self.0.launched_shared(session).await
    }

    async fn reconnect(&self, ctx: &CancelCtx, profile: &str) -> Result<(), Error> {
        let (ctx, _limit) = ctx.with_timeout(SERVER_CALL_LIMIT);
        self.0.ensure_server(&ctx, profile, "").await.map(drop)
    }

    async fn missing(&self, profile: &str) {
        self.0.server_gone(profile).await;
    }
}

pub(super) async fn remove_socket(path: &str) -> Result<(), Error> {
    let path = path.to_string();
    let removed = files::run(move |fs| match fs.remove_file(&path) {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            Err(PathError::new("remove", &path, err).to_string())
        }
        _ => Ok(()),
    });
    Ok(removed.await?)
}

fn open_file_limit() -> Result<libc::rlim_t, String> {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: it writes the limit it is given.
    match unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } {
        0 => Ok(limit.rlim_cur),
        _ => {
            let err = std::io::Error::last_os_error();
            Err(attn_rt::golang::text::os_error(&err))
        }
    }
}
