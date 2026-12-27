//! Asks a running daemon over its socket, for the commands of this program. It blocks, so nothing in the daemon calls it.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::fmt;
use std::io::{self, Read, Write};
use std::mem;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use attn_adapters::builtinfacts;
use attn_foundation::config;
use attn_harness::harness::terminal_from_env;
use attn_links::selfupdate::restart_marker_text;
use attn_protocol::go_values::{MAX_SOCKET_FRAME_BYTES, REFUSAL_UNCLASSIFIED};
use attn_protocol::{
    CallerSessionMessage, DocSubscribeMessage, DocSubscribeResult, DocumentQuery, DocumentRevision,
    RecordAnalyticsMessage, Response, StageFleetMessage, StageFleetResult, StartUpdateMessage,
    StoredDocument, UpdateRequestMessage, UpdateRequestResult, UpdateRun, UpdateStatus,
    UpdateStatusMessage,
};
use attn_rt::golang::text::os_error;
use attn_rt::{gojson, golang};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::commands::disk;

const RECORD_ANALYTICS_DEADLINE: Duration = Duration::from_secs(2);
const HINT_DIAL_TIMEOUT: Duration = Duration::from_millis(200);
const REPLY_CHUNK_BYTES: usize = 64 << 10;

/// What went wrong, in the words that the user reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientError(String);

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A socket that blocks its thread, for a command. The daemon's threads must not wait.
#[allow(clippy::disallowed_types)]
pub type Conn = std::os::unix::net::UnixStream;

pub type Result<T, E = ClientError> = std::result::Result<T, E>;

fn error<T>(message: impl Into<String>) -> Result<T> {
    Err(ClientError(message.into()))
}

/// Why the daemon refused the last command, for the record of this invocation.
static LAST_REFUSAL: Mutex<Option<String>> = Mutex::new(None);

pub fn last_refusal() -> Option<String> {
    LAST_REFUSAL.lock().unwrap().clone()
}

fn note_reply(reply: &Response) {
    let refusal = reply.refusal.as_ref().map(ToString::to_string);
    *LAST_REFUSAL.lock().unwrap() = match reply.ok {
        true => None,
        false => Some(refusal.unwrap_or_else(|| REFUSAL_UNCLASSIFIED.to_string())),
    };
}

pub struct Client {
    socket_path: String,
    caller_terminal: String,
}

#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    caller_id: Option<Value>,
    #[serde(default)]
    cmd: String,
}

impl Client {
    pub fn new() -> Client {
        Client {
            socket_path: config::socket_path(),
            caller_terminal: terminal_from_env(&builtinfacts::caller_envs())
                .trim()
                .to_string(),
        }
    }

    fn frame(&self, message: &impl Serialize) -> Result<Vec<u8>> {
        let mut frame = golang::json(message).map_err(|err| ClientError(err.to_string()))?;
        let named: Named =
            serde_json::from_str(&frame).map_err(|err| ClientError(err.to_string()))?;
        if !self.caller_terminal.is_empty() && named.caller_id.is_none() {
            let caller =
                golang::json(&self.caller_terminal).map_err(|err| ClientError(err.to_string()))?;
            frame.pop();
            frame.push_str(&format!(",\"caller_id\":{caller}}}"));
        }
        let limit = usize::try_from(MAX_SOCKET_FRAME_BYTES).unwrap_or(usize::MAX);
        if frame.len() > limit {
            return error(format!(
                "{} request: max_socket_frame_bytes={limit}, asked for {} bytes",
                named.cmd,
                frame.len()
            ));
        }
        frame.push('\n');
        Ok(frame.into_bytes())
    }

    fn connect(&self) -> Result<Conn> {
        dial(&self.socket_path, None)
            .map_err(|err| ClientError(explain_connect_error(&self.socket_path, &err)))
    }

    fn send(&self, message: &impl Serialize) -> Result<Response> {
        let frame = self.frame(message)?;
        let mut conn = self.connect()?;
        let written = conn.write_all(&frame);
        let reply = read_object(&mut conn)
            .map_err(|err| match err.raw_os_error() {
                Some(_) => broken(&self.socket_path, "read", &err),
                None => os_error(&err),
            })
            .and_then(|raw| gojson::parse::<Response>(&raw).map_err(|err| err.to_string()));
        let reply = match (reply, written) {
            (Ok(reply), _) => reply,
            (Err(_), Err(unsent)) => {
                return error(format!(
                    "send message: {}",
                    broken(&self.socket_path, "write", &unsent)
                ));
            }
            (Err(err), Ok(())) => return error(format!("receive response: {err}")),
        };
        note_reply(&reply);
        if reply.ok {
            return Ok(reply);
        }
        let mut message = reply.error.unwrap_or_default();
        if let Some(refusal) = reply.command_refusal
            && message.is_empty()
        {
            message = refusal.message;
        }
        error(format!("daemon error: {message}"))
    }

    pub fn record_analytics(
        &self,
        stream: &str,
        name: &str,
        props: BTreeMap<String, Value>,
    ) -> Result<()> {
        let frame = self.frame(&RecordAnalyticsMessage {
            stream: stream.into(),
            name: name.into(),
            props: Some(props),
            ..Default::default()
        })?;
        let mut conn = self.connect()?;
        let limit = Some(RECORD_ANALYTICS_DEADLINE);
        conn.set_write_timeout(limit)
            .and_then(|()| conn.set_read_timeout(limit))
            .and_then(|()| conn.write_all(&frame))
            .and_then(|()| io::copy(&mut conn, &mut io::sink()))
            .map(drop)
            .map_err(|err| ClientError(os_error(&err)))
    }

    /// Empty when the terminal shows no session.
    pub fn caller_session(&self, terminal: &str) -> Result<String> {
        let reply = self.send(&CallerSessionMessage {
            caller_id: Some(terminal.into()),
            ..Default::default()
        })?;
        Ok(reply
            .caller_session_id
            .map(|id| id.to_string())
            .unwrap_or_default())
    }

    pub fn update_status(&self) -> Result<UpdateStatus> {
        self.update_status_message(&UpdateStatusMessage::default())
    }

    pub fn update_status_of(&self, run: &str) -> Result<UpdateStatus> {
        self.update_status_message(&UpdateStatusMessage {
            run_id: Some(run.into()),
            ..Default::default()
        })
    }

    fn update_status_message(&self, message: &UpdateStatusMessage) -> Result<UpdateStatus> {
        let status = self.send(message)?.update_status;
        status.ok_or_else(|| ClientError("daemon returned no update status".into()))
    }

    pub fn stage_fleet(&self, message: &StageFleetMessage) -> Result<StageFleetResult> {
        let result = self.send(message)?.stage_fleet_result;
        result.ok_or_else(|| ClientError("daemon returned no stage_fleet result".into()))
    }

    pub fn start_staged_update(&self, staged_dir: &str, without: &[String]) -> Result<UpdateRun> {
        let reply = self.send(&StartUpdateMessage {
            staged_dir: Some(staged_dir.into()),
            without_outposts: Some(without.to_vec()).filter(|without| !without.is_empty()),
            ..Default::default()
        })?;
        reply
            .update_run
            .ok_or_else(|| ClientError("daemon returned no update run".into()))
    }

    pub fn request_update(
        &self,
        caller: &str,
        profile: &str,
        reason: &str,
    ) -> Result<UpdateRequestResult> {
        let named = |value: &str| Some(value.to_string()).filter(|value| !value.is_empty());
        let reply = self.send(&UpdateRequestMessage {
            profile_id: named(profile),
            reason: named(reason),
            caller_session_id: named(caller),
            ..Default::default()
        })?;
        reply
            .update_request_result
            .ok_or_else(|| ClientError("daemon returned no update request result".into()))
    }

    /// Hands each window of a live query to `on_window` until that answers false or the subscription ends. `held` is what the
    /// caller has already.
    pub fn doc_subscribe(
        &self,
        query: &DocumentQuery,
        held: &[StoredDocument],
        mut on_window: impl FnMut(DocWindow) -> bool,
    ) -> Result<(), SubscribeError> {
        let mut conn = self.connect()?;
        let have = held.iter().map(|doc| DocumentRevision {
            id: doc.id.clone(),
            rev: doc.rev,
        });
        let frame = self.frame(&DocSubscribeMessage {
            query: query.clone(),
            have: Some(have.collect()).filter(|have: &Vec<_>| !have.is_empty()),
            ..Default::default()
        });
        let sent = frame.and_then(|frame| {
            conn.write_all(&frame)
                .map_err(|err| ClientError(broken(&self.socket_path, "write", &err)))
        });
        sent.map_err(|err| ClientError(format!("send subscribe: {err}")))?;

        let held = held.iter().map(|doc| (doc.id.clone(), doc.clone()));
        let mut cache: HashMap<String, StoredDocument> = held.collect();
        let mut replies = Replies::new(conn);
        loop {
            let Some(reply) = replies.next() else {
                return Err(SubscribeError::Ended(DocSubscriptionEnded {
                    message: "the daemon closed the connection".into(),
                    lost: true,
                    ..Default::default()
                }));
            };
            note_reply(&reply);
            if !reply.ok {
                return Err(SubscribeError::Ended(DocSubscriptionEnded {
                    code: reply.error_code.unwrap_or_default(),
                    message: reply.error.unwrap_or_default(),
                    lost: false,
                }));
            }
            let Some(delivery) = reply.doc_subscribe_result else {
                continue;
            };
            let window = apply_doc_delivery(&mut cache, delivery).map_err(SubscribeError::Ended)?;
            if !on_window(window) {
                return Ok(());
            }
        }
    }
}

#[derive(Debug)]
pub struct DocWindow {
    pub delivery: i64,
    pub as_of_seq: i64,
    pub documents: Vec<StoredDocument>,
    /// The ids of the documents whose bodies this delivery brought.
    pub changed: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocSubscriptionEnded {
    pub code: String,
    pub message: String,
    /// The connection went, and the daemon said nothing about the subscription.
    pub lost: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubscribeError {
    NotStarted(ClientError),
    Ended(DocSubscriptionEnded),
}

impl From<ClientError> for SubscribeError {
    fn from(err: ClientError) -> SubscribeError {
        SubscribeError::NotStarted(err)
    }
}

impl fmt::Display for SubscribeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SubscribeError::NotStarted(err) => err.fmt(f),
            SubscribeError::Ended(ended) if ended.code.is_empty() => {
                write!(f, "document subscription ended: {}", ended.message)
            }
            SubscribeError::Ended(ended) => write!(
                f,
                "document subscription ended ({}): {}",
                ended.code, ended.message
            ),
        }
    }
}

fn apply_doc_delivery(
    cache: &mut HashMap<String, StoredDocument>,
    delivery: DocSubscribeResult,
) -> Result<DocWindow, DocSubscriptionEnded> {
    let changed = delivery.upsert.iter().map(|doc| doc.id.clone()).collect();
    let mut known = mem::take(cache);
    known.extend(delivery.upsert.into_iter().map(|doc| (doc.id.clone(), doc)));
    let mut documents = Vec::with_capacity(delivery.order.len());
    for id in &delivery.order {
        let Some(doc) = known.get(id) else {
            return Err(DocSubscriptionEnded {
                message: format!(
                    "delivery {} ordered {} without sending its body, and it is not held; resubscribe without a resume token",
                    delivery.delivery,
                    golang::quote(id)
                ),
                ..Default::default()
            });
        };
        documents.push(doc.clone());
        cache.insert(id.clone(), doc.clone());
    }
    Ok(DocWindow {
        delivery: delivery.delivery,
        as_of_seq: delivery.as_of_seq,
        documents,
        changed,
    })
}

/// Connects without waiting for a listener whose queue is full, as Go does. A blocking connect would wait for as long as a
/// stopped daemon stays stopped.
pub fn dial(path: &str, limit: Option<Duration>) -> io::Result<Conn> {
    let mut address: libc::sockaddr_un = unsafe { mem::zeroed() };
    let name = path.as_bytes();
    if name.len() >= address.sun_path.len() || name.contains(&0) {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    address.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (to, from) in address.sun_path.iter_mut().zip(name) {
        *to = *from as libc::c_char;
    }
    let raw = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(raw) };
    if unsafe { libc::fcntl(raw, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let conn = Conn::from(socket);
    conn.set_nonblocking(true)?;
    let connected = unsafe {
        libc::connect(
            raw,
            (&raw const address).cast(),
            mem::size_of::<libc::sockaddr_un>() as libc::socklen_t,
        )
    };
    if connected != 0 {
        let err = io::Error::last_os_error();
        match err.raw_os_error() {
            Some(libc::EINPROGRESS | libc::EINTR) => finish_connect(&conn, limit)?,
            _ => return Err(err),
        }
    }
    conn.set_nonblocking(false)?;
    Ok(conn)
}

fn finish_connect(conn: &Conn, limit: Option<Duration>) -> io::Result<()> {
    let mut poll = libc::pollfd {
        fd: conn.as_raw_fd(),
        events: libc::POLLOUT,
        revents: 0,
    };
    let wait = limit.map_or(-1, |limit| limit.as_millis() as libc::c_int);
    match unsafe { libc::poll(&raw mut poll, 1, wait) } {
        0 => Err(io::ErrorKind::TimedOut.into()),
        1 => conn.take_error()?.map_or(Ok(()), Err),
        _ => Err(io::Error::last_os_error()),
    }
}

/// Go's net.OpError. Linux names a socket without a path "@", and macOS leaves it empty.
pub fn broken(path: &str, op: &str, err: &io::Error) -> String {
    let unnamed = if cfg!(target_os = "linux") { "@" } else { "" };
    format!("{op} unix {unnamed}->{path}: {op}: {}", os_error(err))
}

fn explain_connect_error(path: &str, err: &io::Error) -> String {
    let instance = config::instance_label();
    let shown = config::collapse_home(path);
    let cause = format!("dial unix {path}: connect: {}", os_error(err));
    if err.raw_os_error() == Some(libc::EPERM) {
        return format!(
            "the sandbox blocks attn's socket at {shown} (instance={instance}): {cause}\n  run this command with escalated permissions; in Codex, allow its prefix in ~/.codex/rules/default.rules for future runs"
        );
    }
    let base = format!("connect to daemon at {shown} (instance={instance}): {cause}");
    #[expect(
        clippy::disallowed_methods,
        reason = "a command is a process of its own, without the daemon's clock"
    )]
    let restarting = disk(|fs| restart_marker_text(fs, &config::data_dir(), SystemTime::now()));
    match restarting.or_else(cross_instance_hint) {
        Some(more) => format!("{base}\n  {more}"),
        None => base,
    }
}

fn cross_instance_hint() -> Option<String> {
    let (other, daemon, switch) = match config::instance().as_str() {
        "" => ("dev", "a dev daemon", "dev"),
        _ => ("", "the default daemon", "--unset"),
    };
    let socket = config::socket_path_for_instance(other);
    socket_live(&socket, HINT_DIAL_TIMEOUT).then(|| {
        format!(
            "hint: {daemon} is listening at {} — run `eval \"$(attn instance-env {switch})\"` to switch this shell",
            config::collapse_home(&socket)
        )
    })
}

pub fn socket_live(path: &str, limit: Duration) -> bool {
    let exists = disk(|fs| {
        fs.metadata(Path::new(OsStr::from_bytes(path.as_bytes())))
            .is_ok()
    });
    !path.trim().is_empty() && exists && dial(path, Some(limit)).is_ok()
}

/// Finds where a JSON object or list ends.
#[derive(Default)]
struct JsonValueEnd {
    depth: i64,
    started: bool,
    in_string: bool,
    escaped: bool,
}

impl JsonValueEnd {
    fn scan(&mut self, data: &[u8]) -> Option<usize> {
        for (at, byte) in data.iter().enumerate() {
            match byte {
                _ if self.escaped => self.escaped = false,
                b'\\' if self.in_string => self.escaped = true,
                b'"' => self.in_string = !self.in_string,
                _ if self.in_string => {}
                b'{' | b'[' => {
                    self.started = true;
                    self.depth += 1;
                }
                b'}' | b']' => {
                    self.depth -= 1;
                    if self.started && self.depth == 0 {
                        return Some(at + 1);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

/// The first JSON object of a stream, read until it is whole and not until the writer closes. An error says EOF as Go's
/// does.
pub fn read_object(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut reply = Vec::new();
    let mut chunk = vec![0; REPLY_CHUNK_BYTES];
    let mut end = JsonValueEnd::default();
    loop {
        let read = match from.read(&mut chunk) {
            Ok(0) if reply.trim_ascii().is_empty() => return Err(io::Error::other("EOF")),
            Ok(0) => return Err(io::Error::other("unexpected EOF")),
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        match end.scan(&chunk[..read]) {
            Some(at) => {
                reply.extend_from_slice(&chunk[..at]);
                return Ok(reply);
            }
            None => reply.extend_from_slice(&chunk[..read]),
        }
    }
}

/// The replies of a connection that carries many.
struct Replies {
    conn: Conn,
    unread: Vec<u8>,
}

impl Replies {
    fn new(conn: Conn) -> Replies {
        Replies {
            conn,
            unread: Vec::new(),
        }
    }
}

impl Iterator for Replies {
    type Item = Response;

    /// None once the connection has ended, or carries something that is no reply.
    fn next(&mut self) -> Option<Response> {
        let mut chunk = vec![0; REPLY_CHUNK_BYTES];
        let mut end = JsonValueEnd::default();
        let mut scanned = 0;
        loop {
            if let Some(at) = end.scan(&self.unread[scanned..]) {
                let reply: Vec<u8> = self.unread.drain(..scanned + at).collect();
                return gojson::parse(&reply).ok();
            }
            scanned = self.unread.len();
            match self.conn.read(&mut chunk) {
                Ok(0) => return None,
                Ok(read) => self.unread.extend_from_slice(&chunk[..read]),
                Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }
}
