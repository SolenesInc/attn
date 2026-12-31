//! The socket through which one terminal's Codex reaches the server of its profile. attn changes what passes: a
//! conversation starts with attn's tools and instructions, and attn learns which one the terminal shows.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::unixsock;
use attn_harness::Error;
use attn_harness::harness::{Move, Reporter, SessionID, TerminalID, TerminalView, user_env_lookup};
use attn_network::codexshared::{
    CallError, Client, Delivered, Message, OnReply, Prepared, dial, proxy,
};
use attn_network::json::Raw;
use attn_rt::golang::filepath::join;
use attn_rt::golang::{duration_string, quote, round};
use attn_rt::{BoxFuture, CancelCtx, CtxError, files, gojson};
use attn_transcript::prompts::render_text;
use http_body_util::Full;
use hyper::body::{Bytes, Incoming};
use hyper::header::{CONTENT_TYPE, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::server::create_response_with_body;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_util::sync::CancellationToken;

use super::super::caller::SHARED_CODEX_SERVER_PREFIX;
use super::super::harness::CODEX_ID;
use super::super::hidden::{CODEX_LINK_KIND, NamedThread};
use super::super::hooks::{CodexSetting, codex_plugin_mcp_servers};
use super::super::thread_map::{Tools, inject_developer_text, serve_codex_tools};
use super::super::trust::read_codex_folder_trust;
use super::{CodexShared, Link, STOPPING, ask};
use crate::server;

const OPENING_NOTE_LIMIT: Duration = Duration::from_mins(1);
/// The most that a frame which closes a WebSocket holds, less its code.
const CLOSE_REASON_LIMIT: usize = 123;

/// The parameters of a request to Codex. A value that attn does not change goes on as it came.
pub type Params = BTreeMap<String, Raw>;

type Answer = Response<Full<Bytes>>;

pub(in crate::codex) fn set(params: &mut Params, name: &str, value: &(impl Serialize + ?Sized)) {
    params.insert(name.into(), Raw::of(&value));
}

pub(in crate::codex) fn text(params: &Params, name: &str) -> Option<String> {
    let value = params.get(name)?;
    value.text().starts_with('"').then(|| value.read().ok())?
}

fn object(params: &Params, name: &str) -> Params {
    let value = params.get(name).map(Raw::read_object);
    value.and_then(Result::ok).unwrap_or_default()
}

pub struct CodexView {
    pub terminal: TerminalID,
    pub profile: String,
    socket: String,
    closing: CancellationToken,
    /// Held while attn takes up a reply of the server, and to end the connections between two of them.
    replies: tokio::sync::Mutex<()>,
    pub(in crate::codex) seen: Mutex<ViewSeen>,
}

#[derive(Default)]
pub(in crate::codex) struct ViewSeen {
    pub proxies: Vec<Arc<CodexProxy>>,
    pub started: bool,
    /// How many conversations are being opened.
    opening: usize,
    pub thread: String,
    pub shown: u64,
    /// The folder that attn says is trusted.
    trusted: String,
    pub version: String,
    /// The conversations that were opened here and got no prompt yet.
    unprompted: HashSet<String>,
}

impl ViewSeen {
    /// Whether the terminal's Codex shows no conversation yet, or opens one.
    pub fn is_starting(&self) -> bool {
        !self.started || self.opening > 0
    }
}

impl CodexView {
    fn remote(&self) -> String {
        format!("unix://{}", self.socket)
    }

    pub(super) async fn close(&self) {
        self.closing.cancel();
        let socket = self.socket.clone();
        let _ = files::run(move |fs| fs.remove_file(&socket)).await;
    }
}

/// One connection of a terminal's Codex to the server.
pub struct CodexProxy {
    ctx: CancelCtx,
    mcp_startup: McpStartup,
}

impl CodexProxy {
    pub fn drop_connection(&self) {
        self.ctx.cancel();
    }
}

/// Which MCP servers a connection was told are starting. Codex ends a turn on its screen once the last one is up, so a
/// connection that joined a loaded conversation is told of none.
#[derive(Default)]
struct McpStartup(Mutex<StartingServers>);

#[derive(Default)]
struct StartingServers {
    joined: HashMap<String, bool>,
    starting: HashMap<String, HashSet<String>>,
}

struct Startup {
    forwards: bool,
    last_started: bool,
}

impl McpStartup {
    fn resuming(&self, link: &Link, message: &Message) {
        let Ok(NamedThread { thread }) = message.params.read_object() else {
            return;
        };
        let loaded = link.state.seen.lock().held.contains_key(&thread);
        let mut known = self.0.lock();
        known.starting.remove(&thread);
        known.joined.entry(thread).or_insert(loaded);
    }

    fn record(&self, conversation: &str, server: &str, status: &str) -> Startup {
        let mut known = self.0.lock();
        let told = |last_started| Startup {
            forwards: true,
            last_started,
        };
        if known.joined.get(conversation) == Some(&true) {
            return Startup {
                forwards: false,
                last_started: false,
            };
        }
        if status == "starting" {
            let servers = known.starting.entry(conversation.into()).or_default();
            servers.insert(server.into());
            return told(false);
        }
        let Some(servers) = known.starting.get_mut(conversation) else {
            return told(false);
        };
        let last = servers.remove(server) && servers.is_empty();
        if last {
            known.starting.remove(conversation);
        }
        told(last)
    }

    fn starting(&self, conversation: &str) -> bool {
        self.0.lock().starting.contains_key(conversation)
    }
}

gojson::from_json! {
    struct StartupStatus {
        #[serde(rename = "threadId")]
        thread: String,
        name: String,
        status: String,
    }

    struct Opened {
        thread: OpenedThread,
    }

    struct OpenedThread {
        id: String,
        path: String,
        #[serde(rename = "parentThreadId")]
        parent: String,
    }

    struct ConfigRead {
        config: UserConfig,
    }

    /// What attn asks of the user's own Codex config.
    pub(in crate::codex) struct UserConfig {
        mcp_servers: BTreeMap<String, Raw>,
        pub developer_instructions: String,
    }
}

/// How a terminal starts its Codex: the socket to give it, and the Codex to run.
pub struct Launch {
    pub remote: String,
    pub executable: String,
}

/// What a terminal launches its Codex for.
#[derive(Clone, Copy)]
pub struct Launching<'a> {
    pub terminal: &'a str,
    pub dir: &'a str,
    pub profile: &'a str,
    pub user_trusts: bool,
    pub configured: &'a str,
}

/// A request that opens a conversation or takes one up, once it went to the server.
struct Opening {
    view: Arc<CodexView>,
    connection: CancelCtx,
    /// The request makes a new conversation.
    opened: bool,
    first_of_its_session: bool,
    forked_from: String,
}

pub(in crate::codex) fn grant_approvals(params: &mut Params, route: Option<ApprovalRoute>) {
    match route {
        Some(ApprovalRoute::Bypass) => {
            set(params, "approvalPolicy", "never");
            set(params, "sandbox", "danger-full-access");
        }
        Some(ApprovalRoute::Reviewer) => {
            set(params, "approvalPolicy", "on-request");
            set(params, "approvalsReviewer", "auto_review");
        }
        _ => {}
    }
}

fn call_outcome(called: &Result<(), CallError>) -> &'static str {
    match called {
        Ok(()) => "ok",
        Err(CallError::Ended(CtxError::DeadlineExceeded)) => "local_deadline",
        Err(CallError::Ended(CtxError::Canceled)) => "connection_ended",
        Err(CallError::Refused { .. }) => "server_error",
        Err(_) => "disconnected",
    }
}

fn unavailable(why: &str) -> Answer {
    let mut answer = Response::new(Full::from(format!("{why}\n")));
    *answer.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
    let headers = answer.headers_mut();
    let plain = HeaderValue::from_static("text/plain; charset=utf-8");
    headers.insert(CONTENT_TYPE, plain);
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    answer
}

fn refused(why: &str) -> Answer {
    let mut answer = unavailable(why);
    *answer.status_mut() = StatusCode::BAD_REQUEST;
    answer
}

impl CodexShared {
    pub(in crate::codex) fn view_socket(&self, terminal: &str) -> String {
        let sum = Sha256::digest(terminal.as_bytes());
        let key: String = sum[..8].iter().map(|byte| format!("{byte:02x}")).collect();
        join(&[&self.dir(), &format!("t-{key}.sock")])
    }

    pub(in crate::codex) fn view(&self, terminal: &str) -> Option<Arc<CodexView>> {
        self.known.lock().views.get(terminal).cloned()
    }

    pub async fn prepare_launch(
        self: &Arc<Self>,
        launching: Launching<'_>,
    ) -> Result<Launch, Error> {
        let Launching {
            terminal, profile, ..
        } = launching;
        let remote = self.open_view(terminal, profile).await?;
        let installed = self.binary(launching.configured).await?;
        let life = self.host.life().ctx();
        self.ensure_server(life, profile, &installed).await?;
        self.answer_trust_if_known(launching).await;
        self.refresh_installed_soon();
        Ok(Launch {
            remote,
            executable: self.terminal_binary(profile, &installed).await,
        })
    }

    pub async fn relaunch(self: &Arc<Self>, launching: Launching<'_>) -> Result<Launch, Error> {
        let terminal = launching.terminal;
        let Some(view) = self.view(terminal) else {
            return self.prepare_launch(launching).await;
        };
        let installed = self.binary(launching.configured).await?;
        self.answer_trust_if_known(launching).await;
        let life = self.host.life().ctx();
        if let Err(err) = self.ensure_server(life, &view.profile, "").await {
            self.logf(&format!(
                "relaunching terminal {terminal} before its app-server answers: {err}"
            ));
        }
        Ok(Launch {
            remote: view.remote(),
            executable: self.terminal_binary(&view.profile, &installed).await,
        })
    }

    async fn answer_trust_if_known(&self, launching: Launching<'_>) {
        let trust = read_codex_folder_trust(&*self.host, launching.dir).await;
        if trust.is_ok_and(|trust| trust.known(launching.user_trusts))
            && let Some(view) = self.view(launching.terminal)
        {
            view.seen.lock().trusted = launching.dir.into();
        }
    }

    /// Opens the socket of a terminal, unless it is open. Answers it as Codex takes it.
    pub(in crate::codex) async fn open_view(
        self: &Arc<Self>,
        terminal: &str,
        profile: &str,
    ) -> Result<String, Error> {
        let _opening = self.opening.lock().await;
        if let Some(view) = self.view(terminal) {
            return Ok(view.remote());
        }
        self.ensure_dir().await?;
        let view = Arc::new(CodexView {
            terminal: TerminalID::new(terminal),
            profile: profile.into(),
            socket: self.view_socket(terminal),
            closing: CancellationToken::new(),
            replies: tokio::sync::Mutex::default(),
            seen: Mutex::default(),
        });
        let socket = view.socket.clone();
        let listening = files::run(move |fs| unixsock::listen_atomically(fs, &socket)).await;
        let listener = listening
            .and_then(|listener| UnixListener::from_std(listener).map_err(|err| err.to_string()))
            .map_err(|err| format!("open the Codex proxy of terminal {terminal}: {err}"))?;
        let record = TerminalView {
            terminal: TerminalID::new(terminal),
            kind: CODEX_LINK_KIND.into(),
            profile: profile.into(),
        };
        if let Err(err) = self.host.records().save_terminal_view(record).await {
            view.close().await;
            return Err(err);
        }
        let serving = self.clone().accept(view.clone(), listener);
        if !self.host.life().go("codexView", serving) {
            view.close().await;
            return Err(STOPPING.into());
        }
        let remote = view.remote();
        self.known
            .lock()
            .views
            .insert(TerminalID::new(terminal), view);
        Ok(remote)
    }

    pub async fn terminal_dropped(self: &Arc<Self>, terminal: &str) {
        let dropped = {
            let _opening = self.opening.lock().await;
            let Some(view) = self.known.lock().views.remove(terminal) else {
                return;
            };
            view.close().await;
            if let Err(err) = self.host.records().delete_terminal_view(terminal).await {
                self.logf(&err.to_string());
            }
            view
        };
        self.versions_changed(&[&dropped.profile]).await;
        server::idle_soon(self, &dropped.profile);
    }

    /// Ends the connections of a terminal whose Codex is about to be replaced.
    pub async fn retire_connections(&self, terminal: &str) {
        let Some(view) = self.view(terminal) else {
            return;
        };
        let _replies = view.replies.lock().await;
        let mut seen = view.seen.lock();
        seen.started = false;
        for proxy in &seen.proxies {
            proxy.drop_connection();
        }
    }

    async fn accept(self: Arc<Self>, view: Arc<CodexView>, listener: UnixListener) {
        loop {
            let accepted = tokio::select! {
                biased;
                () = view.closing.cancelled() => return,
                () = self.host.life().done().cancelled() => return,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((conn, _)) => {
                    let serving = self.clone().serve_connection(view.clone(), conn);
                    self.host.life().go("codexViewRequests", serving);
                }
                Err(_) => attn_rt::realtime::io_sleep(Duration::from_millis(5)).await,
            }
        }
    }

    async fn serve_connection(self: Arc<Self>, view: Arc<CodexView>, conn: UnixStream) {
        let service = hyper::service::service_fn(|request| {
            let (shared, view) = (self.clone(), view.clone());
            async move { Ok::<_, Infallible>(shared.answer(view, request).await) }
        });
        let serving = hyper::server::conn::http1::Builder::new()
            .serve_connection(TokioIo::new(conn), service)
            .with_upgrades();
        tokio::select! {
            biased;
            () = view.closing.cancelled() => {}
            () = self.host.life().done().cancelled() => {}
            _ = serving => {}
        }
    }

    /// The task that serves a request goes on when its connection goes, so that a server it starts is taken up.
    async fn answer(self: Arc<Self>, view: Arc<CodexView>, request: Request<Incoming>) -> Answer {
        let (answer, answered) = oneshot::channel();
        let serving = self.clone().serve_view(view, request, answer);
        if !self.host.life().go("codexViewConnection", serving) {
            return unavailable("attn is stopping");
        }
        let answered = answered.await;
        answered.unwrap_or_else(|_| unavailable("attn is stopping"))
    }

    async fn serve_view(
        self: Arc<Self>,
        view: Arc<CodexView>,
        request: Request<Incoming>,
        answer: oneshot::Sender<Answer>,
    ) {
        let (ctx, _drop) = self.host.life().ctx().with_cancel();
        let proxy = Arc::new(CodexProxy {
            ctx,
            mcp_startup: McpStartup::default(),
        });
        view.seen.lock().proxies.push(proxy.clone());
        self.connect_view(&view, &proxy, request, answer).await;
        proxy.drop_connection();
        let mut seen = view.seen.lock();
        seen.proxies.retain(|other| !Arc::ptr_eq(other, &proxy));
        drop(seen);
        self.views_changed(&view.profile);
    }

    async fn connect_view(
        self: &Arc<Self>,
        view: &Arc<CodexView>,
        proxy: &Arc<CodexProxy>,
        mut request: Request<Incoming>,
        answer: oneshot::Sender<Answer>,
    ) {
        let (terminal, profile) = (&view.terminal, &view.profile);
        let life = self.host.life().ctx();
        let link = match self.ensure_server(life, profile, "").await {
            Ok(_) if proxy.ctx.err().is_some() => Err(format!(
                "attn restarted the shared Codex app-server of profile {profile} while this connection waited; connect again"
            )),
            ensured => ensured.map_err(|err| err.to_string()),
        };
        let link = match link {
            Ok(link) => link,
            Err(why) => {
                self.logf(&format!(
                    "terminal {terminal} cannot reach its app-server: {why}"
                ));
                let _ = answer.send(unavailable(&why));
                return;
            }
        };
        let accepted = match create_response_with_body(&request, Full::default) {
            Ok(accepted) => accepted,
            Err(err) => {
                let _ = answer.send(refused(&err.to_string()));
                return;
            }
        };
        let upgrading = hyper::upgrade::on(&mut request);
        if answer.send(accepted).is_err() {
            return;
        }
        if let Some(down) = upgraded(upgrading).await {
            self.carry(view, proxy, &link, down).await;
        }
    }

    async fn carry(
        self: &Arc<Self>,
        view: &Arc<CodexView>,
        connection: &Arc<CodexProxy>,
        link: &Link,
        mut down: WebSocketStream<TokioIo<Upgraded>>,
    ) {
        let up = match dial(&connection.ctx, &link.state.socket).await {
            Ok(up) => up,
            Err(err) => {
                let reason = err.to_string();
                let fits = reason.len() <= CLOSE_REASON_LIMIT;
                let closing = CloseFrame {
                    code: CloseCode::Error,
                    reason: if fits { reason } else { String::new() }.into(),
                };
                let _ = down.close(Some(closing)).await;
                return;
            }
        };
        let prepare = |ctx: &CancelCtx, message: Message| -> BoxFuture<Prepared> {
            let (shared, view, link) = (self.clone(), view.clone(), link.clone());
            let (ctx, connection) = (ctx.clone(), connection.clone());
            Box::pin(async move {
                if message.method == "thread/resume" {
                    connection.mcp_startup.resuming(&link, &message);
                    shared.unarchive_for_resume(&view.profile, &message).await;
                }
                shared.prepare(&ctx, view, message).await
            })
        };
        let forward = |message: &Message| self.forwards_to_view(link, connection, message);
        proxy(&connection.ctx, down, up, prepare, forward).await;
    }

    fn forwards_to_view(
        self: &Arc<Self>,
        link: &Link,
        proxy: &CodexProxy,
        message: &Message,
    ) -> bool {
        if message.method != "mcpServer/startupStatus/updated" {
            return true;
        }
        let Ok(said) = message.params.read_object::<StartupStatus>() else {
            return true;
        };
        let StartupStatus {
            thread,
            name,
            status,
        } = said;
        let startup = proxy.mcp_startup.record(&thread, &name, &status);
        if startup.last_started {
            let (shared, profile) = (self.clone(), link.profile.clone());
            link.state.events.run(&*self.host, async move {
                let holder = shared.holder(&profile, &thread).await;
                shared.check_working_soon(holder.as_str()).await;
            });
        }
        startup.forwards
    }

    pub(in crate::codex) fn mcp_server_starting(&self, conversation: &str) -> bool {
        let known = self.known.lock();
        known.views.values().any(|view| {
            let seen = view.seen.lock();
            let mut proxies = seen.proxies.iter();
            proxies.any(|proxy| proxy.mcp_startup.starting(conversation))
        })
    }

    async fn prepare(
        self: &Arc<Self>,
        connection: &CancelCtx,
        view: Arc<CodexView>,
        mut message: Message,
    ) -> Prepared {
        match &message.method[..] {
            "initialize" => {
                self.learn_tui(&view, &message.params).await;
                return Ok((message, None));
            }
            "config/read" => return Ok((message, answer_trust(&view))),
            "turn/start" => {
                let conversation = self.follow_prompt(&view, &message);
                let client = self.connected_client(&view.profile);
                let (client, profile) = (client.as_deref(), &view.profile);
                self.restore_map(connection, client, profile, &conversation)
                    .await;
                return Ok((message, None));
            }
            "thread/start" | "thread/fork" | "thread/resume" => {}
            _ => return Ok((message, None)),
        }
        let mut params: Params = message.params.read_object()?;
        let ephemeral = params.get("ephemeral").map(Raw::text) == Some("true");
        let why = |err: Error| err.to_string();
        if ephemeral && message.method != "thread/fork" {
            return Ok((message, None));
        }
        if ephemeral {
            let identified = self.identify_side_conversation(connection, &mut params, &view);
            identified.await.map_err(why)?;
            message.params = Raw::of(&params);
            let client = self.connected_client(&view.profile);
            let parent = text(&params, "threadId").unwrap_or_default();
            self.restore_map(connection, client.as_deref(), &view.profile, &parent)
                .await;
            return Ok((message, None));
        }
        let opening = self.open_with_tools(connection, &view, &message.method, &mut params);
        let opening = opening.await.map_err(why)?;
        message.params = Raw::of(&params);
        let shared = self.clone();
        let on_reply: OnReply =
            Box::new(move |reply| Box::pin(async move { shared.take_up(opening, reply).await }));
        Ok((message, Some(on_reply)))
    }

    /// Gives a side conversation attn's tools, as those of its terminal.
    async fn identify_side_conversation(
        &self,
        connection: &CancelCtx,
        params: &mut Params,
        view: &CodexView,
    ) -> Result<(), Error> {
        let mut config = object(params, "config");
        let variable = "shell_environment_policy.set.ATTN_TERMINAL_ID";
        set(&mut config, variable, &view.terminal);
        let (shown, launch_as) = self.launching(view, "thread/fork", params).await;
        let dir = self.conversation_dir(shown.as_str(), params).await;
        let plugins = self.plugin_mcp_settings(connection, &view.profile, &dir);
        for CodexSetting { key, value } in plugins.await? {
            set(&mut config, &key, &value);
        }
        let offered = self.host.terminal_tools(view.terminal.as_str()).await;
        let tools = serve_codex_tools(&mut config, offered);
        self.instruct(
            connection,
            params,
            launch_as.as_str(),
            &tools,
            &view.profile,
            &dir,
        )
        .await?;
        set(params, "config", &config);
        Ok(())
    }

    async fn open_with_tools(
        &self,
        connection: &CancelCtx,
        view: &Arc<CodexView>,
        method: &str,
        params: &mut Params,
    ) -> Result<Opening, Error> {
        let profile = &view.profile;
        let (session, launch_as) = self.launching(view, method, params).await;
        let info = self
            .host
            .sessions()
            .launch_info(session.as_str(), CODEX_ID)
            .await;
        let mut config = object(params, "config");
        let dir = self.conversation_dir(session.as_str(), params).await;
        let tools = self
            .load_config(connection, &mut config, info.context_cap, profile, &dir)
            .await?;
        self.instruct(
            connection,
            params,
            launch_as.as_str(),
            &tools,
            profile,
            &dir,
        )
        .await?;
        if info.attn_remembers {
            set(&mut config, "features.memories", &false);
            set(&mut config, "memories.generate_memories", &false);
        }
        grant_approvals(params, info.approval_route);
        let opened = method != "thread/resume";
        if opened {
            if !dir.is_empty() {
                set(params, "cwd", &dir);
            }
            if !info.awareness_dirs.is_empty() {
                let roots: Vec<&String> = [&dir].into_iter().chain(&info.awareness_dirs).collect();
                set(params, "runtimeWorkspaceRoots", &roots);
            }
        }
        set(params, "config", &config);
        let forked_from = match method {
            "thread/fork" => text(params, "threadId").unwrap_or_default(),
            _ => String::new(),
        };
        Ok(Opening {
            view: view.clone(),
            connection: connection.clone(),
            opened,
            first_of_its_session: opened && self.conversation(session.as_str()).await.is_empty(),
            forked_from,
        })
    }

    /// Takes up the conversation that the server opened, before the terminal's Codex hears of it.
    async fn take_up(
        self: &Arc<Self>,
        opening: Opening,
        mut reply: Message,
    ) -> (Message, Option<Delivered>) {
        let Opening {
            view,
            connection,
            opened,
            first_of_its_session,
            forked_from,
        } = opening;
        let answered = match reply.error.is_missing() {
            true => reply.result.read_object::<Opened>().ok(),
            false => None,
        };
        let mut thread = answered
            .map(|answered| answered.thread)
            .filter(|thread| !thread.id.is_empty());
        let own = thread.as_ref().filter(|thread| thread.parent.is_empty());
        let mut is_opening = false;
        if let Some(OpenedThread { id, .. }) = own {
            if opened {
                is_opening = true;
                self.opening_changed(&view, |opening| opening + 1);
                let written = self.materialize(&connection, &view, id).await;
                if let Err(err) = written
                    && connection.err().is_none()
                {
                    self.logf(&format!(
                        "refused conversation {id}, which could not be written: {err}"
                    ));
                    let message =
                        format!("attn could not write the new conversation to disk: {err}");
                    reply.result = Raw::default();
                    reply.error = Raw::of(&json!({"code": -32603, "message": message}));
                    thread = None;
                }
            } else {
                let holder = self.holder(&view.profile, id).await;
                self.host.sessions().mirror_label(holder.as_str()).await;
            }
        }
        let _replies = view.replies.lock().await;
        let live = connection.err().is_none();
        if let Some(thread) = thread.filter(|_| live) {
            let OpenedThread { id, path, parent } = thread;
            if parent.is_empty() {
                let forked = !forked_from.is_empty() && view.seen.lock().thread == forked_from;
                self.show(&view, &id, opened);
                if !first_of_its_session {
                    let moved = Move {
                        conversation: id,
                        path,
                        server_confirmed: true,
                        forked,
                        ..Move::default()
                    };
                    let from = Reporter::Terminal(view.terminal.clone());
                    self.host.events().moved(&from, moved).await;
                }
            } else {
                self.adopt(&view.profile, &id, &parent);
            }
        }
        let (shared, shown) = (self.clone(), view.clone());
        let delivered: Delivered = Box::new(move || {
            if live {
                shared.started(&shown, &connection);
            }
            if is_opening {
                shared.opening_changed(&shown, |opening| opening - 1);
            }
        });
        (reply, Some(delivered))
    }

    fn opening_changed(self: &Arc<Self>, view: &CodexView, change: impl FnOnce(usize) -> usize) {
        let mut seen = view.seen.lock();
        seen.opening = change(seen.opening);
        drop(seen);
        self.views_changed(&view.profile);
    }

    fn started(self: &Arc<Self>, view: &CodexView, connection: &CancelCtx) {
        let mut seen = view.seen.lock();
        if connection.err().is_some() || seen.started {
            return;
        }
        seen.started = true;
        drop(seen);
        self.views_changed(&view.profile);
    }

    /// The conversation that a prompt goes to. The terminal shows it again when it had opened it and left it unprompted.
    fn follow_prompt(&self, view: &CodexView, message: &Message) -> String {
        let Ok(NamedThread { thread }) = message.params.read_object() else {
            return String::new();
        };
        let returned = {
            let mut seen = view.seen.lock();
            seen.unprompted.remove(&thread) && seen.thread != thread
        };
        if returned {
            self.show(view, &thread, false);
        }
        thread
    }

    fn show(&self, view: &CodexView, conversation: &str, opened: bool) {
        let mut known = self.known.lock();
        known.shown += 1;
        let mut seen = view.seen.lock();
        seen.shown = known.shown;
        seen.thread = conversation.into();
        if opened {
            seen.unprompted.insert(conversation.into());
        }
    }

    /// The terminal that showed the conversation last, of those that show it.
    pub(super) fn terminal_showing(&self, profile: &str, conversation: &str) -> Option<TerminalID> {
        let known = self.known.lock();
        let showing = known.views.values().filter_map(|view| {
            let seen = view.seen.lock();
            (view.profile == profile && seen.thread == conversation)
                .then(|| (seen.shown, view.terminal.clone()))
        });
        showing.max().map(|(_, terminal)| terminal)
    }

    /// The session that a request is for, and the one it launches, which is empty when the session has a conversation.
    async fn launching(
        &self,
        view: &CodexView,
        method: &str,
        params: &Params,
    ) -> (SessionID, SessionID) {
        let sessions = self.host.sessions();
        let shown = sessions.showing(view.terminal.as_str());
        let mut session = shown.unwrap_or_else(|| SessionID::new(view.terminal.as_str()));
        if method != "thread/resume" {
            return match self.conversation(session.as_str()).await.is_empty() {
                true => (session.clone(), session),
                false => (session, SessionID::default()),
            };
        }
        let conversation = text(params, "threadId").unwrap_or_default();
        if !conversation.is_empty() {
            let mut holder = self.holder(&view.profile, &conversation).await;
            if holder.is_empty() {
                holder = sessions
                    .conversation_owner(session.as_str(), &conversation)
                    .await;
            }
            if !holder.is_empty() {
                session = holder;
            }
        }
        (session.clone(), session)
    }

    async fn conversation_dir(&self, session: &str, params: &Params) -> String {
        if let Some(dir) = text(params, "cwd").filter(|dir| !dir.is_empty()) {
            return dir;
        }
        let shown = self.host.sessions().get(session).await;
        shown.map_or_else(String::new, |shown| {
            shown.directory.into_unverified_string()
        })
    }

    pub(in crate::codex) async fn load_config(
        &self,
        ctx: &CancelCtx,
        config: &mut Params,
        context_cap: i64,
        profile: &str,
        dir: &str,
    ) -> Result<Tools, Error> {
        if context_cap > 0 {
            set(config, "model_auto_compact_token_limit", &context_cap);
        }
        for CodexSetting { key, value } in self.plugin_mcp_settings(ctx, profile, dir).await? {
            set(config, &key, &value);
        }
        let subject = format!("{SHARED_CODEX_SERVER_PREFIX}{profile}");
        let offered = self.host.server_tools(&subject).await;
        Ok(serve_codex_tools(config, offered))
    }

    async fn plugin_mcp_settings(
        &self,
        ctx: &CancelCtx,
        profile: &str,
        dir: &str,
    ) -> Result<Vec<CodexSetting>, Error> {
        let mut servers = self.host.plugin_mcp_servers();
        if servers.is_empty() {
            return Ok(Vec::new());
        }
        let own = self.user_config(ctx, profile, dir).await.map_err(|err| {
            format!("read your Codex MCP servers to tell which plugin servers to leave out: {err}")
        })?;
        servers.retain(|server| {
            let taken = own.mcp_servers.contains_key(&server.name);
            if taken {
                self.logf(&format!("plugin MCP server {} left out of a conversation in {dir}, where your Codex config already has a server of that name", quote(&server.name)));
            }
            !taken
        });
        let lookup = user_env_lookup(&*self.host).await;
        Ok(codex_plugin_mcp_servers(&servers, &lookup))
    }

    pub(in crate::codex) async fn user_config(
        &self,
        ctx: &CancelCtx,
        profile: &str,
        dir: &str,
    ) -> Result<UserConfig, Error> {
        let client = self.connected_client(profile);
        let client = client.ok_or("no connection to its app-server")?;
        let mut params = Params::new();
        if !dir.is_empty() {
            set(&mut params, "cwd", dir);
        }
        let read: ConfigRead = ask(ctx, &client, "config/read", &params).await?;
        Ok(read.config)
    }

    /// Has Codex write the new conversation to disk, which it otherwise does at the first prompt.
    async fn materialize(
        &self,
        connection: &CancelCtx,
        view: &CodexView,
        conversation: &str,
    ) -> Result<(), Error> {
        let about = format!(
            "materialize: terminal={} profile={} conversation={conversation} op=thread/inject_items",
            view.terminal, view.profile
        );
        let log = |outcome: &str| self.host.logf(&format!("shared Codex {about} {outcome}"));
        let Some(client) = self.connected_client(&view.profile) else {
            log("outcome=no_connection");
            return Err("no connection to its app-server".into());
        };
        let started = attn_rt::realtime::stopwatch();
        let written = self.write_note(connection, &client, conversation).await;
        let took = round(started.elapsed(), Duration::from_millis(1));
        let limit = duration_string(OPENING_NOTE_LIMIT);
        log(&format!(
            "elapsed={} deadline={limit} outcome={}",
            duration_string(took),
            call_outcome(&written)
        ));
        Ok(written.map_err(|err| match err {
            CallError::Ended(CtxError::DeadlineExceeded) => {
                format!("its app-server did not answer thread/inject_items within {limit}")
            }
            err => err.to_string(),
        })?)
    }

    async fn write_note(
        &self,
        connection: &CancelCtx,
        client: &Client,
        conversation: &str,
    ) -> Result<(), CallError> {
        let (ctx, _limit) = connection.with_timeout(OPENING_NOTE_LIMIT);
        let note = render_text("session", "codex-opened", &[]);
        let written = inject_developer_text(&ctx, client, conversation, &note).await;
        match connection.err() {
            Some(ended) => Err(ended.into()),
            None => written,
        }
    }
}

async fn upgraded(upgrading: OnUpgrade) -> Option<WebSocketStream<TokioIo<Upgraded>>> {
    let connection = TokioIo::new(upgrading.await.ok()?);
    let unlimited = WebSocketConfig::default()
        .max_message_size(None)
        .max_frame_size(None);
    Some(WebSocketStream::from_raw_socket(connection, Role::Server, Some(unlimited)).await)
}

/// Has Codex read that the view's folder is trusted, unless its config says something of the folder.
fn answer_trust(view: &CodexView) -> Option<OnReply> {
    let folder = view.seen.lock().trusted.clone();
    if folder.is_empty() {
        return None;
    }
    Some(Box::new(move |mut reply| {
        if let Some(trusting) = trust_folder(&reply, &folder) {
            reply.result = trusting;
        }
        Box::pin(std::future::ready((reply, None)))
    }))
}

fn trust_folder(reply: &Message, folder: &str) -> Option<Raw> {
    if !reply.error.is_missing() {
        return None;
    }
    let mut result: Params = reply.result.read_object().ok()?;
    let mut config: Params = result.get("config")?.read_object().ok()?;
    if result.get("config")?.text() == "null" {
        return None;
    }
    let mut projects = object(&config, "projects");
    let level = object(&projects, folder);
    if level
        .get("trust_level")
        .is_some_and(|level| level.text() != "null")
    {
        return None;
    }
    set(&mut projects, folder, &json!({"trust_level": "trusted"}));
    set(&mut config, "projects", &projects);
    set(&mut result, "config", &config);
    Some(Raw::of(&result))
}
