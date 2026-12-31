use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::process::{ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use attn_claude_sdk::claudemod;
use attn_foundation::unixsock::ensure_private_dir;
use attn_harness::harness::{
    Compaction, CompactionResult, Custody, Host, Input, Kind, Outcome, Reach, STOP_HOLD, TurnUse,
    Voice,
};
use attn_harness::headless::PIPE_DRAIN_LIMIT;
use attn_machine::supervise::START_DEADLINE;
use attn_protocol::{InboxRingRecord, PeerTurn, SessionID, TerminalID};
use attn_rt::clock::FuncTimer;
use attn_rt::golang::{self, duration_string, filepath, tolerant_json, tolerant_text};
use attn_rt::{CancelCtx, clock, files, gojson, process};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use futures_util::stream::FuturesUnordered;
use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::header::{ALLOW, CONTENT_TYPE, HeaderValue, X_CONTENT_TYPE_OPTIONS};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::AsyncReadExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::process::Child;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

use super::cli::ModSpec;
use super::harness::{CLAUDE_ID, facts};

/// Receipt: 26% of 6,927 Claude turns on oma were still running at 5 minutes (turn_duration in ~/.claude/projects,
/// 2026-12-06). The user chose 5 minutes for how long their own words may wait for a turn's end.
const CLAUDE_USERS_WORDS_GRACE: Duration = Duration::from_mins(5);

const POLL_HOLD: Duration = Duration::from_secs(25);
const FIRST_POLL_TRIPWIRE: Duration = Duration::from_secs(30);
const REACH_WINDOW: Duration = Duration::from_secs(5);
const VERSION_LIMIT: Duration = Duration::from_secs(5);

const POLL_PATH: &str = "/claude/next";
const ACK_PATH: &str = "/claude/ack";
const RETURN_PATH: &str = "/claude/return";
const COMPACTED_PATH: &str = "/claude/compacted";
const STOP_PATH: &str = "/claude/stop";
const TURN_PATH: &str = "/claude/turn";

const HELD: &str = "held";
const APPENDED: &str = "appended";
const INTERRUPTED: &str = "interrupted";
const SUBMITTED: &str = "submitted";
const STOPPED: &str = "stopped";
const REFUSED: &str = "refused";
const FOR_TYPING: &str = "for_typing";
const OUTCOMES: [&str; 7] = [
    HELD,
    APPENDED,
    INTERRUPTED,
    SUBMITTED,
    STOPPED,
    REFUSED,
    FOR_TYPING,
];

const COMPACTED: &str = "compacted";
const COMPACT_SKIPPED: &str = "skipped";
const COMPACT_BUSY: &str = "busy";
const COMPACT_READY: &str = "ready";
const COMPACT_FAILED: &str = "failed";

const STEER: &str = "steer";
const INTERRUPT: &str = "interrupt";

const VERSION_UNKNOWN: &str = "Claude Code of unknown version";
pub(super) const CLAUDE_MOD_NOT_CONNECTED: &str =
    "the Claude Code mod is not connected in this session";
const SHORT_SESSION_LENGTH: usize = 8;

const STOPPING: &str = "the daemon is stopping; retry once it is back";

/// Not measured: a pause so that a daemon out of file descriptors does not spin.
const ACCEPT_RETRY: Duration = Duration::from_millis(50);

/// attn's side of the mod that carries its input into Claude Code: the socket that the mods poll, and the input that each
/// one was handed.
pub(super) struct ClaudeMod {
    host: Arc<dyn Host>,
    state: Mutex<State>,
    server: tokio::sync::Mutex<Server>,
    telling: tokio::sync::Mutex<()>,
    serials: AtomicU64,
}

#[derive(Default)]
struct Server {
    running: Option<CancellationToken>,
    closed: bool,
}

#[derive(Default)]
struct State {
    terminals: HashMap<TerminalID, Terminal>,
    first_poll: HashMap<TerminalID, (u64, FuncTimer)>,
    /// The rings that a mod asked about, and whether each is settled for good.
    settling: HashMap<String, bool>,
    steps: Steps,
}

/// What to tell the daemon of a change to the state, in the order of the changes. It is told once the state is unlocked.
#[derive(Default)]
struct Steps(VecDeque<Step>);

struct Step {
    /// The name of the task to tell it in, or None to wait until it is told.
    task: Option<&'static str>,
    telling: BoxFuture<'static, ()>,
}

impl Steps {
    fn tell(&mut self, telling: impl Future<Output = ()> + Send + 'static) {
        self.0.push_back(Step {
            task: None,
            telling: Box::pin(telling),
        });
    }

    fn go(&mut self, task: &'static str, telling: impl Future<Output = ()> + Send + 'static) {
        self.0.push_back(Step {
            task: Some(task),
            telling: Box::pin(telling),
        });
    }
}

struct Terminal {
    id: TerminalID,
    serial: u64,
    instance: String,
    replaced_instances: HashSet<String>,
    poll: Option<Poll>,
    reach: Option<(u64, FuncTimer)>,
    queued: VecDeque<Arc<Delivery>>,
    handed: HashMap<String, Arc<Delivery>>,
    held: HashMap<String, Held>,
    compacting: HashMap<String, SessionID>,
    refused_compact: SessionID,
    accepted: u64,
    stop: LastStop,
    grace: Grace,
}

/// A poll that waits. Dropping it answers that another one replaced it.
struct Poll {
    serial: u64,
    give: oneshot::Sender<Given>,
}

enum Given {
    /// Ends the hold on the user's words in that turn.
    EndHold(String),
    Delivery(Arc<Delivery>),
}

#[derive(Default)]
struct Grace {
    turn: String,
    _timer: Option<FuncTimer>,
    owes_end_hold: bool,
}

#[derive(Default)]
struct LastStop {
    turn: String,
    at: Option<SystemTime>,
    /// When the hold ends, on the clock that nobody sets.
    held_until: Duration,
}

pub(super) struct Delivery {
    session: SessionID,
    input: Input,
    compact: bool,
    answer: Mutex<Option<oneshot::Sender<Custody>>>,
}

impl Delivery {
    pub(super) fn new(
        session: SessionID,
        input: Input,
        compact: bool,
    ) -> (Arc<Delivery>, oneshot::Receiver<Custody>) {
        let (answer, answered) = oneshot::channel();
        let delivery = Delivery {
            session,
            input,
            compact,
            answer: Mutex::new(Some(answer)),
        };
        (Arc::new(delivery), answered)
    }

    fn answer(&self, custody: Custody) {
        let answer = self.answer.lock().take();
        if let Some(answer) = answer {
            let _ = answer.send(custody);
        }
    }

    fn wire(&self) -> String {
        let input = &self.input;
        if self.compact {
            return line(&BTreeMap::from([
                ("id", &input.id[..]),
                ("kind", "compact"),
            ]));
        }
        line(&Message {
            id: &input.id,
            kind: "input",
            text: &input.text,
            user_words: input.voice == Voice::User,
            turn: match input.turn {
                TurnUse::Queue => "",
                TurnUse::Steer => STEER,
                TurnUse::Interrupt => INTERRUPT,
            },
            ring: input.ring.as_ref(),
        })
    }
}

#[derive(Serialize)]
struct Message<'a> {
    id: &'a str,
    kind: &'a str,
    text: &'a str,
    #[serde(skip_serializing_if = "gojson::is_default")]
    user_words: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    turn: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    ring: Option<&'a InboxRingRecord>,
}

struct Held {
    session: SessionID,
    input: Input,
    accepted: u64,
}

fn deferred(reason: String) -> Custody {
    Custody {
        reason,
        ..Custody::default()
    }
}

fn custody(outcome: Outcome, at: Option<SystemTime>) -> Custody {
    Custody {
        outcome,
        at,
        ..Custody::default()
    }
}

/// Go's json.Encoder, which ends each value with a line break.
fn line(value: &impl Serialize) -> String {
    golang::json(value).unwrap_or_default() + "\n"
}

impl ClaudeMod {
    pub(super) fn new(host: Arc<dyn Host>) -> Arc<ClaudeMod> {
        Arc::new(ClaudeMod {
            host,
            state: Mutex::default(),
            server: tokio::sync::Mutex::default(),
            telling: tokio::sync::Mutex::default(),
            serials: AtomicU64::new(1),
        })
    }

    fn serial(&self) -> u64 {
        self.serials.fetch_add(1, Ordering::Relaxed)
    }

    /// Tells the daemon what the changes to the state queued, one after the other. Once it returns, all that was queued
    /// before the call is told.
    async fn flush(&self) {
        let _one_at_a_time = self.telling.lock().await;
        loop {
            let next = self.state.lock().steps.0.pop_front();
            match next {
                None => return,
                Some(Step {
                    task: Some(task),
                    telling,
                }) => {
                    self.host.life().go(task, telling);
                }
                Some(Step { telling, .. }) => telling.await,
            }
        }
    }

    pub(super) async fn for_launch(self: &Arc<Self>, terminal: &str) -> Result<ModSpec, String> {
        self.serve().await.map_err(|err| {
            format!(
                "the Claude Code mod, which carries attn's input to Claude, did not start: {err}"
            )
        })?;
        self.await_first_poll(terminal);
        Ok(ModSpec {
            dir: claudemod::dir(self.host.data_dir()),
            socket: claudemod::socket_path(self.host.data_dir()),
        })
    }

    pub(super) async fn serve(self: &Arc<Self>) -> Result<(), String> {
        let listening = self.listen().await;
        listening.map_err(|err| format!("listen: {err}"))?;
        let dir = claudemod::dir(self.host.data_dir());
        let installed = files::run(move |fs| {
            claudemod::install(fs, &dir).map_err(|err| format!("install in {dir}: {err}"))
        });
        installed.await
    }

    fn await_first_poll(self: &Arc<Self>, terminal: &str) {
        let serial = self.serial();
        let (link, id) = (self.clone(), TerminalID::new(terminal));
        let missed = move || -> BoxFuture<'static, ()> {
            Box::pin(async move { link.first_poll_missed(id, serial).await })
        };
        let life = self.host.life();
        let mut state = self.state.lock();
        state.first_poll.remove(terminal);
        let name = claudemod::FIRST_POLL_TIMER;
        let timer = life.after_func(self.host.clock(), name, FIRST_POLL_TRIPWIRE, missed);
        state
            .first_poll
            .insert(TerminalID::new(terminal), (serial, timer));
    }

    async fn first_poll_missed(&self, terminal: TerminalID, serial: u64) {
        {
            let mut state = self.state.lock();
            let waiting = state.first_poll.get(&terminal);
            if waiting.is_none_or(|(waiting, _)| *waiting != serial) {
                return;
            }
            state.first_poll.remove(&terminal);
        }
        let claude = self.claude_version_label().await;
        let tripwire = duration_string(FIRST_POLL_TRIPWIRE);
        if let Some(session) = self.host.sessions().showing(terminal.as_str()) {
            let short = short_session(session.as_str());
            let missed = Reach {
                up: false,
                reason: format!(
                    "attn resumed Claude session {short}, but the mod in {claude} never polled within {tripwire}, so its mail waits; the mail is delivered if the mod polls later. If this Claude Code version broke the mod, attn needs a fix for that version"
                ),
            };
            self.host.events().reach(session.as_str(), missed).await;
        }
        let live = self.host.terminals().live(&CancelCtx::background()).await;
        if live.contains(&terminal) {
            self.host.logf(&format!("claude mod: first_poll_tripwire={tripwire}; {claude} in terminal {terminal} launched with the mod but never polled, so its input waits for the mod"));
        }
    }

    async fn claude_version_label(&self) -> String {
        let named = facts().executable;
        let host = &self.host;
        let binary = host.executable(CLAUDE_ID, Kind::Terminal, &named, "").await;
        let Ok(binary) = binary else {
            return VERSION_UNKNOWN.into();
        };
        let (ctx, _within_the_limit) = host.life().ctx().with_timeout(VERSION_LIMIT);
        let said = version_output(&ctx, &binary, host.login_env().await).await;
        let said = said.as_deref().map(tolerant_text).unwrap_or_default();
        match said.trim().strip_suffix(" (Claude Code)") {
            Some(version) => format!("Claude Code {version}"),
            None => VERSION_UNKNOWN.into(),
        }
    }

    async fn listen(self: &Arc<Self>) -> Result<(), String> {
        let mut server = self.server.lock().await;
        if server.running.is_some() {
            return Ok(());
        }
        if server.closed {
            return Err(STOPPING.into());
        }
        let dir = claudemod::socket_dir(self.host.data_dir());
        files::run(move |fs| ensure_private_dir(fs, &dir)).await?;
        let socket = claudemod::socket_path(self.host.data_dir());
        let listener = self.host.listen_agent_socket(&socket).await;
        let listener = listener.map_err(|err| err.to_string())?;
        let closed = CancellationToken::new();
        let serving = self.clone().accept(listener, closed.clone());
        if !self.host.life().go("claudeModServer", serving) {
            let _ = files::run(move |fs| fs.remove_file(socket)).await;
            return Err(STOPPING.into());
        }
        server.running = Some(closed);
        Ok(())
    }

    pub(super) async fn close(&self) {
        let running = {
            let mut server = self.server.lock().await;
            server.closed = true;
            server.running.take()
        };
        let Some(running) = running else { return };
        running.cancel();
        let socket = claudemod::socket_path(self.host.data_dir());
        files::run(move |fs| {
            let _ = fs.remove_file(&socket);
            let _ = fs.remove_dir(filepath::dir(&socket));
        })
        .await;
    }

    async fn accept(self: Arc<Self>, listener: UnixListener, closed: CancellationToken) {
        let mut connections = FuturesUnordered::new();
        loop {
            let accepted = tokio::select! {
                biased;
                () = closed.cancelled() => return,
                Some(()) = connections.next() => continue,
                accepted = listener.accept() => accepted,
            };
            match accepted {
                Ok((conn, _)) => connections.push(self.clone().converse(conn)),
                Err(_) => attn_rt::realtime::io_sleep(ACCEPT_RETRY).await,
            }
        }
    }

    async fn converse(self: Arc<Self>, conn: UnixStream) {
        let service = hyper::service::service_fn(|request| {
            let link = self.clone();
            async move { Ok::<_, std::convert::Infallible>(link.answer(request).await) }
        });
        let http = hyper::server::conn::http1::Builder::new();
        let _ = http.serve_connection(TokioIo::new(conn), service).await;
    }

    /// Answers in a task of its own, since hyper drops this future once the mod hangs up.
    async fn answer(self: Arc<Self>, request: Request<Incoming>) -> Response<Full<Bytes>> {
        let (ctx, _ends_with_the_connection) = CancelCtx::background().with_cancel();
        let (give, given) = oneshot::channel();
        let life = self.host.life().clone();
        let answering = async move {
            let _ = give.send(self.route(&ctx, request).await);
        };
        if let Err(answering) = life.go_or_hand_back("claudeModRequest", answering) {
            answering.await;
        }
        let nothing = |_| status(StatusCode::INTERNAL_SERVER_ERROR);
        given.await.unwrap_or_else(nothing)
    }

    async fn route(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: Request<Incoming>,
    ) -> Response<Full<Bytes>> {
        let path = request.uri().path().to_string();
        let allowed = match &path[..] {
            POLL_PATH => "GET, HEAD",
            ACK_PATH | RETURN_PATH | COMPACTED_PATH | STOP_PATH | TURN_PATH => "POST",
            _ => return refusal(StatusCode::NOT_FOUND, "404 page not found"),
        };
        let asked = match *request.method() {
            Method::GET | Method::HEAD => "GET, HEAD",
            Method::POST => "POST",
            _ => "",
        };
        if asked != allowed {
            let mut refused = refusal(StatusCode::METHOD_NOT_ALLOWED, "Method Not Allowed");
            let allowed = HeaderValue::from_static(allowed);
            refused.headers_mut().insert(ALLOW, allowed);
            return refused;
        }
        if path == POLL_PATH {
            return self.serve_poll(ctx, request.uri().query()).await;
        }
        let body = match request.into_body().collect().await {
            Ok(body) => body.to_bytes(),
            Err(err) => return refusal(StatusCode::BAD_REQUEST, &err.to_string()),
        };
        let answered = match &path[..] {
            ACK_PATH => self.serve_ack(&body).await,
            RETURN_PATH => self.serve_return(&body).await,
            COMPACTED_PATH => self.serve_compacted(&body).await,
            STOP_PATH => self.serve_stop(&body).await,
            _ => self.serve_turn(&body),
        };
        answered.unwrap_or_else(|why| refusal(StatusCode::BAD_REQUEST, &why))
    }

    pub(super) fn reachable(&self, terminal: &str) -> bool {
        self.state.lock().terminals.contains_key(terminal)
    }

    async fn serve_poll(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        query: Option<&str>,
    ) -> Response<Full<Bytes>> {
        let query = query.unwrap_or_default();
        let field = |name: &str| {
            let mut pairs = form_urlencoded::parse(query.as_bytes());
            let value = pairs.find_map(|(key, value)| (key == name).then_some(value));
            value.unwrap_or_default().into_owned()
        };
        let (terminal, instance) = (field("terminal"), field("instance"));
        if terminal.is_empty() || instance.is_empty() {
            let why = "terminal and instance are required";
            return refusal(StatusCode::BAD_REQUEST, why);
        }
        let (give, mut given) = oneshot::channel();
        let serial = self.serial();
        let poll = Poll { serial, give };
        let opened = self.open_poll(&terminal, &instance, &field("turn"), poll);
        self.flush().await;
        let Some(of) = opened else {
            return status(StatusCode::CONFLICT);
        };
        let clock = self.host.clock();
        let mut hold = clock.new_timer(claudemod::POLL_HOLD_TIMER, POLL_HOLD);
        let got = tokio::select! {
            biased;
            got = &mut given => match got {
                Ok(got) => Some(got),
                Err(_) => return status(StatusCode::CONFLICT),
            },
            _ = hold.fired() => None,
            _ = ctx.done() => None,
            _ = self.host.life().ctx().done() => None,
        };
        let answer = {
            let mut state = self.state.lock();
            let got = got.or_else(|| given.try_recv().ok());
            let terminal = state.terminals.get_mut(terminal.as_str());
            let terminal = terminal.filter(|terminal| terminal.serial == of);
            self.close_poll(terminal, serial, got, ctx.err().is_some())
        };
        match answer {
            Some(answer) => json(answer),
            None => status(StatusCode::NO_CONTENT),
        }
    }

    /// The serial number of the terminal that waits, or None for a mod that another one replaced.
    fn open_poll(
        self: &Arc<Self>,
        terminal: &str,
        instance: &str,
        running_turn: &str,
        poll: Poll,
    ) -> Option<u64> {
        let mut state = self.state.lock();
        state.first_poll.remove(terminal);
        let t = self.connect(&mut state, terminal, instance)?;
        let serial = poll.serial;
        t.poll = Some(poll);
        t.reach = None;
        if !running_turn.is_empty() {
            t.count_grace(self, running_turn);
        }
        t.give(self);
        if t.poll.as_ref().is_some_and(|poll| poll.serial == serial) {
            clock::process().receipt(&claudemod::waiting_receipt(instance));
        }
        Some(t.serial)
    }

    fn add_terminal<'a>(&self, state: &'a mut State, terminal: &str) -> &'a mut Terminal {
        let added = Terminal {
            id: TerminalID::new(terminal),
            serial: self.serial(),
            instance: String::new(),
            replaced_instances: HashSet::new(),
            poll: None,
            reach: None,
            queued: VecDeque::new(),
            handed: HashMap::new(),
            held: HashMap::new(),
            compacting: HashMap::new(),
            refused_compact: SessionID::default(),
            accepted: 0,
            stop: LastStop::default(),
            grace: Grace::default(),
        };
        let slot = state.terminals.entry(TerminalID::new(terminal));
        slot.insert_entry(added).into_mut()
    }

    /// The terminal with that mod in it, or None when another one replaced the mod.
    fn connect<'a>(
        self: &Arc<Self>,
        state: &'a mut State,
        terminal: &str,
        instance: &str,
    ) -> Option<&'a mut Terminal> {
        if !state.terminals.contains_key(terminal) {
            self.add_terminal(state, terminal);
            let told = clock::process().hold();
            let (host, id) = (self.host.clone(), terminal.to_string());
            state.steps.go("claudeModReachable", async move {
                let _told = told;
                if let Some(session) = host.sessions().showing(id.as_str()) {
                    let up = Reach {
                        up: true,
                        reason: String::new(),
                    };
                    host.events().reach(session.as_str(), up).await;
                }
            });
        }
        let State {
            terminals, steps, ..
        } = state;
        let t = terminals.get_mut(terminal)?;
        if t.replaced_instances.contains(instance) {
            return None;
        }
        if t.instance != instance {
            if !t.instance.is_empty() {
                self.reload(t, steps);
            }
            t.instance = instance.into();
        }
        Some(t)
    }

    fn reload(self: &Arc<Self>, t: &mut Terminal, steps: &mut Steps) {
        t.replaced_instances.insert(t.instance.clone());
        for (id, delivery) in t.handed.drain() {
            let why = format!("claude mod: reloaded before answering for input {id}");
            delivery.answer(deferred(why));
        }
        t.return_held(self, steps, None, &HashMap::new());
        t.end_grace();
        let why = "the Claude mod reloaded before it reported the compact";
        t.fail_compacting(self, steps, why);
        let session = std::mem::take(&mut t.refused_compact);
        if !session.is_empty() {
            let link = self.clone();
            steps.go("claudeModCompactRetry", async move {
                link.compact_ready(session.as_str()).await;
            });
        }
        let (host, id) = (self.host.clone(), t.id.clone());
        steps.go("claudeModReloaded", async move {
            if let Some(session) = host.sessions().showing(id.as_str()) {
                host.events().reloaded(session.as_str()).await;
            }
        });
    }

    pub(super) async fn expect_mods_to_reconnect(self: &Arc<Self>) {
        let sessions = self.host.sessions();
        let live = self.host.terminals().live(&CancelCtx::background()).await;
        for session in sessions.list().await {
            let id = session.id.as_str();
            let ours =
                session.agent == CLAUDE_ID && session.kind == attn_protocol::SessionKind::Terminal;
            if !ours || sessions.remote(id).await || sessions.evidence(id).is_none() {
                continue;
            }
            let terminal = sessions.primary_terminal(id).await;
            if live.contains(&terminal) {
                self.expect_mod_to_reconnect(terminal.as_str());
            }
        }
    }

    fn expect_mod_to_reconnect(self: &Arc<Self>, terminal: &str) {
        let mut state = self.state.lock();
        if !state.terminals.contains_key(terminal) {
            self.add_terminal(&mut state, terminal).arm_reach(self);
        }
    }

    fn close_poll(
        self: &Arc<Self>,
        terminal: Option<&mut Terminal>,
        serial: u64,
        given: Option<Given>,
        client_gone: bool,
    ) -> Option<String> {
        let t = terminal?;
        if t.poll.as_ref().is_some_and(|poll| poll.serial == serial) {
            t.poll_ended();
            t.arm_reach(self);
        }
        match given? {
            Given::EndHold(turn) if client_gone => {
                if t.grace.turn == turn {
                    t.grace.owes_end_hold = true;
                }
                None
            }
            Given::EndHold(turn) => {
                let end_hold = [("kind", "end_hold"), ("turn", &turn[..])];
                Some(line(&BTreeMap::from(end_hold)))
            }
            Given::Delivery(delivery) if client_gone => {
                t.handed.remove(&delivery.input.id);
                t.queued.push_front(delivery);
                None
            }
            Given::Delivery(delivery) => {
                if delivery.compact {
                    let id = &delivery.input.id;
                    t.handed.remove(id);
                    t.compacting.insert(id.clone(), delivery.session.clone());
                    let at = self.host.clock().wall();
                    delivery.answer(custody(Outcome::Taken, Some(at)));
                }
                Some(delivery.wire())
            }
        }
    }

    fn grace_passed(self: &Arc<Self>, terminal: &str, serial: u64, turn: &str) {
        let mut state = self.state.lock();
        let t = state.terminals.get_mut(terminal);
        let t = t.filter(|t| t.serial == serial && t.grace.turn == turn);
        let Some(t) = t else { return };
        let grace = duration_string(CLAUDE_USERS_WORDS_GRACE);
        self.host.logf(&format!("claude mod: users_words_grace={grace}; the turn in terminal {terminal} ran past it, so its mod ends the hold on the user's words and attn types them"));
        t.grace.owes_end_hold = true;
        t.give(self);
    }

    fn serve_turn(self: &Arc<Self>, body: &[u8]) -> Result<Response<Full<Bytes>>, String> {
        let turn: Turn = decode(body)?;
        if turn.turn.is_empty() {
            return Err("turn is required".into());
        }
        {
            let mut state = self.state.lock();
            let t = state.terminals.get_mut(&turn.terminal);
            if let Some(t) = t.filter(|t| t.instance == turn.instance) {
                if turn.running {
                    t.count_grace(self, &turn.turn);
                } else if t.grace.turn == turn.turn {
                    t.end_grace();
                }
            }
        }
        if !turn.running {
            return Ok(status(StatusCode::NO_CONTENT));
        }
        let grace = CLAUDE_USERS_WORDS_GRACE.as_millis();
        Ok(json(line(&BTreeMap::from([("grace_ms", grace)]))))
    }

    async fn reach_lost(self: Arc<Self>, terminal: TerminalID, of: u64, serial: u64) {
        let dropped = self.drop_unreachable(terminal.as_str(), of, serial);
        self.flush().await;
        if dropped && let Some(session) = self.host.sessions().showing(terminal.as_str()) {
            let host = &self.host;
            host.events()
                .reach(session.as_str(), Reach::default())
                .await;
        }
    }

    fn drop_unreachable(self: &Arc<Self>, terminal: &str, of: u64, serial: u64) -> bool {
        let mut state = self.state.lock();
        let State {
            terminals, steps, ..
        } = &mut *state;
        let t = terminals.get_mut(terminal).filter(|t| {
            let armed = t.reach.as_ref().is_some_and(|(armed, _)| *armed == serial);
            t.serial == of && armed && t.poll.is_none()
        });
        let Some(t) = t else { return false };
        if !t.handed.is_empty() {
            t.arm_reach(self);
            return false;
        }
        let window = duration_string(REACH_WINDOW);
        t.end_grace();
        if t.instance.is_empty() {
            self.host.logf(&format!("claude mod: reach_window={window}; terminal {terminal} did not reconnect after the daemon started, so its input waits for the mod"));
        }
        for delivery in t.queued.drain(..) {
            let id = &delivery.input.id;
            let why = format!(
                "claude mod: reach_window={window}; the mod stopped polling before taking input {id}, send it again"
            );
            delivery.answer(deferred(why));
        }
        t.return_held(self, steps, None, &HashMap::new());
        let why = "the Claude mod stopped polling before it reported the compact";
        t.fail_compacting(self, steps, why);
        terminals.remove(terminal);
        true
    }

    async fn serve_ack(self: &Arc<Self>, body: &[u8]) -> Result<Response<Full<Bytes>>, String> {
        let ack: Ack = decode(body)?;
        if !OUTCOMES.contains(&&ack.outcome[..]) {
            return Err(format!("unknown outcome {}", ack.outcome));
        }
        self.acknowledge(&ack);
        self.flush().await;
        if ack.outcome != STOPPED {
            return Ok(status(StatusCode::NO_CONTENT));
        }
        let hold = STOP_HOLD.as_millis();
        Ok(json(line(&BTreeMap::from([("hold_ms", hold)]))))
    }

    fn acknowledge(self: &Arc<Self>, ack: &Ack) {
        let mut state = self.state.lock();
        let State {
            terminals, steps, ..
        } = &mut *state;
        let mut t = terminals.get_mut(&ack.terminal);
        let other = |t: &&mut Terminal| !t.instance.is_empty() && t.instance != ack.instance;
        if t.as_ref().is_some_and(other) {
            return;
        }
        let held = t.as_ref().is_some_and(|t| t.held.contains_key(&ack.id));
        if let Some(ring) = &ack.ring
            && !held
        {
            self.settled(steps, &ack.id, ring, true, ack.taken_as());
        }
        let Some(t) = t.as_mut() else { return };
        let delivery = t.handed.remove(&ack.id);
        let answer = |custody| {
            if let Some(delivery) = &delivery {
                delivery.answer(custody);
            }
        };
        let now = Some(self.host.clock().wall());
        match &ack.outcome[..] {
            HELD => {
                if let Some(delivery) = &delivery {
                    t.accepted += 1;
                    let held = Held {
                        session: delivery.session.clone(),
                        input: delivery.input.clone(),
                        accepted: t.accepted,
                    };
                    t.held.insert(ack.id.clone(), held);
                }
                answer(custody(Outcome::Held, now));
            }
            SUBMITTED | INTERRUPTED => {
                t.typed(self, steps, &ack.id, ack.taken_as());
                answer(custody(Outcome::Taken, now));
            }
            APPENDED => t.typed(self, steps, &ack.id, ack.taken_as()),
            STOPPED => answer(t.stopped(&*self.host, ack)),
            REFUSED => {
                let (id, reason) = (&ack.id, &ack.reason);
                let why = format!("claude mod: Claude refused input {id}: {reason}");
                answer(deferred(why));
            }
            _ => {
                let (id, terminal, reason) = (&ack.id, &t.id, &ack.reason);
                self.host.logf(&format!(
                    "claude mod: input {id} goes to terminal {terminal} by typing: {reason}"
                ));
                answer(custody(Outcome::NotMine, None));
            }
        }
    }

    async fn serve_return(self: &Arc<Self>, body: &[u8]) -> Result<Response<Full<Bytes>>, String> {
        let back: Returned = decode(body)?;
        let session = self.host.sessions().showing(back.terminal.as_str());
        let settled = self.take_returns(&back, session);
        self.flush().await;
        Ok(json(line(&BTreeMap::from([("settled", settled)]))))
    }

    /// The input that attn has back, or None for a mod that is not the terminal's.
    fn take_returns(
        self: &Arc<Self>,
        back: &Returned,
        session: Option<SessionID>,
    ) -> Option<Vec<String>> {
        let mut state = self.state.lock();
        let known = state.terminals.get(&back.terminal);
        match known.map(|t| &t.instance[..]) {
            None | Some("") => self
                .connect(&mut state, back.terminal.as_str(), &back.instance)?
                .arm_reach(self),
            Some(instance) if instance != back.instance => return None,
            Some(_) => {}
        }
        let State {
            terminals,
            steps,
            settling,
            ..
        } = &mut *state;
        let t = terminals.get_mut(&back.terminal)?;
        let (mut settled, mut known) = (Vec::new(), Vec::new());
        let mut turns = HashMap::new();
        for input in &back.returns {
            let id = &input.id;
            let held = t.held.contains_key(id);
            if let Some(ring) = &input.ring {
                match settling.get(id) {
                    Some(true) => {
                        settling.remove(id);
                        settled.push(id.clone());
                    }
                    Some(false) => {}
                    None => {
                        settling.insert(id.clone(), false);
                        match held {
                            true => known.push(id.clone()),
                            false => self.settled(steps, id, ring, false, None),
                        }
                    }
                }
                continue;
            }
            if held {
                known.push(id.clone());
                turns.insert(id.clone(), input.returned_turn());
            } else if !input.user_words {
                self.dropped(id);
            } else if let Some(session) = &session {
                let words = (id.clone(), input.text.clone(), input.returned_turn());
                self.give_back(steps, session.clone(), words);
            } else {
                continue;
            }
            settled.push(id.clone());
        }
        t.return_held(self, steps, Some(&known), &turns);
        Some(settled)
    }

    fn dropped(&self, id: &str) {
        self.host.logf(&format!(
            "claude mod: dropped returned input {id}; the next one replaces it"
        ));
    }

    fn give_back(
        &self,
        steps: &mut Steps,
        session: SessionID,
        (id, text, turn): (String, String, TurnUse),
    ) {
        let host = self.host.clone();
        steps.tell(async move {
            host.events()
                .returned(session.as_str(), &id, &text, turn)
                .await
        });
    }

    fn settled(
        self: &Arc<Self>,
        steps: &mut Steps,
        id: &str,
        ring: &InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
    ) {
        let (link, id, ring) = (self.clone(), id.to_string(), ring.clone());
        steps.tell(async move {
            let (reporting, reported) = (link.clone(), id.clone());
            let done = Box::new(move || reporting.reported(&reported));
            let events = link.host.events();
            events.settled(&id, ring, placed, taken_as, done).await;
        });
    }

    fn reported(&self, id: &str) {
        if let Some(settled) = self.state.lock().settling.get_mut(id) {
            *settled = true;
        }
    }

    async fn compact_ready(&self, session: &str) {
        let ready = Compaction {
            result: CompactionResult::Ready,
            ..Compaction::default()
        };
        self.host.events().compaction(session, ready).await;
    }

    async fn serve_compacted(&self, body: &[u8]) -> Result<Response<Full<Bytes>>, String> {
        let compacted: CompactReport = decode(body)?;
        let outcome = compacted.outcome();
        let outcome = outcome.ok_or_else(|| format!("unknown outcome {}", compacted.outcome))?;
        let (id, said) = (&compacted.id, &compacted.outcome[..]);
        let session = {
            let mut state = self.state.lock();
            let t = state.terminals.get_mut(&compacted.terminal);
            t.filter(|t| t.instance == compacted.instance)
                .and_then(|t| {
                    if said == COMPACT_READY {
                        return Some(std::mem::take(&mut t.refused_compact));
                    }
                    let session = t.compacting.remove(id)?;
                    if said == COMPACT_BUSY && !session.is_empty() {
                        t.refused_compact.clone_from(&session);
                    }
                    Some(session)
                })
        };
        if let Some(session) = session.filter(|session| !session.is_empty()) {
            self.host
                .events()
                .compaction(session.as_str(), outcome)
                .await;
        }
        Ok(status(StatusCode::NO_CONTENT))
    }

    pub(super) fn host(&self) -> &Arc<dyn Host> {
        &self.host
    }

    pub(super) fn enqueue(self: &Arc<Self>, terminal: &str, delivery: Arc<Delivery>) -> bool {
        let mut state = self.state.lock();
        let Some(t) = state.terminals.get_mut(terminal) else {
            return false;
        };
        t.queued.push_back(delivery);
        t.give(self);
        true
    }

    pub(super) fn forget(&self, terminal: &str, delivery: &Arc<Delivery>) {
        let mut state = self.state.lock();
        if let Some(t) = state.terminals.get_mut(terminal) {
            t.handed.remove(&delivery.input.id);
            t.queued.retain(|queued| !Arc::ptr_eq(queued, delivery));
        }
    }
}

impl Terminal {
    fn poll_ended(&mut self) {
        self.poll = None;
        clock::process().receipt(&claudemod::away_receipt(&self.instance));
    }

    fn give(&mut self, link: &Arc<ClaudeMod>) {
        if self.poll.is_none() {
            return;
        }
        let given = if self.grace.owes_end_hold {
            self.grace.owes_end_hold = false;
            Given::EndHold(self.grace.turn.clone())
        } else if let Some(delivery) = self.queued.pop_front() {
            let id = delivery.input.id.clone();
            self.handed.insert(id, delivery.clone());
            Given::Delivery(delivery)
        } else {
            return;
        };
        let poll = self.poll.take();
        self.poll_ended();
        if let Some(poll) = poll {
            let _ = poll.give.send(given);
        }
        self.arm_reach(link);
    }

    fn count_grace(&mut self, link: &Arc<ClaudeMod>, turn: &str) {
        if self.grace.turn == turn {
            return;
        }
        let (of, serial) = (self.id.clone(), self.serial);
        let (passing, passed) = (link.clone(), turn.to_string());
        let pass = move || -> BoxFuture<'static, ()> {
            Box::pin(async move { passing.grace_passed(of.as_str(), serial, &passed) })
        };
        let (life, clock) = (link.host.life(), link.host.clock());
        let name = claudemod::GRACE_TIMER;
        self.grace = Grace {
            turn: turn.into(),
            _timer: Some(life.after_func(clock, name, CLAUDE_USERS_WORDS_GRACE, pass)),
            owes_end_hold: false,
        };
    }

    fn end_grace(&mut self) {
        self.grace = Grace::default();
    }

    fn arm_reach(&mut self, link: &Arc<ClaudeMod>) {
        let (of, serial) = (self.serial, link.serial());
        let (losing, terminal) = (link.clone(), self.id.clone());
        let lost =
            move || -> BoxFuture<'static, ()> { Box::pin(losing.reach_lost(terminal, of, serial)) };
        let (life, clock) = (link.host.life(), link.host.clock());
        self.reach = None;
        let timer = life.after_func(clock, claudemod::REACH_TIMER, REACH_WINDOW, lost);
        self.reach = Some((serial, timer));
    }

    fn stopped(&mut self, host: &dyn Host, ack: &Ack) -> Custody {
        let (now, elapsed) = (host.clock().now(), host.clock().monotonic());
        if self.stop.at.is_none() || self.stop.turn != ack.stopped_turn {
            let ago = Duration::from_millis(ack.stopped_ms_ago.unsigned_abs());
            let hold_end = elapsed + STOP_HOLD;
            let (at, held_until) = match ack.stopped_ms_ago < 0 {
                true => (now.checked_add(ago), hold_end.saturating_add(ago)),
                false => (now.checked_sub(ago), hold_end.saturating_sub(ago)),
            };
            self.stop = LastStop {
                turn: ack.stopped_turn.clone(),
                at: at.or(Some(now)),
                held_until,
            };
        }
        if elapsed < self.stop.held_until {
            return custody(Outcome::Stopped, self.stop.at);
        }
        let (id, terminal, hold) = (&ack.id, &self.id, duration_string(STOP_HOLD));
        host.logf(&format!("claude mod: input {id} waited out the {hold} stop hold in terminal {terminal}, so attn types it"));
        custody(Outcome::NotMine, None)
    }

    /// Gives back what the mod held, in the order it took it: the input of those ids, or all of it.
    fn return_held(
        &mut self,
        link: &Arc<ClaudeMod>,
        steps: &mut Steps,
        ids: Option<&[String]>,
        turns: &HashMap<String, TurnUse>,
    ) {
        let mut back: Vec<Held> = match ids {
            None => self.held.drain().map(|(_, held)| held).collect(),
            Some(ids) => ids.iter().filter_map(|id| self.held.remove(id)).collect(),
        };
        back.sort_by_key(|held| held.accepted);
        for Held { session, input, .. } in back {
            if let Some(ring) = &input.ring {
                link.settled(steps, &input.id, ring, false, None);
            } else if input.voice == Voice::User {
                let turn = turns.get(&input.id).copied().unwrap_or_default();
                link.give_back(steps, session, (input.id, input.text, turn));
            } else {
                link.dropped(&input.id);
            }
        }
    }

    fn typed(
        &mut self,
        link: &Arc<ClaudeMod>,
        steps: &mut Steps,
        id: &str,
        taken_as: Option<PeerTurn>,
    ) {
        let held = self.held.remove(id);
        if let Some(ring) = held.and_then(|held| held.input.ring) {
            link.settled(steps, id, &ring, true, taken_as);
        }
    }

    fn fail_compacting(&mut self, link: &Arc<ClaudeMod>, steps: &mut Steps, why: &str) {
        for (input, session) in self.compacting.drain() {
            let host = link.host.clone();
            let lost = Compaction {
                input,
                result: CompactionResult::Failed,
                reason: why.into(),
                ..Compaction::default()
            };
            steps.go("claudeModCompactLost", async move {
                host.events().compaction(session.as_str(), lost).await;
            });
        }
    }
}

gojson::from_json! {
    struct Turn {
        terminal: TerminalID,
        instance: String,
        turn: String,
        running: bool,
    }

    struct Ack {
        terminal: TerminalID,
        instance: String,
        id: String,
        outcome: String,
        reason: String,
        ring: Option<InboxRingRecord>,
        stopped_turn: String,
        stopped_ms_ago: i64,
    }

    struct Returned {
        terminal: TerminalID,
        instance: String,
        returns: Vec<ReturnedInput>,
    }

    struct ReturnedInput {
        id: String,
        text: String,
        user_words: bool,
        turn: String,
        ring: Option<InboxRingRecord>,
    }

    struct CompactReport {
        terminal: TerminalID,
        instance: String,
        id: String,
        outcome: String,
        reason: String,
    }
}

impl Ack {
    fn taken_as(&self) -> Option<PeerTurn> {
        match &self.outcome[..] {
            APPENDED => Some(PeerTurn::Steer),
            INTERRUPTED => Some(PeerTurn::Interrupt),
            _ => None,
        }
    }
}

impl ReturnedInput {
    fn returned_turn(&self) -> TurnUse {
        match self.turn == STEER {
            true => TurnUse::Steer,
            false => TurnUse::Queue,
        }
    }
}

impl CompactReport {
    fn outcome(&self) -> Option<Compaction> {
        let (result, reason) = match &self.outcome[..] {
            COMPACTED => (CompactionResult::Compacted, String::new()),
            COMPACT_SKIPPED => {
                let why = format!("Claude skipped it: {}", self.reason);
                (CompactionResult::Failed, why)
            }
            COMPACT_FAILED => (CompactionResult::Failed, self.reason.clone()),
            COMPACT_BUSY => (CompactionResult::Busy, self.reason.clone()),
            COMPACT_READY => {
                return Some(Compaction {
                    result: CompactionResult::Ready,
                    ..Compaction::default()
                });
            }
            _ => return None,
        };
        Some(Compaction {
            input: self.id.clone(),
            result,
            reason,
            ..Compaction::default()
        })
    }
}

/// The first JSON value of a request, as Go's json.Decoder reads it.
pub(super) fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, String> {
    let body = tolerant_json(body);
    let mut values = serde_json::Deserializer::from_str(&body).into_iter::<T>();
    let first = values.next().unwrap_or_else(|| {
        let empty = serde::de::Error::custom("EOF");
        Err(empty)
    });
    first.map_err(|err| err.to_string())
}

pub(super) fn status(status: StatusCode) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::default());
    *response.status_mut() = status;
    response
}

fn json(body: String) -> Response<Full<Bytes>> {
    let mut response = Response::new(Full::new(body.into()));
    let kind = HeaderValue::from_static("application/json");
    response.headers_mut().insert(CONTENT_TYPE, kind);
    response
}

/// Go's http.Error.
fn refusal(code: StatusCode, why: &str) -> Response<Full<Bytes>> {
    let mut response = status(code);
    *response.body_mut() = Full::new(format!("{why}\n").into());
    let headers = response.headers_mut();
    let kind = HeaderValue::from_static("text/plain; charset=utf-8");
    headers.insert(CONTENT_TYPE, kind);
    let as_named = HeaderValue::from_static("nosniff");
    headers.insert(X_CONTENT_TYPE_OPTIONS, as_named);
    response
}

fn short_session(id: &str) -> String {
    let cut = id.len().min(SHORT_SESSION_LENGTH);
    tolerant_text(&id.as_bytes()[..cut]).into_owned()
}

struct Group(Child);

impl Group {
    async fn end(&mut self, ctx: &CancelCtx) -> std::io::Result<ExitStatus> {
        tokio::select! {
            biased;
            ended = self.0.wait() => ended,
            _ = ctx.done() => {
                process::kill_group(&self.0);
                process::reap_group(&mut self.0).await
            }
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        process::kill_group(&self.0);
    }
}

/// What the program answers to --version, or None when it fails or outlives the context.
async fn version_output(ctx: &CancelCtx, binary: &str, env: Vec<String>) -> Option<Vec<u8>> {
    let mut asking = process::command(binary);
    asking
        .arg("--version")
        .envs(env.iter().filter_map(|entry| entry.split_once('=')))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true);
    let mut leader = process::spawn(START_DEADLINE, asking).await.ok()?;
    let output = leader.stdout.take();
    let mut group = Group(leader);
    let mut output = output?;
    let mut said = Vec::new();
    let reading = output.read_to_end(&mut said);
    let (ended, read) = process::drained(PIPE_DRAIN_LIMIT, group.end(ctx), reading).await;
    let answered = ended.is_ok_and(|status| status.success()) && read?.is_ok();
    answered.then_some(said)
}
