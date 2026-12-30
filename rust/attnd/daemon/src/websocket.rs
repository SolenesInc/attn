use std::collections::HashSet;
use std::fmt::Write;
use std::net::SocketAddr;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use attn_foundation::{buildinfo, config};
use attn_harness::headless;
use attn_machine::{daemonctl, machine_ws};
use attn_network::answers::{HttpBody, answer, serve_answers};
use attn_rt::golang::quote;
use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, Offer, Outbox, clock, files, golang, pausepoint};
use bytes::Bytes;
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt, StreamExt};
use hyper::body::Incoming;
use hyper::header::{HOST, ORIGIN};
use hyper::{Request, Response, StatusCode};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::error::ProtocolError;
use tokio_tungstenite::tungstenite::protocol::frame::Frame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Error as SocketError, Message};
use tokio_util::sync::CancellationToken;

use crate::prelude::*;
use attnd_base::daemon::websocket::{
    CLOSE_HANDSHAKE_WAIT, COMMAND_CONTROL_BACKLOG, CONTROL_QUEUE_SLOTS, Link, Reached, Socket,
    fresh_json, harness_duration, header_of, normalize_ws_host, unstored, ws_write_timeout,
};
use attnd_base::machines::awaited::home_name;
use attnd_base::modules::artifacts::artifact_host;
use attnd_base::pausepoints;
use attnd_base::repositories::github_polling::off_reason;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::{Identity, Outbound, Stages, WsClient, WsHub};

const RECEIVE_QUEUE: usize = 256;

const SLOW_CLIENT_CLOSE_REASON: &str = "client too slow";

const DEFAULT_WEB_SOCKET_READ_BYTES: usize = 8 << 20;

const MAX_TRUSTED_APP_WEB_SOCKET_READ_BYTES: usize = 32 << 20;

const PTY_OUTPUT_SEND_WAIT: Duration = Duration::from_secs(1);

const EVICTION_CLOSE_GRACE: Duration = Duration::from_secs(1);

const DEFAULT_WS_PING_INTERVAL: Duration = Duration::from_secs(30);

const DEFAULT_WS_PING_TIMEOUT: Duration = Duration::from_secs(10);

// A request from a Mac app through its relaying daemon makes a round trip in at most 503 ms
// when healthy (seed s-mbmrx0); a command held twice that is one the person sees hang.
const HELD_COMMAND_TRIPWIRE: Duration = Duration::from_secs(1);

// Not measured: a failing accept, such as one out of file descriptors, waits this long before the next.
pub const ACCEPT_RETRY: Duration = Duration::from_millis(50);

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

#[methods]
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

#[methods]
impl WsClient {
    fn read_limit(&self) -> usize {
        let identity = self.identity.lock();
        if identity.trusted {
            MAX_TRUSTED_APP_WEB_SOCKET_READ_BYTES
        } else {
            DEFAULT_WEB_SOCKET_READ_BYTES
        }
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

#[methods]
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
}

fn is_unrebindable_host(host: &str) -> bool {
    let host = normalize_ws_host(host);
    host == "localhost" || host.ends_with(".localhost") || host.parse::<std::net::IpAddr>().is_ok()
}

/// Binds the address, or takes the listener for it that a test harness hands over in the file descriptor `inherited`.
#[expect(
    clippy::disallowed_types,
    reason = "takes an inherited std TcpListener before handing it to tokio"
)]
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

#[methods]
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
            let serving = serve_answers(conn, |mut request| {
                let (d, reached) = (d.clone(), reached.clone());
                request.extensions_mut().insert(peer);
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
        let sessions = self
            .store
            .across_profiles("health endpoint counts open sessions across all profiles")
            .sessions("")
            .await
            .len();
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
