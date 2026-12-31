use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::thread::JoinHandle;

use attn_client::Pulse;

use crate::courier::{Owners, rows_frame};
use attn_protocol::go_values::IMAGE_FILE_TYPES;
use attn_protocol::{
    Harness, HarnessAdapter, HarnessCatalogMessage, HarnessOptions, HarnessProvider,
    InitialStateMessage, PROTOCOL_VERSION,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

pub const CLIENT_TOKEN: &str = "wire-client-token";
pub const INSTANCE: &str = "wire";
pub const HOME_MACHINE_ID: &str = "home-machine";

/// A command the app sent, as the daemon read it off the socket.
pub type Request = Value;

type Handler = Box<dyn Fn(&Request) -> Vec<Value> + Send>;
type Pages = Box<dyn Fn(&Request) -> Value + Send>;

/// What a scripted daemon answers to one request of an `answer_in_turn` command.
pub enum Answer {
    Reply(Value),
    Hold,
    /// The page a `chat_rows` read answers, sent as the daemon sends it.
    Rows(Value),
}

pub trait IntoReplies {
    fn into_replies(self) -> Vec<Value>;
}

impl IntoReplies for () {
    fn into_replies(self) -> Vec<Value> {
        Vec::new()
    }
}

impl IntoReplies for Value {
    fn into_replies(self) -> Vec<Value> {
        vec![self]
    }
}

impl IntoReplies for Option<Value> {
    fn into_replies(self) -> Vec<Value> {
        self.into_iter().collect()
    }
}

impl IntoReplies for Vec<Value> {
    fn into_replies(self) -> Vec<Value> {
        self
    }
}

/// Any protocol message as the JSON the daemon sends.
pub fn message(message: impl serde::Serialize) -> Value {
    serde_json::to_value(message).expect("a protocol message serializes")
}

const PUSHED: &str = "$pushed";

/// An event a handler sends beside its reply, which answers no request.
pub fn push(event: impl serde::Serialize) -> Value {
    let mut event = message(event);
    event[PUSHED] = Value::Bool(true);
    event
}

/// What the daemon has exchanged with the app on its newest connection, numbered from 1 in
/// the order the app opened them. `queued` counts messages as the script hands them over,
/// the hang-up, and the pong answering each ping; `received` counts commands once the script
/// has answered them, and pings. `cut` says the connection was cut, so nothing the app sends
/// on it arrives.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Traffic {
    pub connection: usize,
    pub queued: u64,
    pub received: u64,
    pub cut: bool,
}

enum Out {
    Text(String),
    Binary(Vec<u8>),
    HangUp,
    Cut(std::sync::mpsc::Sender<()>),
}

struct Connection {
    id: usize,
    out: mpsc::UnboundedSender<Out>,
    greeted: bool,
}

struct Script {
    initial_state: InitialStateMessage,
    harnesses: Option<Vec<Harness>>,
    instance: String,
    machine_id: String,
    home: Option<String>,
    client_token: String,
    refusing: bool,
    stopped: bool,
    start_fails: Option<attn_client::StartFailure>,
    handlers: HashMap<String, Handler>,
    pages: HashMap<String, Pages>,
    in_turn: HashMap<String, VecDeque<Answer>>,
    /// The daemon `/ws/machine` reaches: the app's machine's own, beside this one that relays the
    /// app to a home elsewhere.
    machine_daemon: Option<SocketAddr>,
    artifacts: HashMap<String, Artifact>,
}

/// An artifact the daemon serves: its name, its latest version, whether its agent withdrew it,
/// what it says of who receives comments on it, and the `/events` streams open on it.
#[derive(Default)]
struct Artifact {
    name: String,
    version: u32,
    withdrawn: bool,
    receiver: Option<String>,
    streams: Vec<mpsc::UnboundedSender<Option<String>>>,
}

/// Who receives comments on an artifact, as the daemon's `receiver` event names them, or why
/// nobody does.
pub enum ArtifactReceiver<'a> {
    To(&'a str),
    Nobody(&'a str),
}

const NOBODY_RECEIVES: &str = r#"{"none":"the session that published it has ended"}"#;

impl Artifact {
    /// Sends `event` on every open stream, or ends them on `None`.
    fn tell(&mut self, event: Option<String>) {
        self.streams
            .retain(|stream| stream.send(event.clone()).is_ok());
    }
}

#[derive(Default)]
struct Log {
    requests: Vec<(usize, Request)>,
    traffic: Traffic,
    attempts: usize,
    downloads: usize,
    starts: usize,
    connections: Vec<Connection>,
    opened: usize,
    pings: usize,
    violations: Vec<String>,
}

type Rewrite = Arc<dyn Fn(&mut Value) + Send + Sync>;

struct Shared {
    script: Mutex<Script>,
    couriers: Mutex<Owners>,
    log: Mutex<Log>,
    pulse: Pulse,
    rewrite: Mutex<Option<Rewrite>>,
    files: Arc<Mutex<Vec<ServedFile>>>,
    app_host: Arc<Mutex<String>>,
}

/// The `migration-failure.json` a daemon leaves when a data migration fails at start.
pub enum Marker<'a> {
    Text(&'a str),
    Unreadable,
}

/// The daemon side of a wire test: a WebSocket server on a loopback port that answers the
/// app from a script the test writes. Also serves `/health`, as the real daemon does.
pub struct Daemon {
    shared: Arc<Shared>,
    data_dir: tempfile::TempDir,
    address: SocketAddr,
    stop: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl Daemon {
    /// A daemon that answers the handshake and attaches every terminal with an empty screen at
    /// the size the app last asked for, until a test scripts `attach_session` itself.
    pub fn scripted() -> Daemon {
        Daemon::beating(Pulse::default())
    }

    /// The daemon of the machine the app runs on, beside `home`, the daemon on the app's port,
    /// which relays the app to its home and passes `/ws/machine` here once `serving_machine`
    /// says so.
    /// It beats `home`'s pulse, which the world waits on.
    pub fn of_this_machine(home: &Daemon) -> Daemon {
        Daemon::beating(home.pulse())
    }

    fn beating(pulse: Pulse) -> Daemon {
        crate::machine::settle();
        let shared = Arc::new(Shared {
            couriers: Mutex::default(),
            script: Mutex::new(Script {
                initial_state: InitialStateMessage::new(),
                harnesses: Some(built_in_harnesses()),
                instance: INSTANCE.into(),
                machine_id: String::new(),
                home: None,
                client_token: CLIENT_TOKEN.into(),
                refusing: false,
                stopped: false,
                start_fails: None,
                handlers: HashMap::new(),
                pages: HashMap::new(),
                in_turn: HashMap::new(),
                machine_daemon: None,
                artifacts: HashMap::new(),
            }),
            log: Mutex::new(Log::default()),
            pulse,
            rewrite: Mutex::new(None),
            files: Arc::default(),
            app_host: Arc::default(),
        });
        let listener = std::net::TcpListener::bind("127.0.0.1:0")
            .expect("a loopback port for the scripted daemon");
        listener
            .set_nonblocking(true)
            .expect("a non-blocking listener");
        let address = listener
            .local_addr()
            .expect("the scripted daemon's address");
        let (stop, stopped) = watch::channel(false);
        let serving = shared.clone();
        let thread = std::thread::Builder::new()
            .name("scripted-daemon".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("the daemon's runtime");
                runtime.block_on(serve(serving, listener, stopped));
            })
            .expect("the daemon's thread");
        let daemon = Daemon {
            shared,
            data_dir: tempfile::tempdir().expect("a data folder for the scripted daemon"),
            address,
            stop,
            thread: Some(thread),
        };
        let sizes: Arc<Mutex<HashMap<String, (Value, Value)>>> = Arc::default();
        let resized = sizes.clone();
        daemon.on_file_open(|_| Ok(Vec::new()));
        daemon.on("pty_resize", move |request| {
            let id = request["id"].as_str().unwrap_or_default().to_owned();
            let size = (request["cols"].clone(), request["rows"].clone());
            resized.lock().unwrap().insert(id.clone(), size.clone());
            json!({"event": "pty_resized", "id": id, "cols": size.0, "rows": size.1})
        });
        daemon.on("attach_session", move |request| {
            let size = sizes
                .lock()
                .unwrap()
                .get(request["id"].as_str().unwrap_or_default())
                .cloned()
                .unwrap_or((json!(80), json!(24)));
            json!({
                "event": "attach_result", "id": request["id"], "success": true, "running": true,
                "cols": size.0, "rows": size.1,
            })
        });
        daemon
    }

    /// What `client_hello` answers with. A `protocol_version` left out is this build's.
    pub fn state(self, initial_state: InitialStateMessage) -> Daemon {
        self.answer_hello_with(initial_state);
        self
    }

    /// What `client_hello` answers with from now on, as a daemon that restarted with another
    /// state answers the next connection.
    pub fn answer_hello_with(&self, initial_state: InitialStateMessage) {
        self.shared.script.lock().unwrap().initial_state = initial_state;
    }

    /// Adds `settings` to what `client_hello` answers with from now on, as a daemon that kept
    /// them answers the next connection.
    pub fn keep_settings(&self, settings: BTreeMap<String, String>) {
        let mut script = self.shared.script.lock().unwrap();
        let kept = script.initial_state.settings.get_or_insert_default();
        kept.extend(settings);
    }

    /// The harness catalog pushed right after `initial_state` on `client_hello`.
    pub fn harnesses(self, harnesses: Vec<Harness>) -> Daemon {
        self.set_harnesses(harnesses);
        self
    }

    /// Replaces the harness catalog pushed on future `client_hello`s.
    pub fn set_harnesses(&self, harnesses: Vec<Harness>) {
        self.shared.script.lock().unwrap().harnesses = Some(harnesses);
    }

    /// Omits the automatic `harness_catalog` push after `initial_state`, for tests checking the
    /// window before the catalog arrives.
    pub fn without_harness_catalog(self) -> Daemon {
        self.shared.script.lock().unwrap().harnesses = None;
        self
    }

    /// Passes every message this daemon sends through `rewrite` first, as a daemon whose data
    /// differs, such as one whose names are all long, would send it.
    pub fn rewriting(self, rewrite: impl Fn(&mut Value) + Send + Sync + 'static) -> Daemon {
        *self.shared.rewrite.lock().unwrap() = Some(Arc::new(rewrite));
        self
    }

    /// Passes `/ws/machine` to `machine`, the app's machine's own daemon, as a daemon that
    /// relays the app to a home elsewhere (`relaying_to`) does.
    pub fn serving_machine(self, machine: &Daemon) -> Daemon {
        self.shared.script.lock().unwrap().machine_daemon = Some(machine.address());
        self
    }

    /// The instance `/health` reports. The world's app belongs to `INSTANCE`.
    pub fn instance(self, instance: &str) -> Daemon {
        instance.clone_into(&mut self.shared.script.lock().unwrap().instance);
        self
    }

    /// Says on `/health` that the app's machine is the outpost `machine_id`, which dials the
    /// home named `home` and relays the app to it, as a machine that joined a home does.
    pub fn relaying_to(self, machine_id: &str, home: &str) -> Daemon {
        self.starts_relaying_to(machine_id, home);
        self
    }

    /// As `relaying_to`, from the app's next connection on: the app's machine joined a home
    /// while the app ran.
    pub fn starts_relaying_to(&self, machine_id: &str, home: &str) {
        let mut script = self.shared.script.lock().unwrap();
        machine_id.clone_into(&mut script.machine_id);
        script.home = Some(home.into());
        machine_id.clone_into(&mut self.shared.app_host.lock().unwrap());
    }

    /// The token this daemon minted. The world's app presents `CLIENT_TOKEN`.
    pub fn client_token(self, token: &str) -> Daemon {
        token.clone_into(&mut self.shared.script.lock().unwrap().client_token);
        self
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    pub fn pulse(&self) -> Pulse {
        self.shared.pulse.clone()
    }

    /// Answers each `cmd` the app sends. The replies get the request's `request_id`, except a
    /// [`push`].
    pub fn on<R: IntoReplies>(
        &self,
        cmd: &str,
        reply: impl Fn(&Request) -> R + Send + 'static,
    ) -> &Daemon {
        self.shared.script.lock().unwrap().handlers.insert(
            cmd.into(),
            Box::new(move |request| reply(request).into_replies()),
        );
        self
    }

    /// Opens the files the app asks for by address, as `file_open` does: `file` gives the bytes at
    /// an address, which the app then reads with the ticket it was answered, or refuses with why.
    /// A file brought to the machine that has it keeps its path, and one brought to another lands
    /// in `/brought`. Until a test scripts this, every address opens an empty file.
    pub fn on_file_open(
        &self,
        file: impl Fn(&Value) -> Result<Vec<u8>, String> + Send + 'static,
    ) -> &Daemon {
        let (files, app_host) = (self.shared.files.clone(), self.shared.app_host.clone());
        let file = Arc::new(Mutex::new(file));
        let brought = file.clone();
        self.on("file_open", move |request| {
            let read = file.lock().unwrap()(&request["address"]);
            match read {
                Ok(bytes) => {
                    let place = place_of(&request["address"]);
                    let here = host_of(&place) == *app_host.lock().unwrap();
                    let mut files = files.lock().unwrap();
                    let text = std::str::from_utf8(&bytes).is_ok() && !bytes.contains(&0);
                    let (media_type, size) = (media_type_of(&request["address"]), bytes.len());
                    files.push(ServedFile {
                        media_type: media_type.clone(),
                        bytes,
                    });
                    json!({
                        "event": "file_open_result", "success": true,
                        "file": {
                            "ticket": format!("ticket-{}", files.len() - 1),
                            "name": name_of(&place),
                            "media_type": media_type, "version": "1",
                            "bytes": size, "text": text,
                            "path_here": here.then(|| place["path"].clone()),
                            "place": place,
                        },
                    })
                }
                Err(why) => json!({"event": "file_open_result", "success": false, "error": why}),
            }
        })
        .on("file_bring", move |request| {
            let place = place_of(&request["address"]);
            let read = brought.lock().unwrap()(&request["address"]);
            match read {
                Ok(_) if host_of(&place) == host_of(request) => {
                    json!({"event": "file_bring_result", "success": true, "path": place["path"]})
                }
                Ok(_) => {
                    let path = format!("/brought/{}", name_of(&place));
                    json!({"event": "file_bring_result", "success": true, "path": path})
                }
                Err(why) => json!({"event": "file_bring_result", "success": false, "error": why}),
            }
        })
    }

    /// Opens every file the app asks for as the home's copy of it, made at `made`: the copy lies in
    /// the home's file cache under the file's own name.
    pub fn on_copy_open(&self, made: &str, bytes: Vec<u8>) -> &Daemon {
        let (files, app_host) = (self.shared.files.clone(), self.shared.app_host.clone());
        let made = made.to_owned();
        self.on_file_open(|_| Ok(Vec::new()))
            .on("file_open", move |request| {
                let name = name_of(&place_of(&request["address"])).to_owned();
                let path = format!("{}/{name}", Daemon::COPIES);
                let here = app_host.lock().unwrap().is_empty();
                let mut files = files.lock().unwrap();
                let text = std::str::from_utf8(&bytes).is_ok() && !bytes.contains(&0);
                let media_type = media_type_of(&request["address"]);
                files.push(ServedFile {
                    media_type: media_type.clone(),
                    bytes: bytes.clone(),
                });
                json!({
                    "event": "file_open_result", "success": true,
                    "file": {
                        "ticket": format!("ticket-{}", files.len() - 1), "name": name,
                        "media_type": media_type, "version": "1",
                        "bytes": bytes.len(), "text": text, "path_here": here.then_some(&path), "place": {"path": path},
                        "copy_made_at": made,
                    },
                })
            })
    }

    /// The folder of the copies that `on_copy_open` opens.
    pub const COPIES: &'static str = "/home/.attn/file-cache/files/p-1/0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    /// Answers every `cmd` request with the page that `page` makes for it, sent as the daemon sends
    /// one, unless the command has answers in turn.
    pub fn on_page(&self, cmd: &str, page: impl Fn(&Request) -> Value + Send + 'static) -> &Daemon {
        let mut script = self.shared.script.lock().unwrap();
        script.pages.insert(cmd.into(), Box::new(page));
        self
    }

    /// Answers successive `cmd` requests in order. `Answer::Hold` leaves one unanswered, for
    /// `reply_to`; a request past the last answer breaks the script.
    pub fn answer_in_turn(&self, cmd: &str, answers: impl IntoIterator<Item = Answer>) -> &Daemon {
        self.shared
            .script
            .lock()
            .unwrap()
            .in_turn
            .insert(cmd.into(), answers.into_iter().collect());
        self
    }

    /// Pushes an event to the open connection.
    pub fn emit(&self, event: impl serde::Serialize) {
        let event = message(event);
        let open = self
            .shared
            .log
            .lock()
            .unwrap()
            .connections
            .last()
            .map(|c| (c.id, c.out.clone()));
        let open = open.expect("the daemon has no open connection to emit to");
        queue(&self.shared, &open, Out::Text(event.to_string()));
    }

    /// Answers `request`, a `chat_rows` read held until now, with `page`, as the daemon sends a
    /// page: deflated whole, in its own frame.
    pub fn reply_rows(&self, request: &Request, page: &Value) {
        self.emit_frame(rows_frame(request, page));
    }

    /// Pushes a binary frame (PTY output, a kitty image) to the open connection, as the bytes
    /// go on the wire.
    pub fn emit_frame(&self, frame: Vec<u8>) {
        let open = self
            .shared
            .log
            .lock()
            .unwrap()
            .connections
            .last()
            .map(|c| (c.id, c.out.clone()));
        let open = open.expect("the daemon has no open connection to emit to");
        queue(&self.shared, &open, Out::Binary(frame));
    }

    /// Makes message `n` of `courier` as its owner does, the next part of the courier's deflate
    /// stream (a fresh message starts a new one), and pushes it to the open connection.
    pub fn deliver(&self, courier: &str, n: i64, fresh: bool, load: &Value) {
        let frame = self
            .shared
            .couriers
            .lock()
            .unwrap()
            .make(courier, n, fresh, load);
        self.emit_frame(frame);
    }

    /// Makes message `n` of `courier` as `deliver` does, and loses it on the way, as a
    /// connection that dropped it.
    pub fn lose(&self, courier: &str, n: i64, fresh: bool, load: &Value) {
        self.shared
            .couriers
            .lock()
            .unwrap()
            .make(courier, n, fresh, load);
    }

    /// Pushes message `n` of `courier` again, the bytes it was made as, as an owner resumes a
    /// courier.
    pub fn redeliver(&self, courier: &str, n: i64) {
        let frame = self.shared.couriers.lock().unwrap().made(courier, n);
        self.emit_frame(frame);
    }

    /// Answers a request the script held.
    pub fn reply_to(&self, request: &Request, reply: impl serde::Serialize) {
        let reply = correlate(request, message(reply));
        let open = {
            let log = self.shared.log.lock().unwrap();
            let origin = log
                .requests
                .iter()
                .find(|(_, r)| r == request)
                .map(|(id, _)| *id)
                .expect("the app never sent this request");
            log.connections
                .iter()
                .find(|c| c.id == origin)
                .map(|c| (c.id, c.out.clone()))
                .expect("the request's connection has closed")
        };
        queue(&self.shared, &open, Out::Text(reply.to_string()));
    }

    /// Publishes version `version` of artifact `id`, as `attn artifact publish` does at the
    /// home: each `/events` stream open on it hears the version.
    pub fn publish_artifact(&self, id: &str, version: u32) {
        let mut script = self.shared.script.lock().unwrap();
        let artifact = script.artifacts.entry(id.to_owned()).or_default();
        artifact.version = version;
        artifact.tell(Some(format!("event: version\ndata: {version}\n\n")));
    }

    /// Names artifact `id`, as its agent's publish does: each stream opened on it after says the
    /// name first.
    pub fn name_artifact(&self, id: &str, name: &str) {
        let mut script = self.shared.script.lock().unwrap();
        script.artifacts.entry(id.to_owned()).or_default().name = name.to_owned();
    }

    /// Says who receives comments on artifact `id`, or why nobody does, as the home does when the
    /// session that published it is renamed or ends or a session tends its seed: each stream open
    /// on it hears it.
    pub fn artifact_receiver(&self, id: &str, receiver: ArtifactReceiver) {
        let data = match receiver {
            ArtifactReceiver::To(name) => serde_json::json!({ "to": name }),
            ArtifactReceiver::Nobody(why) => serde_json::json!({ "none": why }),
        }
        .to_string();
        let mut script = self.shared.script.lock().unwrap();
        let artifact = script.artifacts.entry(id.to_owned()).or_default();
        artifact.tell(Some(format!("event: receiver\ndata: {data}\n\n")));
        artifact.receiver = Some(data);
    }

    /// Withdraws artifact `id`: its streams hear `withdrawn` and end, and it answers 410 after.
    pub fn withdraw_artifact(&self, id: &str) {
        let mut script = self.shared.script.lock().unwrap();
        let artifact = script.artifacts.entry(id.to_owned()).or_default();
        artifact.withdrawn = true;
        let version = artifact.version;
        artifact.tell(Some(format!("event: withdrawn\ndata: {version}\n\n")));
        artifact.tell(None);
    }

    /// Ends every artifact's `/events` streams, as the daemon's stop does.
    pub fn end_artifact_streams(&self) {
        let mut script = self.shared.script.lock().unwrap();
        for artifact in script.artifacts.values_mut() {
            artifact.tell(None);
        }
    }

    /// How many `/events` streams are open on artifact `id`.
    pub fn artifact_streams(&self, id: &str) -> usize {
        let script = self.shared.script.lock().unwrap();
        (script.artifacts.get(id))
            .map_or(0, |a| a.streams.iter().filter(|s| !s.is_closed()).count())
    }

    /// Hangs up on the app, as a daemon restart does.
    pub fn disconnect(&self) {
        let open = self.shared.log.lock().unwrap().connections.pop();
        let open = open.expect("the daemon has no open connection to hang up");
        queue(&self.shared, &(open.id, open.out), Out::HangUp);
    }

    /// Cuts the open connection without closing it, as a network that drops between the app and
    /// the daemon does: the daemon reads nothing more from it, answers nothing on it, and the
    /// socket stays open.
    pub fn cut(&self) {
        let mut log = self.shared.log.lock().unwrap();
        let open = log.connections.pop();
        let open = open.expect("the daemon has no open connection to cut");
        if log.traffic.connection == open.id {
            log.traffic.cut = true;
        }
        drop(log);
        let (cut, reading_stopped) = std::sync::mpsc::channel();
        let _ = open.out.send(Out::Cut(cut));
        let _ = reading_stopped.recv();
        self.shared.pulse.beat();
    }

    /// The WebSocket pings the app sent, on every connection.
    pub fn pings(&self) -> usize {
        self.shared.log.lock().unwrap().pings
    }

    /// While set, the daemon closes every connection before answering, as a port with no
    /// daemon behind it refuses one.
    pub fn refuse_connections(&self, refusing: bool) {
        self.shared.script.lock().unwrap().refusing = refusing;
    }

    /// Stops, as `attn daemon stop` does: hangs up, and refuses connections until the app
    /// starts the daemon again.
    pub fn stop(&self) {
        self.shared.script.lock().unwrap().stopped = true;
        self.disconnect();
    }

    /// While set, the app's tries to start the daemon fail with `reason`.
    pub fn fail_starts(&self, reason: Option<&str>) {
        self.shared.script.lock().unwrap().start_fails =
            reason.map(attn_client::StartFailure::from);
    }

    pub fn fail_starts_with(&self, failure: Option<attn_client::StartFailure>) {
        self.shared.script.lock().unwrap().start_fails = failure;
    }

    /// Where this daemon leaves `migration-failure.json`, in a data folder of its own.
    pub fn migration_marker(&self) -> std::path::PathBuf {
        self.data_dir.path().join("migration-failure.json")
    }

    /// A data migration fails at start, as the real daemon's does: every try to start it fails,
    /// and it leaves `marker` as its `migration-failure.json`. A `marker` that is not a file
    /// stands for one the app cannot read.
    pub fn fail_migration(&self, marker: Marker) {
        let path = self.migration_marker();
        match marker {
            Marker::Text(text) => std::fs::write(&path, text),
            Marker::Unreadable => std::fs::create_dir(&path),
        }
        .expect("the daemon's data folder takes the marker");
        self.fail_starts(Some("attnd daemon ensure failed: data migration failed"));
    }

    /// What the app runs to start this daemon, as `attnd daemon ensure` starts the real one.
    pub fn starter(&self) -> attn_client::StartDaemon {
        let shared = self.shared.clone();
        Arc::new(move || {
            shared.log.lock().unwrap().starts += 1;
            let mut script = shared.script.lock().unwrap();
            if let Some(reason) = &script.start_fails {
                return Err(reason.clone());
            }
            script.stopped = false;
            Ok(())
        })
    }

    /// Times the app tried to start the daemon.
    pub fn starts(&self) -> usize {
        self.shared.log.lock().unwrap().starts
    }

    /// Every command the app sent, in order, across connections.
    pub fn sent(&self) -> Vec<Request> {
        self.shared
            .log
            .lock()
            .unwrap()
            .requests
            .iter()
            .map(|(_, r)| r.clone())
            .collect()
    }

    pub fn sent_of(&self, cmd: &str) -> Vec<Request> {
        self.sent()
            .into_iter()
            .filter(|r| r["cmd"] == cmd)
            .collect()
    }

    /// WebSocket connections the app opened.
    pub fn connections(&self) -> usize {
        self.shared.log.lock().unwrap().opened
    }

    /// Times the app tried to open one, refused or not.
    pub fn attempts(&self) -> usize {
        self.shared.log.lock().unwrap().attempts
    }

    /// Files the app downloaded with the ticket of a `file_open`.
    pub fn downloads(&self) -> usize {
        self.shared.log.lock().unwrap().downloads
    }

    pub fn traffic(&self) -> Traffic {
        self.shared.log.lock().unwrap().traffic
    }

    /// How the app broke the script, for the world to fail the test with.
    pub fn violations(&self) -> Vec<String> {
        self.shared.log.lock().unwrap().violations.clone()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn queue(shared: &Shared, (id, to): &(usize, mpsc::UnboundedSender<Out>), out: Out) {
    let rewrite = shared.rewrite.lock().unwrap().clone();
    let out = match out {
        Out::Text(text) => match rewrite {
            Some(rewrite) => match serde_json::from_str::<Value>(&text) {
                Ok(mut message) => {
                    rewrite(&mut message);
                    Out::Text(message.to_string())
                }
                Err(_) => Out::Text(text),
            },
            None => Out::Text(text),
        },
        out => out,
    };
    if to.send(out).is_ok() {
        let mut log = shared.log.lock().unwrap();
        if log.traffic.connection == *id {
            log.traffic.queued += 1;
        }
        drop(log);
        shared.pulse.beat();
    }
}

fn correlate(request: &Request, mut reply: Value) -> Value {
    if (reply.as_object_mut()).is_some_and(|fields| fields.remove(PUSHED).is_some()) {
        return reply;
    }
    if let (Some(id), Some(fields)) = (request.get("request_id"), reply.as_object_mut()) {
        let unnamed = fields
            .get("request_id")
            .is_none_or(|named| named.is_null() || named == "");
        if unnamed {
            fields.insert("request_id".into(), id.clone());
        }
    }
    reply
}

async fn serve(
    shared: Arc<Shared>,
    listener: std::net::TcpListener,
    mut stopped: watch::Receiver<bool>,
) {
    let listener = TcpListener::from_std(listener).expect("a tokio listener");
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let _ = stream.set_nodelay(true);
                tokio::spawn(connection(shared.clone(), stream));
            }
            _ = stopped.wait_for(|stop| *stop) => return,
        }
    }
}

async fn connection(shared: Arc<Shared>, mut stream: TcpStream) {
    let Some(head) = read_head(&mut stream).await else {
        return;
    };
    let (health, refusing, relays, machine_daemon) = {
        let script = shared.script.lock().unwrap();
        let mut health = json!({ "instance": script.instance, "machine_id": script.machine_id });
        if let Some(home) = &script.home {
            health["home"] = json!(home);
        }
        (
            health,
            script.refusing || script.stopped,
            script.home.is_some(),
            script.machine_daemon,
        )
    };
    if relays && head.starts_with(b"GET /ws/machine ") {
        let there = match machine_daemon {
            Some(machine) => TcpStream::connect(machine).await.ok(),
            None => None,
        };
        let Some(mut there) = there else {
            let _ = stream
                .write_all(b"HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await;
            return;
        };
        let _ = there.set_nodelay(true);
        if there.write_all(&head).await.is_ok() {
            let _ = tokio::io::copy_bidirectional(&mut stream, &mut there).await;
        }
        return;
    }
    if head.starts_with(b"GET /health ") {
        if refusing {
            return;
        }
        if !addressed_to_an_ip(&head) {
            let _ = stream
                .write_all(b"HTTP/1.0 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                .await;
            return;
        }
        let body = health.to_string();
        let response = format!(
            "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let _ = stream.write_all(response.as_bytes()).await;
        return;
    }
    if let Some(id) = artifact_host(&head) {
        return artifact_events(shared, id, &head, stream).await;
    }
    if head.starts_with(b"GET /file/") {
        shared.log.lock().unwrap().downloads += 1;
        let Some(ServedFile { media_type, bytes }) = asked_file(&shared, &head) else {
            let _ = stream
                .write_all(b"HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .await;
            return;
        };
        let (status, bytes) = match asked_range(&head) {
            Some((from, to)) if from < bytes.len() => {
                let to = to.min(bytes.len() - 1);
                let range = format!("Content-Range: bytes {from}-{to}/{}", bytes.len());
                (
                    format!("206 Partial Content\r\n{range}"),
                    bytes[from..=to].to_vec(),
                )
            }
            _ => ("200 OK".to_owned(), bytes),
        };
        let answer = format!(
            "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Type: {media_type}\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n\r\n",
            bytes.len()
        );
        if stream.write_all(answer.as_bytes()).await.is_ok() {
            let _ = stream.write_all(&bytes).await;
        }
        return;
    }
    shared.log.lock().unwrap().attempts += 1;
    shared.pulse.beat();
    if refusing {
        return;
    }
    let Ok(socket) = tokio_tungstenite::accept_async(Replay {
        head,
        at: 0,
        stream,
    })
    .await
    else {
        return;
    };
    let (mut write, mut read) = socket.split();
    let (out, mut outgoing) = mpsc::unbounded_channel();
    let id = {
        let mut log = shared.log.lock().unwrap();
        log.opened += 1;
        let id = log.opened;
        log.traffic = Traffic {
            connection: id,
            ..Traffic::default()
        };
        log.connections.push(Connection {
            id,
            out,
            greeted: false,
        });
        id
    };
    shared.pulse.beat();
    loop {
        tokio::select! {
            incoming = read.next() => match incoming {
                Some(Ok(Message::Text(text))) => receive(&shared, id, text.as_str()),
                Some(Ok(Message::Ping(_))) => {
                    let mut log = shared.log.lock().unwrap();
                    log.pings += 1;
                    if log.traffic.connection == id {
                        log.traffic.received += 1;
                        log.traffic.queued += 1;
                    }
                    drop(log);
                    shared.pulse.beat();
                }
                Some(Ok(Message::Pong(_) | Message::Binary(_) | Message::Frame(_))) => {}
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
            },
            Some(out) = outgoing.recv() => match out {
                Out::Text(text) => {
                    if write.send(Message::text(text)).await.is_err() {
                        break;
                    }
                }
                Out::Binary(bytes) => {
                    if write.send(Message::binary(bytes)).await.is_err() {
                        break;
                    }
                }
                Out::HangUp => {
                    let _ = write.close().await;
                    break;
                }
                Out::Cut(reading_stopped) => {
                    let _ = reading_stopped.send(());
                    std::future::pending::<()>().await
                }
            },
        }
    }
    shared
        .log
        .lock()
        .unwrap()
        .connections
        .retain(|c| c.id != id);
}

fn receive(shared: &Shared, id: usize, text: &str) {
    let request: Request =
        serde_json::from_str(text).unwrap_or_else(|_| json!({ "cmd": "", "unreadable": text }));
    let cmd = request["cmd"].as_str().unwrap_or_default().to_owned();
    let mut log = shared.log.lock().unwrap();
    log.requests.push((id, request.clone()));
    let Some(at) = log.connections.iter().position(|c| c.id == id) else {
        return;
    };
    let mut replies = Vec::new();
    let mut frames = Vec::new();
    let mut hang_up = false;
    if !log.connections[at].greeted {
        if cmd == "client_hello" {
            let script = shared.script.lock().unwrap();
            if request["client_token"] == script.client_token.as_str() {
                log.connections[at].greeted = true;
                replies = match script.handlers.get("client_hello") {
                    Some(handler) => handler(&request),
                    None => {
                        let mut out = vec![initial_state(&script)];
                        if let Some(harnesses) = &script.harnesses {
                            out.push(message(HarnessCatalogMessage {
                                harnesses: harnesses.clone(),
                                ..HarnessCatalogMessage::new()
                            }));
                        }
                        out
                    }
                };
            } else {
                replies.push(json!({
                    "event": "command_error", "cmd": "client_hello", "success": false,
                    "error_code": "unauthorized_client",
                    "error": "client_hello refused: client_token does not match this daemon's",
                }));
                hang_up = true;
            }
        } else {
            log.violations
                .push(format!("{cmd} arrived before client_hello"));
        }
    } else {
        let mut script = shared.script.lock().unwrap();
        if let Some(answers) = script.in_turn.get_mut(&cmd) {
            match answers.pop_front() {
                Some(Answer::Reply(reply)) => replies.push(reply),
                Some(Answer::Hold) => {}
                Some(Answer::Rows(page)) => frames.push(rows_frame(&request, &page)),
                None => log.violations.push(format!(
                    "{cmd} arrived after the last of its answers in turn"
                )),
            }
        } else if let Some(handler) = script.handlers.get(&cmd) {
            replies = handler(&request);
        } else if let Some(page) = script.pages.get(&cmd) {
            frames.push(rows_frame(&request, &page(&request)));
        }
    }
    let out = (id, log.connections[at].out.clone());
    drop(log);
    for reply in replies {
        queue(
            shared,
            &out,
            Out::Text(correlate(&request, reply).to_string()),
        );
    }
    for frame in frames {
        queue(shared, &out, Out::Binary(frame));
    }
    if hang_up {
        let _ = out.1.send(Out::HangUp);
    }
    let mut log = shared.log.lock().unwrap();
    if log.traffic.connection == id {
        log.traffic.received += 1;
    }
    drop(log);
    shared.pulse.beat();
}

/// The chat adapter each built-in harness lists while chats are off: there, not offered.
fn built_in_chat_adapter() -> HarnessAdapter {
    HarnessAdapter {
        installation: attn_protocol::HarnessInstallation::Installed,
        offered: false,
        options: HarnessOptions {
            model_pin: true,
            effort_pin: true,
            discovery: true,
            ..HarnessOptions::default()
        },
        ..HarnessAdapter::default()
    }
}

pub fn built_in_harnesses() -> Vec<Harness> {
    vec![
        Harness {
            id: "claude".into(),
            name: "Claude Code".into(),
            provider: Some(HarnessProvider {
                id: "claude".into(),
                name: "Claude".into(),
                logo: None,
            }),
            terminal: Some(HarnessAdapter {
                installation: attn_protocol::HarnessInstallation::Installed,
                offered: true,
                options: HarnessOptions {
                    resume: true,
                    yolo: true,
                    auto_approve: true,
                    initial_prompt: true,
                    launch_instructions: true,
                    model_pin: true,
                    effort_pin: true,
                    discovery: true,
                    context_cap: true,
                    automation_executable: true,
                    executable_setting: true,
                    one_shot: true,
                    activity: true,
                    keeps_conversations: true,
                    ..HarnessOptions::default()
                },
                ..HarnessAdapter::default()
            }),
            chat: Some(built_in_chat_adapter()),
            ..Harness::default()
        },
        Harness {
            id: "codex".into(),
            name: "Codex".into(),
            provider: Some(HarnessProvider {
                id: "openai".into(),
                name: "ChatGPT".into(),
                logo: None,
            }),
            terminal: Some(HarnessAdapter {
                installation: attn_protocol::HarnessInstallation::Installed,
                offered: true,
                activity_effort: Some("low".into()),
                options: HarnessOptions {
                    resume: true,
                    yolo: true,
                    auto_approve: true,
                    initial_prompt: true,
                    launch_instructions: true,
                    model_pin: true,
                    effort_pin: true,
                    discovery: true,
                    context_cap: true,
                    executable_setting: true,
                    one_shot: true,
                    activity: true,
                    ..HarnessOptions::default()
                },
            }),
            chat: Some(built_in_chat_adapter()),
            ..Harness::default()
        },
    ]
}

fn initial_state(script: &Script) -> Value {
    let mut state = script.initial_state.clone();
    state
        .protocol_version
        .get_or_insert_with(|| PROTOCOL_VERSION.into());
    state
        .home_machine_id
        .get_or_insert_with(|| HOME_MACHINE_ID.into());
    message(state)
}

/// The real daemon answers only requests whose `Host` is localhost or an IP address, so a
/// request without one is refused here too.
fn addressed_to_an_ip(head: &[u8]) -> bool {
    String::from_utf8_lossy(head).lines().any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            let value = value.trim();
            let host = value.rsplit_once(':').map_or(value, |(host, _)| host);
            name.eq_ignore_ascii_case("host")
                && (host == "localhost" || host.parse::<std::net::IpAddr>().is_ok())
        })
    })
}

/// The artifact a request's `Host` names, `<id>.localhost`, as the real daemon serves each
/// artifact on its own origin.
fn artifact_host(head: &[u8]) -> Option<String> {
    String::from_utf8_lossy(head).lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        let host = value.trim().split(':').next()?;
        let id = host.strip_suffix(".localhost")?;
        (name.eq_ignore_ascii_case("host") && id.starts_with("art-")).then(|| id.to_owned())
    })
}

/// Answers an artifact's `/events`: its name once it has one, whether someone receives comments
/// and its latest version, then each change, until it is withdrawn, the streams end or the app hangs up. Beats the pulse as a stream opens and ends.
async fn artifact_events(shared: Arc<Shared>, id: String, head: &[u8], mut stream: TcpStream) {
    let (out, mut events) = mpsc::unbounded_channel();
    let opened = {
        let mut script = shared.script.lock().unwrap();
        match script.artifacts.get_mut(&id) {
            Some(_) if !head.starts_with(b"GET /events ") => Err("404 Not Found"),
            Some(artifact) if artifact.withdrawn => Err("410 Gone"),
            Some(artifact) => {
                artifact.streams.push(out);
                let receiver =
                    (artifact.receiver.clone()).unwrap_or_else(|| NOBODY_RECEIVES.to_owned());
                Ok((artifact.name.clone(), artifact.version, receiver))
            }
            None => Err("404 Not Found"),
        }
    };
    let (name, version, receiver) = match opened {
        Ok(opened) => opened,
        Err(status) => {
            let answer = format!("HTTP/1.0 {status}\r\nContent-Length: 0\r\n\r\n");
            let _ = stream.write_all(answer.as_bytes()).await;
            return;
        }
    };
    shared.pulse.beat();
    let named = match name.as_str() {
        "" => String::new(),
        name => format!("event: name\ndata: {name}\n\n"),
    };
    let first = format!(
        "HTTP/1.0 200 OK\r\nContent-Type: text/event-stream\r\n\r\n{named}event: receiver\ndata: {receiver}\n\nevent: version\ndata: {version}\n\n"
    );
    if stream.write_all(first.as_bytes()).await.is_ok() {
        let mut read = [0u8; 64];
        loop {
            tokio::select! {
                event = events.recv() => match event {
                    Some(Some(event)) if stream.write_all(event.as_bytes()).await.is_ok() => {}
                    _ => break,
                },
                n = stream.read(&mut read) => if !matches!(n, Ok(n) if n > 0) {
                    break;
                },
            }
        }
    }
    drop(events);
    let _ = stream.shutdown().await;
    shared.pulse.beat();
}

#[derive(Clone)]
struct ServedFile {
    media_type: String,
    bytes: Vec<u8>,
}

fn asked_file(shared: &Shared, head: &[u8]) -> Option<ServedFile> {
    let head = String::from_utf8_lossy(head);
    let ticket = head.split(' ').nth(1)?.strip_prefix("/file/ticket-")?;
    let files = shared.files.lock().unwrap();
    files.get(ticket.parse::<usize>().ok()?).cloned()
}

fn asked_range(head: &[u8]) -> Option<(usize, usize)> {
    let head = String::from_utf8_lossy(head).to_ascii_lowercase();
    let range = (head.lines()).find_map(|line| line.strip_prefix("range: bytes="))?;
    let (from, to) = range.trim().split_once('-')?;
    Some((from.parse().ok()?, to.parse().unwrap_or(usize::MAX)))
}

async fn read_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        head.extend_from_slice(&chunk[..n]);
    }
    Some(head)
}

/// A stream that gives back the request head the daemon already read to route it.
struct Replay {
    head: Vec<u8>,
    at: usize,
    stream: TcpStream,
}

impl AsyncRead for Replay {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        if self.at < self.head.len() {
            let n = buf.remaining().min(self.head.len() - self.at);
            let at = self.at;
            buf.put_slice(&self.head[at..at + n]);
            self.at += n;
            return Poll::Ready(Ok(()));
        }
        Pin::new(&mut self.stream).poll_read(cx, buf)
    }
}

impl AsyncWrite for Replay {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

fn place_of(address: &Value) -> Value {
    let seed = &address["seed_file"];
    match (seed["seed_id"].as_str(), seed["filename"].as_str()) {
        (Some(id), Some(name)) => json!({"path": format!("/notebook/seeds/{id}/{name}")}),
        _ if address["path"].is_object() => address["path"].clone(),
        _ => json!({"path": "/held/file"}),
    }
}

/// The media type the home answers: by the file's name, and an attachment's own, here a picture.
fn media_type_of(address: &Value) -> String {
    if address["attachment"].is_object() {
        return "image/png".into();
    }
    let kinds = ["path", "ask_picture", "notebook_file", "module_file"];
    let path = (kinds.iter().find_map(|kind| address[kind]["path"].as_str()))
        .or_else(|| address["seed_file"]["filename"].as_str())
        .unwrap_or_default();
    match path.rsplit_once('.') {
        Some((_, kind))
            if IMAGE_FILE_TYPES.contains(&kind) || ["avif", "ico", "svg"].contains(&kind) =>
        {
            format!("image/{kind}")
        }
        Some((_, "mp4")) => "video/mp4".into(),
        _ => "application/octet-stream".into(),
    }
}

fn host_of(place: &Value) -> &str {
    place["host"].as_str().unwrap_or_default()
}

fn name_of(place: &Value) -> &str {
    let path = place["path"].as_str().unwrap_or_default();
    path.rsplit('/').next().unwrap_or_default()
}
