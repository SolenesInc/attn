use std::collections::{BTreeMap, HashSet};
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use attn_network::answers::{HttpBody, answer};
use attn_rt::{CancelCtx, ClientQueue, KeyedOrder, Outbox, golang};
use bytes::Bytes;
use hyper::body::Incoming;
use hyper::header::{
    CACHE_CONTROL, CONTENT_TYPE, EXPIRES, HeaderName, HeaderValue, PRAGMA, X_CONTENT_TYPE_OPTIONS,
};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde::Serialize;
use tokio_tungstenite::WebSocketStream;
use tokio_util::sync::CancellationToken;

use crate::daemon::features::WHOLE_MACHINE;
use attnd_macros::methods;
use attnd_state::agents::chat_watch::ChatWatches;
use attnd_state::daemon::websocket::{Identity, Outbound, Stages, WsClient, WsHub};
use attnd_state::garden::push::ClientGarden;
use attnd_state::machines::app_relay::AppRelay;
use attnd_state::monitor::presence::ClientPresence;

const STREAM_QUEUE_SLOTS: usize = 256;

pub const CONTROL_QUEUE_SLOTS: usize = 256;

// client_hello, the command that queues the most, queues 2 control messages (2026-11-29).
pub const COMMAND_CONTROL_BACKLOG: usize = CONTROL_QUEUE_SLOTS / 2;

// How long nhooyr.io/websocket, the library Go uses, waits for the other side's close frame.
pub const CLOSE_HANDSHAKE_WAIT: Duration = Duration::from_secs(5);

pub const DEFAULT_WS_WRITE_TIMEOUT: Duration = Duration::from_secs(10);

pub type Socket = WebSocketStream<TokioIo<hyper::upgrade::Upgraded>>;

/// How a client is connected.
#[derive(Default)]
pub struct Link {
    pub raw: Option<OwnedFd>,
    pub relay: Option<Arc<AppRelay>>,
    pub machine_link: bool,
    pub web_origin: String,
}

#[methods]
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
            told: Mutex::default(),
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

    pub fn presence(&self) -> ClientPresence {
        *self.presence.lock()
    }
}

#[methods]
impl WsHub {
    pub fn client_count(&self) -> usize {
        self.0.lock().clients.len()
    }

    pub fn has_clients(&self) -> bool {
        !self.0.lock().clients.is_empty()
    }

    pub fn clients(&self) -> Vec<Arc<WsClient>> {
        self.snapshot()
    }

    pub fn clients_of(&self, profile: &str) -> Vec<Arc<WsClient>> {
        self.snapshot()
            .into_iter()
            .filter(|client| client.selected_profile() == profile)
            .collect()
    }

    pub fn trusted_clients_of(&self, profile: &str) -> Vec<Arc<WsClient>> {
        self.snapshot()
            .into_iter()
            .filter(|client| client.is_trusted() && client.selected_profile() == profile)
            .collect()
    }

    pub fn clients_of_profiles_or_machine_links(&self, profiles: &[String]) -> Vec<Arc<WsClient>> {
        self.snapshot()
            .into_iter()
            .filter(|client| {
                client.machine_link || {
                    let shown = client.selected_profile();
                    !shown.is_empty() && profiles.iter().any(|profile| profile == &shown)
                }
            })
            .collect()
    }

    pub fn newest_trusted_client_of(
        &self,
        profile: &str,
        matches: impl Fn(&WsClient) -> bool,
    ) -> Option<Arc<WsClient>> {
        self.snapshot()
            .into_iter()
            .filter(|client| {
                client.is_trusted() && client.selected_profile() == profile && matches(client)
            })
            .max_by_key(|client| client.id)
    }

    pub async fn send_each_shown_profile<M, F, Fut>(
        &self,
        mut build: F,
        mut send: impl FnMut(&Arc<WsClient>, &M),
    ) where
        F: FnMut(String) -> Fut,
        Fut: Future<Output = Option<M>>,
    {
        for (profile, clients) in self.grouped_by_shown_profile() {
            if let Some(message) = build(profile.clone()).await {
                for client in &clients {
                    if client.selected_profile() == profile {
                        send(client, &message);
                    }
                }
            }
        }
    }

    pub async fn for_each_shown_profile<F, Fut>(&self, mut visit: F)
    where
        F: FnMut(String, Vec<Arc<WsClient>>) -> Fut,
        Fut: Future<Output = ()>,
    {
        for (profile, clients) in self.grouped_by_shown_profile() {
            visit(profile, clients).await;
        }
    }

    pub fn visit_shown_profiles(&self, mut visit: impl FnMut(&str, &[Arc<WsClient>])) {
        for (profile, clients) in self.grouped_by_shown_profile() {
            visit(&profile, &clients);
        }
    }

    pub fn broadcast_home_wide(&self, mut send: impl FnMut(&Arc<WsClient>)) {
        for client in self.snapshot() {
            send(&client);
        }
    }

    fn snapshot(&self) -> Vec<Arc<WsClient>> {
        self.0.lock().clients.values().cloned().collect()
    }

    fn grouped_by_shown_profile(&self) -> BTreeMap<String, Vec<Arc<WsClient>>> {
        let mut grouped: BTreeMap<String, Vec<Arc<WsClient>>> = BTreeMap::new();
        for client in self.snapshot() {
            grouped
                .entry(client.selected_profile())
                .or_default()
                .push(client);
        }
        grouped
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

pub fn harness_duration(name: &str, fallback: Duration) -> Duration {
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

pub fn origin_allowed(origin: Option<&str>, host: &str) -> bool {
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

pub fn header_of(request: &Request<Incoming>, name: HeaderName) -> Option<String> {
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
pub fn unstored(status: StatusCode, body: impl Into<Bytes>) -> Response<HttpBody> {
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
