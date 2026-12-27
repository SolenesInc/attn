use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::net::SocketAddr;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use attn_foundation::{buildinfo, config};
use attn_harness::headless;
use attn_machine::daemonctl;
use attn_machine::machine_ws;
use attn_network::answers::serve_answers;
use attn_rt::golang::quote;
use attn_rt::golang::text::os_error;
use attn_rt::{
    CancelCtx, CancelGuard, ClientQueue, KeyedOrder, Offer, Outbox, clock, files, golang,
    pausepoint,
};
use attn_store::ArrangementCursor;
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hyper::body::Incoming;
use hyper::header::{
    CACHE_CONTROL, CONNECTION, CONTENT_TYPE, EXPIRES, HOST, HeaderName, HeaderValue, ORIGIN,
    PRAGMA, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, UPGRADE, X_CONTENT_TYPE_OPTIONS,
};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};
use tokio_util::sync::CancellationToken;

use super::{Daemon, WHOLE_MACHINE};
use crate::agents::ChatWatches;
use crate::desktops_files::DocumentTile;
use crate::garden::ClientGarden;
use crate::machines::app_relay::AppRelay;
use crate::machines::awaited::home_name;
use crate::modules::artifact_host;
use crate::monitor::presence::ClientPresence;
use crate::pausepoints;
use crate::repositories::github_polling::off_reason;
use crate::terminals::TerminalStream;
pub use attn_network::answers::{HttpBody, answer};

const STREAM_QUEUE_SLOTS: usize = 256;
const CONTROL_QUEUE_SLOTS: usize = 256;
// client_hello, the command that queues the most, queues 2 control messages (2026-11-29).
const COMMAND_CONTROL_BACKLOG: usize = CONTROL_QUEUE_SLOTS / 2;
const RECEIVE_QUEUE: usize = 256;
const SLOW_CLIENT_CLOSE_REASON: &str = "client too slow";
const DEFAULT_WEB_SOCKET_READ_BYTES: usize = 8 << 20;
const MAX_TRUSTED_APP_WEB_SOCKET_READ_BYTES: usize = 32 << 20;
const PTY_OUTPUT_SEND_WAIT: Duration = Duration::from_secs(1);
const EVICTION_CLOSE_GRACE: Duration = Duration::from_secs(1);
// How long nhooyr.io/websocket, the library Go uses, waits for the other side's close frame.
pub const CLOSE_HANDSHAKE_WAIT: Duration = Duration::from_secs(5);
pub const DEFAULT_WS_WRITE_TIMEOUT: Duration = Duration::from_secs(10);
const DEFAULT_WS_PING_INTERVAL: Duration = Duration::from_secs(30);
const DEFAULT_WS_PING_TIMEOUT: Duration = Duration::from_secs(10);
// A request from a Mac app through its relaying daemon makes a round trip in at most 503 ms
// when healthy (seed s-mbmrx0); a command held twice that is one the person sees hang.
const HELD_COMMAND_TRIPWIRE: Duration = Duration::from_secs(1);
// Not measured: a failing accept, such as one out of file descriptors, waits this long before the next.
pub const ACCEPT_RETRY: Duration = Duration::from_millis(50);

pub type Socket = WebSocketStream<TokioIo<hyper::upgrade::Upgraded>>;

pub enum Outbound {
    Text(String),
    Binary(Vec<u8>),
}

pub struct Identity {
    pub said_hello: bool,
    pub kind: String,
    pub capabilities: HashSet<String>,
    pub trusted: bool,
    /// The process of the app, or 0.
    pub pid: i32,
    pub profile_id: String,
    profile_ctx: CancelCtx,
    profile_cancel: Option<CancelGuard>,
    left: bool,
}

#[derive(Default)]
pub struct Arrangements {
    pub held: usize,
    pub missed: bool,
    pub print: [u8; 32],
    pub cursor: ArrangementCursor,
    /// The tiles whose documents the client gets.
    pub shown: Vec<DocumentTile>,
}

/// The ping that waits for its answer. A pong answers it only by carrying its payload back.
#[derive(Default)]
struct AwaitedPong(Mutex<Option<(Bytes, oneshot::Sender<()>)>>);

impl AwaitedPong {
    fn await_answer(&self, ping: &Bytes) -> oneshot::Receiver<()> {
        let (answer, answered) = oneshot::channel();
        *self.0.lock() = Some((ping.clone(), answer));
        answered
    }

    fn ponged(&self, payload: &Bytes) {
        if let Some((_, answer)) = self.0.lock().take_if(|(ping, _)| ping == payload) {
            let _ = answer.send(());
        }
    }
}

pub struct WsClient {
    pub id: u64,
    pub queue: ClientQueue<Outbound>,
    close_status: Mutex<Option<(CloseCode, String)>>,
    hang_up: CancellationToken,
    aborted: CancellationToken,
    pub written: CancellationToken,
    writing: AtomicBool,
    stopped_sending: AtomicBool,
    raw: Mutex<Option<OwnedFd>>,
    /// None for an app of this machine.
    pub relay: Option<Arc<AppRelay>>,
    /// Whether the app came for this machine itself, not for a profile of its home.
    pub machine_link: bool,
    /// The page that opened the connection, or empty for an app of its own.
    pub web_origin: String,
    pub identity: Mutex<Identity>,
    pub attached: Mutex<HashMap<String, Arc<TerminalStream>>>,
    pub terminal_order: KeyedOrder<String>,
    pub chats: ChatWatches,
    pub arrangements: Mutex<Arrangements>,
    pub presence: Mutex<ClientPresence>,
    /// Cancelled once nothing more is read from the client.
    pub gone: CancellationToken,
    pub garden: ClientGarden,
    pub stages: Stages,
}

/// The parts of the command that runs, with the end of each, for the log of one that took long.
#[derive(Default)]
pub struct Stages(Mutex<Vec<(&'static str, Instant)>>);

impl Stages {
    #[expect(clippy::disallowed_methods, reason = "it times a command, for the log")]
    pub fn finish(&self, name: &'static str) {
        self.0.lock().push((name, Instant::now()));
    }

    fn begin(&self) {
        self.0.lock().clear();
    }

    /// How long each part took, for a command that began then.
    fn told(&self, mut began: Instant) -> String {
        let mut told = String::new();
        for (name, end) in self.0.lock().drain(..) {
            let _ = write!(told, " {name}={}ms", (end - began).as_millis());
            began = end;
        }
        told
    }
}

/// How a client is connected.
#[derive(Default)]
struct Link {
    raw: Option<OwnedFd>,
    relay: Option<Arc<AppRelay>>,
    machine_link: bool,
    web_origin: String,
}

impl WsClient {
    fn new(link: Link, identity: Identity) -> (Arc<WsClient>, Outbox<Outbound>) {
        let (queue, outbox) = ClientQueue::new(
            STREAM_QUEUE_SLOTS,
            CONTROL_QUEUE_SLOTS,
            COMMAND_CONTROL_BACKLOG,
        );
        let client = WsClient {
            id: next_client_id(),
            queue,
            close_status: Mutex::default(),
            hang_up: CancellationToken::new(),
            aborted: CancellationToken::new(),
            written: CancellationToken::new(),
            writing: AtomicBool::new(false),
            stopped_sending: AtomicBool::new(false),
            raw: Mutex::new(link.raw),
            relay: link.relay,
            machine_link: link.machine_link,
            web_origin: link.web_origin,
            identity: Mutex::new(identity),
            attached: Mutex::default(),
            terminal_order: KeyedOrder::default(),
            arrangements: Mutex::default(),
            presence: Mutex::default(),
            chats: ChatWatches::default(),
            gone: CancellationToken::new(),
            garden: ClientGarden::default(),
            stages: Stages::default(),
        };
        (Arc::new(client), outbox)
    }

    /// A client for a person who acts through something other than an app. Nothing but the answers to its own commands
    /// reaches it, and what it began runs on when it is dropped.
    pub fn standing_in(
        within: &CancelCtx,
        kind: &str,
        profile: &str,
    ) -> (Arc<WsClient>, Outbox<Outbound>) {
        let identity = Identity {
            said_hello: true,
            kind: kind.into(),
            capabilities: HashSet::new(),
            trusted: false,
            pid: 0,
            profile_id: profile.into(),
            profile_ctx: within.clone(),
            profile_cancel: None,
            left: false,
        };
        WsClient::new(Link::default(), identity)
    }

    /// Whether this is the app itself, which may open what lies outside the Notebook.
    pub fn is_trusted(&self) -> bool {
        self.identity.lock().trusted
    }

    pub fn has_capability(&self, name: &str) -> bool {
        self.identity.lock().capabilities.contains(name)
    }

    pub fn selected_profile(&self) -> String {
        self.identity.lock().profile_id.clone()
    }

    /// The profile whose snapshots the client gets, or `WHOLE_MACHINE`.
    pub fn snapshot_scope(&self) -> String {
        match self.machine_link {
            true => WHOLE_MACHINE.into(),
            false => self.selected_profile(),
        }
    }

    fn read_limit(&self) -> usize {
        let identity = self.identity.lock();
        if identity.trusted {
            MAX_TRUSTED_APP_WEB_SOCKET_READ_BYTES
        } else {
            DEFAULT_WEB_SOCKET_READ_BYTES
        }
    }

    pub fn presence(&self) -> ClientPresence {
        *self.presence.lock()
    }

    pub fn close_send_channel_with_status(&self, code: CloseCode, reason: &str) -> bool {
        self.close_status
            .lock()
            .get_or_insert_with(|| (code, reason.to_string()));
        self.queue.close()
    }

    fn close_status(&self) -> (CloseCode, String) {
        self.close_status
            .lock()
            .clone()
            .unwrap_or((CloseCode::Normal, String::new()))
    }

    /// A profile that the client is moved to after this has ended already.
    pub fn cancel_profile_context(&self) {
        let cancel = {
            let mut identity = self.identity.lock();
            identity.left = true;
            identity.profile_cancel.take()
        };
        drop(cancel);
    }

    /// The profile and the context its commands run in, read together so that neither is another profile's.
    pub fn profile_scope(&self) -> (String, CancelCtx) {
        let identity = self.identity.lock();
        (identity.profile_id.clone(), identity.profile_ctx.clone())
    }

    /// Go's selectProfile: a client that leaves its profile ends what runs in the old one. Says whether it left.
    pub fn select_profile(&self, within: &CancelCtx, selected: String) -> bool {
        let ended = {
            let mut identity = self.identity.lock();
            let left = identity.profile_id != selected;
            identity.profile_id = selected;
            if !left {
                return false;
            }
            let (ctx, cancel) = within.with_cancel();
            identity.profile_ctx = ctx;
            match identity.left {
                true => Some(cancel),
                false => identity.profile_cancel.replace(cancel),
            }
        };
        drop(ended);
        true
    }

    /// The close frame for a client that stopped sending without one of its own. It may still read, and tungstenite
    /// writes nothing more after such an end, so the frame goes into the socket itself.
    async fn say_goodbye_after_half_close(&self, goodbye: CloseFrame) -> std::io::Result<()> {
        let raw = self.raw.lock().as_ref().map(OwnedFd::try_clone);
        let Some(socket) = raw.transpose()? else {
            return Ok(());
        };
        let mut frame = Vec::new();
        Frame::close(Some(goodbye))
            .format(&mut frame)
            .map_err(std::io::Error::other)?;
        let mut socket = TcpStream::from_std(socket.into())?;
        socket.write_all(&frame).await
    }

    /// Resets the connection: with no linger the kernel drops what the client never read, and the two halves, which
    /// wait on the token, let the socket go.
    fn abort_transport(&self) {
        if let Some(raw) = self.raw.lock().take() {
            let linger = libc::linger {
                l_onoff: 1,
                l_linger: 0,
            };
            unsafe {
                libc::setsockopt(
                    raw.as_raw_fd(),
                    libc::SOL_SOCKET,
                    libc::SO_LINGER,
                    (&raw const linger).cast(),
                    std::mem::size_of::<libc::linger>() as libc::socklen_t,
                );
            }
        }
        self.aborted.cancel();
    }

    fn owed(&self) -> usize {
        self.queue.len() + usize::from(self.writing.load(Ordering::Relaxed))
    }
}

#[derive(Default)]
struct Hub {
    clients: HashMap<u64, Arc<WsClient>>,
    connections: HashMap<u64, Arc<WsClient>>,
}

#[derive(Default)]
pub struct WsHub(Mutex<Hub>);

impl WsHub {
    fn track(&self, client: &Arc<WsClient>) {
        self.0.lock().connections.insert(client.id, client.clone());
    }

    /// False for a client whose connection has ended.
    pub fn add(&self, client: &Arc<WsClient>) -> bool {
        let mut hub = self.0.lock();
        let connected = hub.connections.contains_key(&client.id);
        if connected {
            hub.clients.insert(client.id, client.clone());
        }
        connected
    }

    fn forget(&self, client: &WsClient) {
        self.0.lock().clients.remove(&client.id);
    }

    fn remove(&self, client: &WsClient) {
        let mut hub = self.0.lock();
        hub.connections.remove(&client.id);
        hub.clients.remove(&client.id);
        client.close_send_channel_with_status(CloseCode::Normal, "");
    }

    pub fn client_count(&self) -> usize {
        self.0.lock().clients.len()
    }

    pub fn has_clients(&self) -> bool {
        !self.0.lock().clients.is_empty()
    }

    pub fn clients(&self) -> Vec<Arc<WsClient>> {
        self.0.lock().clients.values().cloned().collect()
    }

    pub fn newest_client_matching(
        &self,
        matches: impl Fn(&WsClient) -> bool,
    ) -> Option<Arc<WsClient>> {
        let hub = self.0.lock();
        let matching = hub.clients.values().filter(|client| matches(client));
        matching.max_by_key(|client| client.id).cloned()
    }

    pub fn client(&self, id: u64) -> Option<Arc<WsClient>> {
        self.0.lock().connections.get(&id).cloned()
    }
}

/// The id of a new client, an app's window or a phone.
pub fn next_client_id() -> u64 {
    static CLIENTS: AtomicU64 = AtomicU64::new(1);
    CLIENTS.fetch_add(1, Ordering::Relaxed)
}

/// How long a caller may take to accept a message.
pub fn ws_write_timeout() -> Duration {
    harness_duration("ATTN_HARNESS_WS_WRITE_TIMEOUT", DEFAULT_WS_WRITE_TIMEOUT)
}

fn harness_duration(name: &str, fallback: Duration) -> Duration {
    if std::env::var("ATTN_HARNESS_DATA_DIR")
        .unwrap_or_default()
        .is_empty()
    {
        return fallback;
    }
    std::env::var(name)
        .ok()
        .and_then(|raw| golang::parse_duration(&raw))
        .filter(|wait| !wait.is_zero())
        .unwrap_or(fallback)
}

pub fn normalize_ws_host(value: &str) -> String {
    let host = value.trim().to_ascii_lowercase();
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or_default().to_string();
    }
    match host.rsplit_once(':') {
        Some((name, _)) if !name.contains(':') => name.to_string(),
        _ => host,
    }
}

fn is_unrebindable_host(host: &str) -> bool {
    let host = normalize_ws_host(host);
    host == "localhost" || host.ends_with(".localhost") || host.parse::<std::net::IpAddr>().is_ok()
}

fn origin_allowed(origin: Option<&str>, host: &str) -> bool {
    let Some(origin) = origin else { return true };
    let named = origin
        .split_once("://")
        .map_or("", |(_, rest)| rest.split('/').next().unwrap_or_default());
    named.eq_ignore_ascii_case(host)
        || matches!(normalize_ws_host(named).as_str(), "localhost" | "127.0.0.1")
}

/// How a request came in.
#[derive(Clone)]
pub struct Reached {
    pub peer: String,
    pub raw: Arc<Option<OwnedFd>>,
    /// None for a connection to this machine.
    pub relay: Option<Arc<AppRelay>>,
}

fn header_of(request: &Request<Incoming>, name: HeaderName) -> Option<String> {
    let value = request.headers().get(name)?.to_str().ok()?;
    Some(value.into())
}

/// An answer in JSON that nobody may keep.
pub fn fresh_json(body: &impl Serialize) -> Response<HttpBody> {
    let body = match golang::json(body) {
        Ok(body) => body,
        Err(err) => return answer(StatusCode::INTERNAL_SERVER_ERROR, err.to_string()),
    };
    let mut response = unstored(StatusCode::OK, format!("{body}\n"));
    let json = HeaderValue::from_static("application/json");
    response.headers_mut().insert(CONTENT_TYPE, json);
    response
}

/// Go's http.Error.
pub fn http_error(status: StatusCode, why: &str) -> Response<HttpBody> {
    let mut refused = answer(status, format!("{why}\n"));
    let headers = refused.headers_mut();
    headers.insert(
        CONTENT_TYPE,
        HeaderValue::from_static("text/plain; charset=utf-8"),
    );
    headers.insert(X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    refused
}

/// An answer that no cache may keep.
fn unstored(status: StatusCode, body: impl Into<Bytes>) -> Response<HttpBody> {
    let mut response = answer(status, body);
    for (name, value) in [
        (CACHE_CONTROL, "no-store, max-age=0"),
        (PRAGMA, "no-cache"),
        (EXPIRES, "0"),
    ] {
        let value = HeaderValue::from_static(value);
        response.headers_mut().insert(name, value);
    }
    response
}

/// Binds the address, or takes the listener for it that a test harness hands over in the file descriptor `inherited`.
#[allow(clippy::disallowed_types)]
pub async fn listener(address: &str, inherited: &str) -> Result<TcpListener, String> {
    if inherited.is_empty() {
        return TcpListener::bind(address)
            .await
            .map_err(|err| format!("listen tcp {address}: bind: {}", os_error(&err)));
    }
    let fd: Option<i32> = inherited.parse().ok().filter(|fd| *fd >= 3);
    let fd = fd.ok_or_else(|| format!("invalid inherited listener {inherited:?}"))?;
    daemonctl::close_on_exec(fd);
    let listener = unsafe { std::net::TcpListener::from_raw_fd(fd) };
    let failed = |err: std::io::Error| format!("inherited listener: {err}");
    listener.set_nonblocking(true).map_err(failed)?;
    let bound = listener.local_addr().map_err(failed)?.to_string();
    if bound != address {
        return Err(format!(
            "the inherited listener is on {bound}, want {address}"
        ));
    }
    TcpListener::from_std(listener).map_err(failed)
}

/// Bound before the socket appears: the app finds a daemon by this port and the CLI by the socket, and a daemon that had
/// only one of them would split the two.
pub async fn bind(port: &str, inherited: &str) -> Result<TcpListener, String> {
    let address = format!("{}:{port}", config::ws_bind_address());
    match listener(&address, inherited).await {
        Ok(listener) => Ok(listener),
        Err(err) => Err(bind_error(&address, port, &err).await),
    }
}

async fn bind_error(address: &str, port: &str, err: &str) -> String {
    let taken = port.to_string();
    let holders =
        files::run(move |fs| config::instances_holding_ws_port(fs, &taken, &config::instance()));
    let holders = holders.await;
    let refused = format!(
        "refusing to start: cannot bind the WebSocket address {address} for instance {}: {err}.",
        quote(&config::instance_label())
    );
    if holders.is_empty() {
        return format!(
            "{refused} No other attn instance on this machine uses that port, so the usual owner is a daemon for the same instance running somewhere else — notably on a VM whose listener OrbStack forwards onto host localhost while the host port is free. Starting anyway would leave this daemon split-brained: the app routes by WebSocket port and would attach to the foreign listener, the CLI routes by the unix socket and would talk to this process, and every command sent from the app would silently miss these sessions. Free {address} (stop whatever holds it, including a forwarding VM) or run this daemon under another instance with ATTN_INSTANCE"
        );
    }
    format!(
        "{refused} Port {port} is also used by attn instance: {}. Each instance keeps its port in ws-port in its data dir. Run `attn instance claim-port --instance <name>` for whichever of this instance or those has no ws-port yet, then reinstall its app. Or stop the other instance",
        holders.join(", ")
    )
}

#[expect(
    clippy::disallowed_methods,
    reason = "it paces retries of a socket that refuses to accept"
)]
pub fn serve(d: &Arc<Daemon>, listener: TcpListener) {
    if let Ok(address) = listener.local_addr() {
        d.logf(&format!("WebSocket server starting on ws://{address}/ws"));
    }
    let serving = d.clone();
    d.life.go("serveHTTP", async move {
        loop {
            let accepted = tokio::select! {
                biased;
                () = serving.life.done().cancelled() => return,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((conn, peer)) => serving.serve_connection(conn, peer),
                Err(err) => {
                    serving.logf(&format!("HTTP accept error: {err}"));
                    tokio::time::sleep(ACCEPT_RETRY).await;
                }
            }
        }
    });
}

impl Daemon {
    fn serve_connection(self: &Arc<Self>, conn: TcpStream, peer: SocketAddr) {
        let _ = conn.set_nodelay(true);
        let reached = Reached {
            peer: peer.to_string(),
            raw: Arc::new(conn.as_fd().try_clone_to_owned().ok()),
            relay: None,
        };
        let d = self.clone();
        self.life.go("serveConnection", async move {
            let serving = serve_answers(conn, |request| {
                let (d, reached) = (d.clone(), reached.clone());
                async move { d.serve_http(request, reached).await }
            });
            tokio::select! {
                biased;
                () = d.life.done().cancelled() => {}
                () = serving => {}
            }
        });
    }

    async fn health(&self) -> Response<HttpBody> {
        let sessions = self.store.sessions("").await.len();
        let paths = files::run(|fs| {
            [config::data_dir(), config::socket_path()]
                .map(|path| (config::canonical_runtime_path(fs, &path), path))
        });
        let [data_dir, socket_path] = paths.await;
        let routing_path_error = (data_dir.0.is_err() || socket_path.0.is_err()).then(|| {
            let said = |found: &Result<String, _>| match found {
                Ok(_) => "<nil>".to_string(),
                Err(err) => format!("{err}"),
            };
            format!(
                "data_dir: {}; socket_path: {}",
                said(&data_dir.0),
                said(&socket_path.0)
            )
        });
        let mut health = json!({
            "status": if self.has_started() { "ok" } else { "starting" },
            "version": buildinfo::get().version,
            "protocol": attn_protocol::PROTOCOL_VERSION,
            "source_fingerprint": buildinfo::get().source_fingerprint,
            "build_time": buildinfo::get().build_time,
            "git_commit": buildinfo::get().git_commit,
            "daemon_instance_id": self.daemon_instance_id,
            "machine_id": self.store.machine_id(),
            "relays": self.dials_home(),
            "sessions": sessions,
            "prs": self.store.prs("").await.len(),
            "github_available": !self.repositories.github.clients.hosts().is_empty(),
            "github_polling_off": off_reason().unwrap_or_default(),
            "headless_tasks": headless::describe(),
            "ws_clients": self.hub.client_count(),
            "instance": config::instance_label(),
            "data_dir": data_dir.0.unwrap_or(data_dir.1),
            "socket_path": socket_path.0.unwrap_or(socket_path.1),
            "port": self.ws_port,
        });
        if let Some(error) = routing_path_error {
            health["routing_path_error"] = json!(error);
        }
        if self.dials_home() {
            health["home"] = json!(home_name(&self.enrollment_status()));
        }
        fresh_json(&health)
    }

    async fn serve_http(
        self: &Arc<Self>,
        request: Request<Incoming>,
        reached: Reached,
    ) -> Response<HttpBody> {
        let host = header_of(&request, HOST).unwrap_or_default();
        if !is_unrebindable_host(&host) {
            self.logf(&format!(
                "HTTP request refused: Host {host:?} is neither a localhost name nor an IP address"
            ));
            let refusal = format!(
                "Host {host:?} refused: attn answers only requests addressed to localhost or an IP address, such as 127.0.0.1:{}\n",
                self.ws_port
            );
            return answer(StatusCode::FORBIDDEN, refusal);
        }
        if let Some(named) = artifact_host(&host) {
            return self.answer_artifact_host(request, named).await;
        }
        match request.uri().path() {
            "/health" => self.health().await,
            "/favicon.ico" => unstored(StatusCode::NO_CONTENT, ""),
            path @ ("/ws" | machine_ws::PATH) => {
                let machine_link = path == machine_ws::PATH;
                if !machine_link && self.dials_home() {
                    return self.relay_app_to_home(request).await;
                }
                self.serve_websocket(request, reached, machine_link).await
            }
            _ => match self.features.answer_http(self, request).await {
                Some(response) => response,
                None => answer(StatusCode::NOT_FOUND, "404 page not found\n"),
            },
        }
    }

    /// Takes the request for a WebSocket. The second is the socket once the answer is on the wire.
    pub fn accept_websocket(
        &self,
        request: &mut Request<Incoming>,
        limits: WebSocketConfig,
    ) -> Result<
        (
            Response<HttpBody>,
            impl Future<Output = Option<Socket>> + Send + use<>,
        ),
        Response<HttpBody>,
    > {
        let Some(key) = header_of(request, SEC_WEBSOCKET_KEY) else {
            return Err(answer(
                StatusCode::UPGRADE_REQUIRED,
                "WebSocket protocol violation: Connection header does not contain Upgrade\n",
            ));
        };
        let host = header_of(request, HOST).unwrap_or_default();
        let origin = header_of(request, ORIGIN);
        if !origin_allowed(origin.as_deref(), &host) {
            self.logf(&format!("WebSocket accept error: request Origin {origin:?} is not authorized for Host {host:?}"));
            return Err(answer(
                StatusCode::FORBIDDEN,
                "request Origin is not authorized\n",
            ));
        }
        let mut response = answer(StatusCode::SWITCHING_PROTOCOLS, "");
        let headers = response.headers_mut();
        headers.insert(CONNECTION, HeaderValue::from_static("Upgrade"));
        headers.insert(UPGRADE, HeaderValue::from_static("websocket"));
        if let Ok(accept) = HeaderValue::from_str(&derive_accept_key(key.as_bytes())) {
            headers.insert(SEC_WEBSOCKET_ACCEPT, accept);
        }
        let upgrading = hyper::upgrade::on(request);
        let accepted = async move {
            let upgraded = TokioIo::new(upgrading.await.ok()?);
            Some(WebSocketStream::from_raw_socket(upgraded, Role::Server, Some(limits)).await)
        };
        Ok((response, accepted))
    }

    /// Serves an app here, one of this machine's or one that an outpost relays.
    pub async fn serve_websocket(
        self: &Arc<Self>,
        mut request: Request<Incoming>,
        reached: Reached,
        machine_link: bool,
    ) -> Response<HttpBody> {
        let limits = WebSocketConfig::default()
            .max_message_size(Some(MAX_TRUSTED_APP_WEB_SOCKET_READ_BYTES))
            .max_frame_size(Some(MAX_TRUSTED_APP_WEB_SOCKET_READ_BYTES));
        let (response, accepted) = match self.accept_websocket(&mut request, limits) {
            Ok(accepted) => accepted,
            Err(refusal) => return refusal,
        };
        let origin = header_of(&request, ORIGIN).unwrap_or_default();
        let (d, dropped) = (self.clone(), clock::app_dropped(&reached.peer));
        let relay = reached.relay.clone();
        if let Some(relay) = &relay {
            relay.upgrade();
        }
        self.life.go("handleWS", async move {
            if let Some(socket) = accepted.await {
                d.handle_ws(socket, reached, machine_link, origin).await;
            }
            d.clock.receipt(&dropped);
            if let Some(relay) = relay {
                relay.end();
            }
        });
        response
    }

    async fn handle_ws(
        self: &Arc<Self>,
        socket: Socket,
        reached: Reached,
        machine_link: bool,
        web_origin: String,
    ) {
        let Reached { raw, relay, .. } = reached;
        let own = raw.as_ref().as_ref();
        let own = own.and_then(|raw| raw.try_clone().ok());
        drop(raw);
        let (profile_ctx, profile_cancel) = self.life.ctx().with_cancel();
        let identity = Identity {
            said_hello: false,
            kind: String::new(),
            capabilities: HashSet::new(),
            trusted: false,
            pid: 0,
            profile_id: String::new(),
            profile_ctx,
            profile_cancel: Some(profile_cancel),
            left: false,
        };
        let link = Link {
            raw: own,
            relay,
            machine_link,
            web_origin,
        };
        let (client, outbox) = WsClient::new(link, identity);
        self.hub.track(&client);
        self.logf("WebSocket connection accepted, awaiting client_hello");
        let (sink, stream) = socket.split();
        let (pings, pinging) = mpsc::channel(1);
        let ponged = AwaitedPong::default();
        let gone = &client.gone;
        let (received, receiving) = mpsc::channel(RECEIVE_QUEUE);
        tokio::join!(
            self.ws_write_pump(&client, sink, outbox, pinging, gone),
            self.ws_ping_loop(&client, pings, &ponged, gone),
            async {
                self.ws_msg_pump(&client, receiving).await;
                self.client_left(&client).await;
            },
            self.ws_read_pump(&client, stream, received, &ponged),
        );
    }

    /// Owns the half of the socket that writes. Go lets any goroutine write, ping and close; here they ask this task.
    #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
    async fn ws_write_pump(
        &self,
        client: &WsClient,
        mut sink: SplitSink<Socket, Message>,
        mut outbox: Outbox<Outbound>,
        mut pinging: mpsc::Receiver<Bytes>,
        gone: &CancellationToken,
    ) {
        let write_timeout = ws_write_timeout();
        let mut stalled = false;
        let mut broken = false;
        loop {
            let message = tokio::select! {
                biased;
                () = client.aborted.cancelled() => break,
                () = client.hang_up.cancelled() => break,
                Some(ping) = pinging.recv() => Message::Ping(ping),
                message = outbox.recv() => match message {
                    Some(Outbound::Text(text)) => Message::Text(text.into()),
                    Some(Outbound::Binary(data)) => Message::Binary(data.into()),
                    None => break,
                },
            };
            client.writing.store(true, Ordering::Relaxed);
            let sent = tokio::select! {
                biased;
                () = client.aborted.cancelled() => None,
                sent = tokio::time::timeout(write_timeout, sink.send(message)) => Some(sent),
            };
            client.writing.store(false, Ordering::Relaxed);
            match sent {
                Some(Ok(Ok(()))) => {}
                Some(Err(_)) => {
                    self.logf(&format!(
                        "WebSocket client took longer than {} to accept a message, giving up on it",
                        golang::duration_string(write_timeout)
                    ));
                    stalled = true;
                    break;
                }
                Some(Ok(Err(SocketError::AlreadyClosed))) => {
                    gone.cancelled().await;
                    broken = !client.stopped_sending.load(Ordering::Relaxed);
                    break;
                }
                Some(Ok(Err(_))) | None => {
                    broken = true;
                    break;
                }
            }
        }
        client.queue.close();
        drop(outbox);
        client.written.cancel();
        if !stalled && !broken && !client.aborted.is_cancelled() {
            let (code, reason) = client.close_status();
            let frame = CloseFrame {
                code,
                reason: reason.into(),
            };
            let goodbye = async {
                if client.stopped_sending.load(Ordering::Relaxed) {
                    let _ = client.say_goodbye_after_half_close(frame).await;
                } else {
                    let _ = sink.send(Message::Close(Some(frame))).await;
                }
                gone.cancelled().await;
            };
            tokio::select! {
                biased;
                () = client.aborted.cancelled() => {}
                () = goodbye => {}
                () = tokio::time::sleep(CLOSE_HANDSHAKE_WAIT) => {}
            }
        }
        if !gone.is_cancelled() {
            client.abort_transport();
        }
        client.raw.lock().take();
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
    async fn ws_ping_loop(
        &self,
        client: &Arc<WsClient>,
        pings: mpsc::Sender<Bytes>,
        ponged: &AwaitedPong,
        gone: &CancellationToken,
    ) {
        let interval = harness_duration("ATTN_HARNESS_WS_PING_INTERVAL", DEFAULT_WS_PING_INTERVAL);
        let ping_timeout =
            harness_duration("ATTN_HARNESS_WS_PING_TIMEOUT", DEFAULT_WS_PING_TIMEOUT);
        let mut ticker = tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        for sent in 1u64.. {
            tokio::select! {
                biased;
                () = gone.cancelled() => return,
                () = client.written.cancelled() => return,
                _ = ticker.tick() => {}
            }
            let ping = Bytes::from(sent.to_string());
            let answered = ponged.await_answer(&ping);
            let round_trip = async { pings.send(ping).await.is_ok() && answered.await.is_ok() };
            let answered = tokio::select! {
                biased;
                () = gone.cancelled() => return,
                answered = tokio::time::timeout(ping_timeout, round_trip) => answered == Ok(true),
            };
            if !answered {
                self.logf("WebSocket ping failed: the client did not answer in time");
                if client.owed() > 0 {
                    self.logf(&format!(
                        "WebSocket client stopped answering with {} messages still owed to it",
                        client.owed()
                    ));
                }
                self.hang_up(client, CloseCode::Away, "ping timeout");
                return;
            }
        }
    }

    #[expect(clippy::disallowed_methods, reason = "it limits a socket")]
    pub fn hang_up(&self, client: &Arc<WsClient>, code: CloseCode, reason: &str) {
        client.close_send_channel_with_status(code, reason);
        client.hang_up.cancel();
        let client = client.clone();
        self.transports.go("hangUp", async move {
            tokio::select! {
                () = client.aborted.cancelled() => {}
                () = tokio::time::sleep(EVICTION_CLOSE_GRACE) => client.abort_transport(),
            }
        });
    }

    async fn ws_read_pump(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        mut stream: SplitStream<Socket>,
        received: mpsc::Sender<String>,
        ponged: &AwaitedPong,
    ) {
        loop {
            let read = tokio::select! {
                biased;
                () = client.aborted.cancelled() => None,
                read = stream.next() => read,
            };
            let data = match read {
                Some(Ok(Message::Text(text))) => Bytes::from(text),
                Some(Ok(Message::Binary(data))) => data,
                Some(Ok(Message::Pong(payload))) => {
                    ponged.ponged(&payload);
                    continue;
                }
                Some(Ok(_)) => continue,
                Some(Err(err)) => {
                    if matches!(
                        err,
                        SocketError::Protocol(ProtocolError::ResetWithoutClosingHandshake)
                    ) {
                        client.stopped_sending.store(true, Ordering::Relaxed);
                    }
                    self.logf(&format!("WebSocket read error: {err}"));
                    break;
                }
                None => break,
            };
            if data.len() > client.read_limit() {
                self.logf(&format!(
                    "WebSocket read error: read limited at {} bytes",
                    client.read_limit()
                ));
                self.hang_up(
                    client,
                    CloseCode::Size,
                    &format!("read limited at {} bytes", client.read_limit()),
                );
                break;
            }
            let handed = tokio::select! {
                biased;
                () = client.aborted.cancelled() => false,
                sent = received.send(golang::tolerant_text(&data).into_owned()) => sent.is_ok(),
            };
            if !handed {
                break;
            }
        }
        client.gone.cancel();
    }

    async fn client_left(self: &Arc<Self>, client: &Arc<WsClient>) {
        client.cancel_profile_context();
        self.recovery
            .lock()
            .waiting
            .retain(|waiting| waiting.id != client.id);
        self.features.tell_client_gone(self, client).await;
        self.release_pty_sizes(client.id).await;
        self.hub.remove(client);
        self.nudge_desktop_tile_content();
        self.logf(&format!(
            "WebSocket client disconnected ({} remaining)",
            self.hub.client_count()
        ));
    }

    #[expect(clippy::disallowed_methods, reason = "it times a command, for the log")]
    async fn ws_msg_pump(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        mut receiving: mpsc::Receiver<String>,
    ) {
        while let Some(data) = receiving.recv().await {
            let refused = client.queue.closed() && !client.identity.lock().said_hello;
            if refused {
                continue;
            }
            let arrived = Instant::now();
            if client.queue.control_queued() > COMMAND_CONTROL_BACKLOG {
                pausepoint::at(pausepoints::CLIENT_COMMAND_AWAITS_ROOM).await;
                client.queue.await_control_room(&client.written).await;
            }
            let started = Instant::now();
            client.stages.begin();
            let cmd = self
                .features
                .commands
                .receive_app(self, client, &data)
                .await;
            let (waited, ran) = (started - arrived, started.elapsed());
            if waited >= HELD_COMMAND_TRIPWIRE || ran >= HELD_COMMAND_TRIPWIRE {
                let stages = client.stages.told(started);
                self.logf(&format!(
                    "WebSocket command {cmd} held: waited {} ms for room among the client's answers ({} of {CONTROL_QUEUE_SLOTS} unsent), ran {} ms, {} commands queued behind it{stages}",
                    waited.as_millis(), client.queue.control_queued(), ran.as_millis(), receiving.len()
                ));
            }
        }
        self.logf("WebSocket message pump exited");
    }

    pub fn send_outbound(&self, client: &Arc<WsClient>, message: Outbound) -> bool {
        match client.queue.offer(message) {
            Offer::Queued => true,
            Offer::Closed => false,
            Offer::Full => {
                self.logf(&format!(
                    "WebSocket client stopped draining its {} queued messages, disconnecting",
                    client.queue.len()
                ));
                if client
                    .close_send_channel_with_status(CloseCode::Policy, SLOW_CLIENT_CLOSE_REASON)
                {
                    self.hang_up(client, CloseCode::Policy, SLOW_CLIENT_CLOSE_REASON);
                }
                self.hub.forget(client);
                false
            }
        }
    }

    pub async fn send_stream(&self, client: &WsClient, message: Outbound) -> bool {
        client
            .queue
            .send_stream(message, PTY_OUTPUT_SEND_WAIT)
            .await
    }

    pub fn send_to_client(&self, client: &Arc<WsClient>, message: &impl Serialize) -> bool {
        match serde_json::to_string(message) {
            Ok(text) => self.send_outbound(client, Outbound::Text(text)),
            Err(err) => {
                self.logf(&format!("encoding a message for the app: {err}"));
                false
            }
        }
    }

    pub fn send_command_error(&self, client: &Arc<WsClient>, cmd: &str, error: &str) {
        self.send_to_client(
            client,
            &json!({"event": "command_error", "cmd": cmd, "success": false, "error": error}),
        );
    }

    /// Tells of a session of the profile. An outpost's clients hear of every session, and every client of one that a check
    /// of a home's move holds.
    pub fn publish_session_message(&self, profile_id: &str, session: &str, message: &Value) {
        let everyone =
            self.enrollment_status().is_outpost() || self.terminals.has_move_check_session(session);
        let text = message.to_string();
        #[expect(
            clippy::disallowed_methods,
            reason = "it is the send that keeps to the profile of the session"
        )]
        let clients = self.hub.clients();
        for client in clients {
            let shows = !profile_id.is_empty() && client.selected_profile() == profile_id;
            if everyone || client.machine_link || shows {
                self.send_outbound(&client, Outbound::Text(text.clone()));
            }
        }
    }

    pub fn publish_to_profile(&self, profile_id: &str, message: &Value) {
        if profile_id.is_empty() {
            return;
        }
        let text = message.to_string();
        #[expect(
            clippy::disallowed_methods,
            reason = "it is the send that keeps to one profile"
        )]
        let clients = self.hub.clients();
        for client in clients {
            if !client.machine_link && client.selected_profile() == profile_id {
                self.send_outbound(&client, Outbound::Text(text.clone()));
            }
        }
    }

    /// `publish_to_profile`, for attn's own app alone.
    pub fn publish_to_app(&self, profile_id: &str, message: &Value) {
        let text = message.to_string();
        #[expect(
            clippy::disallowed_methods,
            reason = "it is the send that keeps to one profile"
        )]
        let clients = self.hub.clients();
        for client in clients {
            let trusted = client.identity.lock().trusted;
            if trusted && client.selected_profile() == profile_id {
                self.send_outbound(&client, Outbound::Text(text.clone()));
            }
        }
    }

    /// Answers a command that carries a request id, and says whether it did.
    pub fn answer_command(
        &self,
        client: &Arc<WsClient>,
        request_id: Option<&str>,
        outcome: Result<(), &str>,
    ) -> bool {
        let Some(request_id) = request_id.filter(|id| !id.is_empty()) else {
            return false;
        };
        let mut answer = json!({"event": "command_outcome", "request_id": request_id, "outcome": if outcome.is_ok() { "ok" } else { "refused" }});
        if let Err(reason) = outcome {
            answer["reason"] = json!(reason);
        }
        self.send_to_client(client, &answer);
        true
    }
}
