//! A daemon of which only the chats are real. Each other part answers what the play's world says, and prints what the chats
//! ask of it.
#![expect(
    clippy::unimplemented,
    reason = "play daemon double stubs unexercised host trait methods"
)]

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Write};
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::task::Poll;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_chats::builtin;
use attn_chats::chat::Deps;
use attn_foundation::command;
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_harness::harness::*;
use attn_harness::{Error, RawJson, chatlog};
use attn_protocol::{
    ApprovalRule, BackgroundTask, ChatFrom, ChatStopTarget, InboxRingRecord, PeerTurn, Response,
    Session, SessionPlacePicture, TranscriptActivityResult,
};
use attn_ptyhost::harnesshost::{Config as HostConfig, Hosts, reap_data_dir};
use attn_ptyhost::ptyhost::{Artifact, KeptArtifact};
use attn_rt::files::here;
use attn_rt::{CancelCtx, Clock, Lifetime as Life, clock, golang, pausepoint};
use attn_transcript::sessioncost::{Observation, Usage};
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::{BoxFuture, ready};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::UnixListener;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::{mpsc, watch};

pub const INSTANCE: &str = "play";
/// attn asks for the environment of a login just before it starts a program.
pub const LOGIN_ENV_ASKED: &str = "login-env-asked";

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Run {
    output: String,
    err: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct World {
    agent: String,
    dir: String,
    state: String,
    failure: Option<String>,
    executable: String,
    settings: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
    instructions: String,
    instructions_version: i64,
    tools: bool,
    plugins: Vec<McpServer>,
    login_env: Vec<String>,
    binaries: BTreeMap<String, Run>,
    rules: Vec<ApprovalRule>,
    bot_notes: Vec<String>,
    bot: Option<String>,
    refuses_start: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Config {
    socket: String,
    data: String,
    log: String,
    host: String,
    session: String,
    world: World,
    /// Whoever gives an order stops waiting for it at once.
    callers_leave: bool,
}

/// The orders whose work goes on when the caller leaves.
const DOORS: [&str; 16] = [
    "launch",
    "recover",
    "end",
    "deliver",
    "compact",
    "interrupt",
    "continue",
    "dismiss",
    "userActed",
    "model",
    "mode",
    "leave",
    "approve",
    "sync",
    "setting",
    "note",
];

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Order {
    id: i64,
    #[serde(rename = "do")]
    what: String,
    harness: String,
    world: Option<World>,

    input: String,
    text: String,
    voice: String,
    turn: String,
    ask: String,
    shown: String,
    after_turn: bool,
    /// The input that was the message to go on from or to read up to.
    place: Option<String>,
    pending_approval: bool,
    in_turn: bool,
    from: Option<ChatFrom>,
    ring: Option<InboxRingRecord>,
    pictures: Vec<SessionPlacePicture>,

    reason: String,
    conversation: String,
    model: String,
    effort: String,
    dismiss_target: String,
    yolo: bool,
    auto_approve: bool,
    keeps_failed_start: bool,

    request: String,
    call: String,
    choice: String,
    mode: String,
    key: String,
    kind: String,
    cursor: String,
    flow: String,
    released: String,
    target: Option<ChatStopTarget>,
    patterns: Vec<String>,
    to: Choice,
    refresh: bool,
    cancel: bool,
    forward: bool,
    exited: Option<bool>,
    rows_from: Option<i64>,
    rows_to: Option<i64>,
    limit: Option<i64>,
    work: Option<String>,
    waiting: bool,
    running: bool,
    position: i64,
    subject: Option<Value>,
    module: String,
    screen: String,
    later: bool,
    #[serde(rename = "out_of_time")]
    is_out_of_time: bool,
}

struct Daemon {
    cfg: Config,
    life: Life,
    clock: Clock,
    conn: Mutex<UnixStream>,
    world: Mutex<World>,
    crons: Mutex<HashMap<String, CronJob>>,
    log: Option<Arc<chatlog::Log>>,
    /// The position of the chat log at which a chat last asked for the version of its instructions.
    compared: watch::Sender<i64>,
}

type Harnesses = HashMap<String, Arc<dyn ChatAdapter>>;

/// The harnesses of a daemon with these settings, which runs no chat.
pub fn harnesses(settings: BTreeMap<String, String>) -> Vec<Harness> {
    let (conn, _) = UnixStream::pair().unwrap();
    let daemon = Arc::new(Daemon {
        cfg: Config::default(),
        life: Life::new(),
        clock: clock::process(),
        conn: Mutex::new(conn),
        world: Mutex::new(World {
            settings,
            ..World::default()
        }),
        crons: Mutex::default(),
        log: None,
        compared: watch::Sender::new(-1),
    });
    let deps = Deps::new(Arc::new(|| unreachable!()), Arc::new(|| unreachable!()));
    builtin::all(&move |_| daemon.clone() as Arc<dyn Host>, &deps)
}

pub async fn run(config: &str) {
    let cfg: Config = serde_json::from_slice(&std::fs::read(config).unwrap()).unwrap();
    let conn = UnixStream::connect(&cfg.socket).unwrap();
    let orders = conn.try_clone().unwrap();
    let life = Life::new();
    let host = cfg.host.clone();
    let builds = move || {
        let artifact = Artifact {
            id: "play".into(),
            path: host.clone(),
        };
        let kept = Box::new(());
        Box::pin(async { Ok(KeptArtifact { artifact, kept }) }) as _
    };
    let hosts = Arc::new(Hosts::new(
        HostConfig {
            data_root: cfg.data.clone(),
            daemon_instance_id: INSTANCE.into(),
        },
        Arc::new(builds),
        life.clone(),
    ));
    let log = Arc::new(here(|fs| chatlog::Log::open(fs, &cfg.log, Arc::new(|_| {}))).unwrap());
    let daemon = Arc::new(Daemon {
        world: Mutex::new(cfg.world.clone()),
        cfg,
        life,
        clock: clock::process(),
        conn: Mutex::new(conn),
        crons: Mutex::default(),
        log: Some(log.clone()),
        compared: watch::Sender::new(-1),
    });
    daemon.print(json!({"daemon": std::process::id()}));
    let kept = log.clone();
    let deps = Deps::new(
        Arc::new(move || {
            let hosts = hosts.clone();
            Box::pin(async move { Ok(hosts) })
        }),
        Arc::new(move || {
            let log = kept.clone();
            Box::pin(async move { Ok(log) })
        }),
    );
    let mut stops = signal(SignalKind::terminate()).unwrap();
    let ends = daemon.clone();
    tokio::spawn(async move {
        stops.recv().await;
        ends.life.end();
        ends.print(json!({"stopping": true}));
        ends.life
            .wait(|line| ends.print(json!({"log": line})))
            .await;
        std::process::exit(0);
    });
    let seen = daemon.clone();
    let all = builtin::all(&move |_| seen.clone() as Arc<dyn Host>, &deps);
    let chats = all.into_iter().map(|of| (of.id, of.chat.unwrap()));
    let chats: Arc<Harnesses> = Arc::new(chats.collect());
    let mut orders = lines_of(orders);
    while let Some(line) = orders.recv().await {
        let order: Order = serde_json::from_str(&line).unwrap();
        let later = order.later;
        let (daemon, chats, log) = (daemon.clone(), chats.clone(), log.clone());
        let answered = tokio::spawn(async move {
            let _held = daemon.life.hold("order");
            let mut follows = Box::pin(daemon.follow(&chats, &log, &order));
            let gave = match daemon.cfg.callers_leave && DOORS.contains(&&order.what[..]) {
                true => match futures_util::poll!(&mut follows) {
                    Poll::Ready(gave) => gave,
                    Poll::Pending => {
                        daemon.print(json!({"answer": order.id, "left": true}));
                        return;
                    }
                },
                false => follows.as_mut().await,
            };
            let answer = match gave {
                Ok(gives) => json!({"answer": order.id, "gives": gives}),
                Err(err) => json!({"answer": order.id, "gives": null, "err": err.to_string()}),
            };
            daemon.print(answer);
        });
        if !later {
            answered.await.unwrap();
        }
    }
}

/// The lines that come over the connection. It stays a blocking one, so that `print` writes a long line whole.
fn lines_of(conn: UnixStream) -> mpsc::UnboundedReceiver<String> {
    let (tells, lines) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let read = std::io::BufReader::new(conn).lines();
        for line in read.map_while(Result::ok) {
            if tells.send(line).is_err() {
                break;
            }
        }
    });
    lines
}

async fn message_entry(chat: &chatlog::Chat, input: &str) -> Result<i64, Error> {
    let live = chat.from(0, i64::MAX).await?.entries;
    let message = live
        .iter()
        .find(|entry| matches!(&*entry.data, chatlog::Data::User(said) if said.input == input));
    let message = message.ok_or_else(|| format!("no message {input} is in the chat"))?;
    Ok(message.seq)
}

async fn place_entry(
    log: &chatlog::Log,
    chat: &chatlog::Chat,
    id: &str,
    input: &str,
) -> Result<i64, Error> {
    for place in chat.tree().await? {
        let branch = log.branch(id, place.entry).await?.unwrap();
        if message_entry(&branch, input)
            .await
            .is_ok_and(|entry| entry == place.entry)
        {
            return Ok(place.entry);
        }
    }
    Err(format!("no place of {input} is in the chat").into())
}

fn as_json(value: &impl serde::Serialize) -> Value {
    serde_json::from_str(&golang::json(value).unwrap()).unwrap()
}

impl Daemon {
    fn print(&self, what: Value) {
        let line = format!("{what}\n");
        let _ = self.conn.lock().write_all(line.as_bytes());
    }

    fn say(&self, what: Value) {
        self.print(json!({"said": what}));
    }

    fn now(&self) -> World {
        self.world.lock().clone()
    }

    async fn follow(
        &self,
        all: &Harnesses,
        log: &chatlog::Log,
        order: &Order,
    ) -> Result<Value, Error> {
        let (mut ctx, id) = (self.life.ctx().clone(), self.cfg.session.clone());
        if order.is_out_of_time {
            let (ended, end) = ctx.with_cancel();
            drop(end);
            ctx = ended;
        }
        let ctx = &ctx;
        let chat = log.chat(&id);
        match &order.what[..] {
            "put" => {
                let head = chat.head().await?;
                if order.running && head.desired.harness == order.harness {
                    let mut compared = self.compared.subscribe();
                    compared.wait_for(|at| *at >= head.position).await?;
                }
                *self.world.lock() = order.world.clone().unwrap();
                return Ok(Value::Null);
            }
            "at" => {
                let (head, out) = (chat.head().await?, chat.outbox().await?);
                let journal = head.journal;
                return Ok(json!([
                    head.position,
                    journal.offset,
                    out.len(),
                    journal.host
                ]));
            }
            "wait" => {
                chat.wait(ctx, order.position).await?;
                return Ok(Value::Null);
            }
            "reap" => {
                for reaped in reap_data_dir(&self.cfg.data).await {
                    if let Some(err) = reaped.err {
                        return Err(err.into());
                    }
                }
                return Ok(Value::Null);
            }
            "cron" => {
                let job = self.crons.lock().get(&order.kind).cloned();
                let job = job.ok_or_else(|| format!("no job {}", order.kind))?;
                job(ctx.clone()).await?;
                return Ok(Value::Null);
            }
            _ => {}
        }
        let h = &all[&order.harness];
        let done = |done: Result<(), Error>| done.map(|()| Value::Null);
        match &order.what[..] {
            "start" => done(h.start(ctx).await),
            "recover" => {
                for point in [
                    RecoverPoint::Processes,
                    RecoverPoint::Views,
                    RecoverPoint::Monitors,
                ] {
                    h.recover(ctx, point).await;
                }
                Ok(Value::Null)
            }
            "launch" => {
                let reason = match &order.reason[..] {
                    "resume" => Reason::Resume,
                    "reload" => Reason::Reload,
                    _ => Reason::Start,
                };
                let mut request = LaunchRequest::new(reason, attn_protocol::SessionID::new(id));
                request.dir = self.now().dir;
                request.conversation.clone_from(&order.conversation);
                request.initial_prompt.clone_from(&order.text);
                request.options = LaunchOptions {
                    yolo: order.yolo,
                    auto_approve: order.auto_approve,
                    model: order.model.clone().into(),
                    effort: order.effort.clone(),
                    context_cap: 0,
                    permission_mode: attn_protocol::ChatPermissionMode::from_wire(
                        order.mode.clone(),
                    ),
                };
                request.keeps_failed_start = order.keeps_failed_start;
                h.launch(ctx, request).await?;
                Ok(Value::Null)
            }
            "deliver" | "compact" => {
                let go_on_from = match &order.place {
                    Some(input) => Some(GoOnFrom {
                        place: place_entry(log, &chat, &id, input).await?,
                        request_id: order.input.clone(),
                        ..GoOnFrom::default()
                    }),
                    None => None,
                };
                let input = Input {
                    id: order.input.clone(),
                    request_id: order.request.clone(),
                    text: order.text.clone(),
                    pictures: order.pictures.clone(),
                    voice: match &order.voice[..] {
                        "attn" => Voice::Attn,
                        _ => Voice::User,
                    },
                    from: order.from.clone(),
                    ask: order.ask.clone(),
                    shown: order.shown.clone(),
                    comes_back: order.voice != "attn" && order.ring.is_none(),
                    ring: order.ring.clone(),
                    turn: match &order.turn[..] {
                        "steer" => TurnUse::Steer,
                        "interrupt" => TurnUse::Interrupt,
                        _ => TurnUse::Queue,
                    },
                    after_turn: order.after_turn,
                    send_anyway: false,
                    pending_approval: order.pending_approval,
                    asked_in_turn: order.in_turn,
                    bot_instructions: None,
                    go_on_from,
                };
                let conversation = h.conversation(&SessionFacts::new(
                    attn_protocol::SessionID::new(id),
                    "",
                    Kind::Chat,
                ));
                let took = match &order.what[..] {
                    "deliver" => conversation.deliver(ctx, input).await,
                    _ => conversation.compact(ctx, input).await,
                };
                let (outcome, took_as) = (took.outcome as u8, took.took_as as u8);
                Ok(json!([
                    outcome,
                    took.at.is_some(),
                    took.reason,
                    took_as,
                    took.uncertain
                ]))
            }
            "canCompact" => {
                let conversation = h.conversation(&SessionFacts::new(
                    attn_protocol::SessionID::new(id),
                    "",
                    Kind::Chat,
                ));
                done(conversation.can_compact().await)
            }
            "end" => {
                let ending = Ending {
                    session: attn_protocol::SessionID::new(id),
                    profile: String::new(),
                    released: order.released.clone(),
                    keeps_log: false,
                };
                h.end(ctx, ending).await;
                Ok(Value::Null)
            }
            "interrupt" => {
                let target = order.target.as_ref();
                done(h.interrupt(ctx, &id, &order.request, target).await)
            }
            "continue" => done(h.continue_run(ctx, &id, &order.request).await),
            "dismiss" => done(
                h.dismiss_failure(ctx, &id, &order.request, &order.dismiss_target)
                    .await,
            ),
            "userActed" => done(h.user_acted(ctx, &id).await),
            "model" => Ok(h
                .model(
                    ctx,
                    &id,
                    &order.request,
                    &order.model,
                    &order.effort,
                    ModelGiven::Picked,
                )
                .await?
                .into()),
            "mode" => done(
                h.permission_mode(ctx, &id, &order.request, &order.mode)
                    .await,
            ),
            "note" => {
                let input = order.place.as_deref().unwrap_or_default();
                let place = place_entry(log, &chat, &id, input).await?;
                Ok(h.note(ctx, &id, place).await?.into())
            }
            "leave" => done(
                h.leave(ctx, &id, &order.request, order.to.clone(), Box::new(()))
                    .await,
            ),
            "approve" => {
                let approval = Approval {
                    choice: match &order.choice[..] {
                        "now" => ApprovalChoice::Now,
                        "session" => ApprovalChoice::Session,
                        "always" => ApprovalChoice::Always,
                        _ => ApprovalChoice::Refuse,
                    },
                    patterns: order.patterns.clone(),
                    words: order.text.clone(),
                };
                done(
                    h.approve(ctx, &id, &order.request, &order.call, approval)
                        .await,
                )
            }
            "sync" => done(h.sync(ctx, &id, Refused::StartsAgain).await),
            "send" => Ok(h.send(ctx, &id, order.text.clone()).await?.into()),
            "place" => {
                let subject = order.subject.as_ref().map(Value::to_string);
                let card = Card {
                    key: order.key.clone(),
                    module: order.module.clone(),
                    screen: order.screen.clone(),
                    subject: subject.map(RawJson::new).unwrap_or_default(),
                    text: order.text.clone(),
                    by_agent: false,
                };
                Ok(h.place(ctx, &id, card).await?.into())
            }
            "rows" => {
                let place = match &order.place {
                    Some(input) => Some(place_entry(log, &chat, &id, input).await?),
                    None => None,
                };
                let query = RowsQuery {
                    from: order.rows_from,
                    to: order.rows_to,
                    limit: order.limit,
                    work: order.work.clone(),
                    waiting: order.waiting,
                    place,
                };
                let rows = h.rows(ctx, &id, query).await?;
                Ok(serde_json::from_str(rows.text())?)
            }
            "tree" => Ok(as_json(&h.tree(ctx, &id).await?)),
            "timeline" => {
                let mut source = h.timeline(ctx, &id).await?;
                let load = source(ctx.clone()).await?;
                let rows: Value = serde_json::from_slice(&load.bytes)?;
                Ok(json!([rows, load.fresh]))
            }
            "health" => {
                let health = h.health(ctx).await;
                let installation = health.installation as u8;
                Ok(json!([
                    installation,
                    health.offered,
                    health.executable,
                    health.reason
                ]))
            }
            "models" => {
                let models = h.models(ctx, "", order.refresh).await?;
                Ok(json!([as_json(&models.list), models.detail]))
            }
            "setting" => {
                h.setting_changed(&order.key).await;
                Ok(Value::Null)
            }
            "check" | "page" | "lastReply" | "window" | "activity" => {
                self.read(ctx, h, &id, order).await
            }
            _ => self.accounts(ctx, h, order).await,
        }
    }

    async fn accounts(
        &self,
        ctx: &CancelCtx,
        h: &Arc<dyn ChatAdapter>,
        order: &Order,
    ) -> Result<Value, Error> {
        let accounts = h.accounts().unwrap();
        Ok(match &order.what[..] {
            "provider" => as_json(&accounts.provider(ctx, order.refresh).await?),
            "signIn" => as_json(&accounts.sign_in(ctx).await?),
            "signInAnswer" => {
                let answer = SignInAnswer {
                    exited: order.exited,
                    cancel: order.cancel,
                };
                as_json(&accounts.sign_in_answer(ctx, &order.flow, answer).await?)
            }
            "signOut" => as_json(&accounts.sign_out(ctx).await?),
            "install" => as_json(&accounts.install(ctx, order.cancel).await?),
            "remove" => {
                accounts.remove(ctx).await?;
                Value::Null
            }
            other => return Err(format!("no order {other}").into()),
        })
    }

    async fn read(
        &self,
        ctx: &CancelCtx,
        h: &Arc<dyn ChatAdapter>,
        id: &str,
        order: &Order,
    ) -> Result<Value, Error> {
        let store = h.conversations();
        let of = ConversationRef {
            harness: order.harness.clone(),
            session: attn_protocol::SessionID::new(id),
            id: id.into(),
            ..ConversationRef::default()
        };
        let limit = order.limit.unwrap_or_default();
        Ok(match &order.what[..] {
            "check" => {
                let all = store.check(ctx, std::slice::from_ref(&of)).await;
                let a = all.get(&of).cloned().unwrap_or_default();
                json!([a.resumable, a.reason, a.check_failed, a.outpost_lost])
            }
            "page" => {
                let options = PageOptions {
                    forward: order.forward,
                    cursor: &order.cursor,
                    query: &order.text,
                    limit: limit as usize,
                    ..PageOptions::default()
                };
                let page = store.page(ctx, &of, options).await?;
                json!({
                    "Events": as_json(&page.events),
                    "NextCursor": page.next_cursor,
                    "AtEnd": page.at_end,
                    "BeforeCursor": page.before_cursor,
                    "AtStart": page.at_start,
                })
            }
            "lastReply" => store.last_reply(ctx, &of, limit as usize).await?.into(),
            "window" => {
                let (window, some) = store.window(ctx, &of).await;
                let messages = window.messages.iter();
                let messages: Vec<Value> = messages
                    .map(|said| json!({"Key": said.key, "Content": said.content}))
                    .collect();
                json!([window.status, messages, window.detail, some])
            }
            _ => as_json(&store.activity(ctx, &of, &order.kind, &order.cursor).await?),
        })
    }

    fn found(&self, id: &str, exe: &Executable, configured: &str) -> Result<String, Error> {
        if !configured.is_empty() {
            return Ok(configured.into());
        }
        let found = self.now().executable;
        if !found.is_empty() {
            return Ok(found);
        }
        let own = own_program(&self.cfg.data, id, Kind::Chat, exe);
        match !exe.own.is_empty() && std::fs::exists(&own).unwrap() {
            true => Ok(own),
            false => Err(format!("no {id} was found").into()),
        }
    }
}

fn soon<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, T> {
    Box::pin(ready(value))
}

impl Host for Daemon {
    fn life(&self) -> &Life {
        &self.life
    }

    fn clock(&self) -> &Clock {
        &self.clock
    }

    fn logf(&self, line: &str) {
        self.print(json!({"log": line}));
    }

    fn events(&self) -> &dyn Events {
        self
    }

    fn sessions(&self) -> &dyn HostSessions {
        self
    }

    fn files(&self) -> &dyn FileConversations {
        self
    }

    fn terminals(&self) -> &dyn HostTerminals {
        self
    }

    fn records(&self) -> &dyn ServerRecords {
        unimplemented!()
    }

    fn notifications(&self) -> &dyn HostNotifications {
        unimplemented!()
    }

    fn profiles(&self) -> &dyn HostProfiles {
        self
    }

    fn approval_rules(&self) -> &dyn HostApprovalRules {
        self
    }

    fn data_dir(&self) -> &str {
        &self.cfg.data
    }

    fn daemon_socket(&self) -> &str {
        unimplemented!()
    }

    fn spawn_routing_env(&self) -> Vec<String> {
        vec!["ATTN_PLAYS=routing".into()]
    }

    fn plugin_mcp_servers(&self) -> Vec<McpServer> {
        self.now().plugins
    }

    fn setting<'a>(&'a self, setting: &'a Setting) -> BoxFuture<'a, String> {
        let world = self.now();
        let key = &*setting.key;
        if world
            .secrets
            .get(key)
            .is_some_and(|value| !value.is_empty())
        {
            return soon(attn_foundation::setting::SECRET_IN_DATABASE.into());
        }
        soon(world.settings.get(key).cloned().unwrap_or_default())
    }

    fn secret<'a>(
        &'a self,
        _: &'a CancelCtx,
        setting: &'a Setting,
    ) -> BoxFuture<'a, Result<String, Error>> {
        soon(Ok(self
            .now()
            .secrets
            .get(&*setting.key)
            .cloned()
            .unwrap_or_default()))
    }

    fn login_env(&self) -> BoxFuture<'_, Vec<String>> {
        Box::pin(async {
            pausepoint::at(LOGIN_ENV_ASKED).await;
            self.now().login_env
        })
    }

    fn server_tools<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        unimplemented!()
    }

    fn terminal_tools<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        unimplemented!()
    }

    fn chat_tools<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Option<AgentTools>> {
        let tools = self.now().tools.then(|| AgentTools {
            url: "http://127.0.0.1:1/mcp/attn".into(),
            credential: format!("secret-{session}"),
            name: "attn".into(),
            description: "attn's tools".into(),
            instructions: "Use them.".into(),
        });
        soon(tools)
    }

    fn executable_health<'a>(
        &'a self,
        id: &'a str,
        _: Kind,
        exe: &'a Executable,
        offered: bool,
    ) -> BoxFuture<'a, Health> {
        soon(match self.found(id, exe, "") {
            Ok(executable) => Health {
                installation: Installation::Installed,
                offered,
                executable,
                ..Health::default()
            },
            Err(err) => Health {
                installation: Installation::Missing,
                offered,
                reason: err.to_string(),
                ..Health::default()
            },
        })
    }

    fn executable<'a>(
        &'a self,
        id: &'a str,
        _: Kind,
        exe: &'a Executable,
        configured: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>> {
        soon(self.found(id, exe, configured))
    }

    fn invalidate_models<'a>(
        &'a self,
        id: &'a str,
        kind: Option<Kind>,
        profile: &'a str,
    ) -> BoxFuture<'a, ()> {
        let kind = kind.map_or("", |kind| kind.as_str());
        self.say(json!(["models", id, kind, profile]));
        soon(())
    }

    fn machines(&self) -> BoxFuture<'_, Result<Vec<Machine>, Error>> {
        unimplemented!()
    }

    fn call_machine<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: Value,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        unimplemented!()
    }

    fn run_in_shell_tile<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: ShellTile<'a>,
        _: &'a str,
    ) -> BoxFuture<'a, ShellRun> {
        unimplemented!()
    }

    fn listen_agent_socket<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<UnixListener, Error>> {
        unimplemented!()
    }

    fn run_binary<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        args: &'a [&'a str],
        _: &'a [String],
    ) -> BoxFuture<'a, BinaryRun> {
        let asked = args.join(" ");
        self.say(json!(["run", asked]));
        let run = self.now().binaries.get(&asked).cloned();
        let run = run.unwrap_or_else(|| Run {
            err: format!("no answer to {asked}"),
            ..Run::default()
        });
        soon(BinaryRun {
            output: run.output.into(),
            ended: match run.err.is_empty() {
                true => Ok(()),
                false => Err(run.err.into()),
            },
        })
    }

    fn headless<'a>(
        &'a self,
        _: attn_harness::headless::Task,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Arc<dyn OneShot>, Error>> {
        unimplemented!()
    }

    fn register_cron(
        &self,
        kind: &str,
        interval: Duration,
        run_on_start: bool,
        job: CronJob,
    ) -> EnqueueNow {
        self.say(json!([
            "cron",
            kind,
            interval.as_millis() as u64,
            run_on_start
        ]));
        self.crons.lock().insert(kind.into(), job);
        Arc::new(|| Box::pin(ready(())))
    }

    fn register_client_command(&self, _: &str, _: bool, _: ClientCommand) {}

    fn register_socket_command(&self, _: &str, _: SocketCommand) {}

    fn register_catalog_command(&self, _: &str, _: command::Handler) {}

    fn register_profile_snapshot(&self, _: ProfileSnapshot) -> SnapshotChanged {
        Arc::new(|_| Box::pin(ready(())))
    }
}

impl HostApprovalRules for Daemon {
    fn in_scope<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Vec<ApprovalRule>, Error>> {
        soon(Ok(self.now().rules))
    }

    fn keep<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
        scope: &'a str,
        tool: &'a str,
        patterns: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<ApprovalRule>, Error>> {
        self.say(json!(["keep", session, scope, tool, patterns]));
        let rules = &mut self.world.lock().rules;
        let kept: Vec<ApprovalRule> = (rules.len()..)
            .zip(patterns)
            .map(|(n, pattern)| ApprovalRule {
                id: format!("rule-{n}"),
                made_at: String::new(),
                made_in: attn_protocol::SessionID::new(session),
                pattern: pattern.clone(),
                scope: attn_protocol::ApprovalRuleScope::from_wire(scope),
                tool: tool.into(),
            })
            .collect();
        rules.extend(kept.iter().cloned());
        soon(Ok(kept))
    }
}

impl HostProfiles for Daemon {
    fn list(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        soon(Ok(Vec::new()))
    }

    fn resolve<'a>(
        &'a self,
        _: &'a str,
        _: &'a attn_protocol::ProfileRef,
    ) -> BoxFuture<'a, Result<NamedProfile, Error>> {
        unimplemented!()
    }
}

/// A machine that runs no terminals.
impl HostTerminals for Daemon {
    fn live<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        soon(HashSet::new())
    }

    fn local_live<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>> {
        soon(HashSet::new())
    }

    fn start<'a>(&'a self, _: &'a CancelCtx, _: TerminalSpec) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn require_startable<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn adopt<'a>(&'a self, _: &'a CancelCtx, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn owned<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn info<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
    ) -> BoxFuture<'a, Result<Option<TerminalInfo>, Error>> {
        unimplemented!()
    }

    fn kill<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: i32,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn remove<'a>(&'a self, _: &'a CancelCtx, _: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn remove_exited<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        _: Exited,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }
}

impl HostSessions for Daemon {
    fn get<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<Session>> {
        let world = self.now();
        soon((id == self.cfg.session).then(|| Session {
            id: attn_protocol::SessionID::new(id),
            directory: world.dir.into(),
            agent: world.agent,
            kind: attn_protocol::SessionKind::Chat,
            state: attn_protocol::SessionState::from_wire(world.state),
            failure: world.failure.map(attn_protocol::ChatFailureKind::from_wire),
            bot: world.bot,
            ..Session::default()
        }))
    }

    fn list(&self) -> BoxFuture<'_, Vec<Session>> {
        Box::pin(async {
            let session = HostSessions::get(self, &self.cfg.session).await;
            session.into_iter().collect()
        })
    }

    fn refuse_start<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        soon(match self.now().refuses_start {
            none if none.is_empty() => Ok(()),
            why => Err(why.into()),
        })
    }

    fn is_bots_own_chat<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn instructions<'a>(
        &'a self,
        _: &'a str,
        agent_tools: bool,
        launch_map: &'a str,
    ) -> BoxFuture<'a, (String, i64)> {
        let world = self.now();
        let text = match &world.instructions[..] {
            "" => String::new(),
            text => format!("{text}\ntools: {agent_tools}\n{launch_map}"),
        };
        soon((text, world.instructions_version))
    }

    fn instructions_version<'a>(&'a self, _: &'a str) -> BoxFuture<'a, i64> {
        Box::pin(async {
            let log = self.log.as_ref().unwrap();
            let head = log.chat(&self.cfg.session).head().await.unwrap();
            let version = self.now().instructions_version;
            self.compared.send_replace(head.position);
            version
        })
    }

    fn bot_notes<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a str,
        told: BotTold,
    ) -> BoxFuture<'a, (Vec<String>, BotTold)> {
        soon((self.now().bot_notes, told))
    }

    fn remote<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        soon(false)
    }

    fn begin_launch<'a>(
        &'a self,
        id: &'a str,
        owner: &'a str,
        _: &'a str,
        route: &'a str,
    ) -> BoxFuture<'a, ()> {
        self.say(json!(["begin", id, owner, route]));
        soon(())
    }

    fn restore_run<'a>(&'a self, id: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        self.say(json!(["restore", id]));
        soon(())
    }

    fn last_turn<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, u64> {
        soon(0)
    }

    fn holder<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, SessionID> {
        unimplemented!()
    }

    fn stored_conversation<'a>(&'a self, _: &'a str) -> BoxFuture<'a, StoredConversation> {
        unimplemented!()
    }

    fn conversation_owner<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, SessionID> {
        unimplemented!()
    }

    fn resolve<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, Result<SessionID, Error>> {
        unimplemented!()
    }

    fn lifetime<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Option<(ID, Kind, Lifetime)>> {
        unimplemented!()
    }

    fn conversation<'a>(&'a self, _: &'a str) -> BoxFuture<'a, String> {
        unimplemented!()
    }

    fn hidden<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn mirror_label<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn launch_info<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, SessionLaunchInfo> {
        Box::pin(async { SessionLaunchInfo::default() })
    }

    fn reload<'a>(&'a self, _: &'a str, _: u16, _: u16) -> BoxFuture<'a, Result<(), Error>> {
        unimplemented!()
    }

    fn launch_unconfirmed<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn ensure_transcript_watcher<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn stop_hook_reported<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        _: Vec<BackgroundTask>,
        _: i64,
    ) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn finish_usage<'a>(&'a self, _: &'a str) -> BoxFuture<'a, ()> {
        unimplemented!()
    }

    fn primary_terminal<'a>(&'a self, _: &'a str) -> BoxFuture<'a, TerminalID> {
        unimplemented!()
    }

    fn showing(&self, _: &str) -> Option<SessionID> {
        unimplemented!()
    }

    fn channel_up<'a>(&'a self, _: &'a str) -> BoxFuture<'a, bool> {
        unimplemented!()
    }

    fn evidence(&self, _: &str) -> Option<SessionEvidence> {
        unimplemented!()
    }

    fn trace_server_status(&self, _: &str, _: Turn, _: SystemTime) {
        unimplemented!()
    }
}

impl FileConversations for Daemon {
    fn page<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        unimplemented!()
    }

    fn last_reply<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unimplemented!()
    }

    fn window<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        unimplemented!()
    }

    fn activity<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        unimplemented!()
    }

    fn path<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, String> {
        unimplemented!()
    }

    fn check<'a>(
        &'a self,
        _: &'a [ConversationRef],
        _: Resumable,
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        unimplemented!()
    }

    fn ready<'a>(&'a self, _: &'a ConversationRef, _: Resumable) -> BoxFuture<'a, bool> {
        unimplemented!()
    }
}

fn named(from: &Reporter) -> &str {
    match from {
        Reporter::Session(id) => id.as_str(),
        Reporter::Terminal(id) => id.as_str(),
    }
}

fn spent(used: &Usage) -> String {
    format!(
        "{} {} {} {} {} {} {:.9}",
        used.input_tokens,
        used.output_tokens,
        used.cache_read_input_tokens,
        used.cache_write_5m_input_tokens,
        used.cache_write_1h_input_tokens,
        used.unclassified_cache_write_tokens,
        used.reported_cost_usd,
    )
}

impl Events for Daemon {
    fn turn<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        event: TurnEvent,
    ) -> BoxFuture<'a, ()> {
        let mut stop = Vec::new();
        if let Some(stopped) = &event.stop {
            stop = vec![json!(stopped.yielded), json!(stopped.classifies)];
            if let Some(left) = &stopped.left {
                stop.extend([as_json(&left.running), json!(left.pending_cron)]);
            }
        }
        let mut told = json!([
            "turn",
            named(from),
            at != UNIX_EPOCH,
            event.turn as u8,
            event.seq,
            event.restated,
            event.inferred,
            event.status,
            event.detail,
            stop,
            0_i64,
            event.said,
            event.silent
        ]);
        if let Some(kind) = event.failure {
            told.as_array_mut().unwrap().push(json!(kind));
        }
        self.say(told);
        soon(())
    }

    fn compacting<'a>(
        &'a self,
        from: &'a Reporter,
        active: bool,
        trigger: &'a str,
    ) -> BoxFuture<'a, ()> {
        self.say(json!(["compacting", named(from), active, trigger]));
        soon(())
    }

    fn prompt<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        prompt: Prompt,
    ) -> BoxFuture<'a, ()> {
        let Prompt {
            text,
            live,
            history,
            titles,
        } = prompt;
        self.say(json!([
            "prompt",
            named(from),
            at != UNIX_EPOCH,
            text,
            live,
            history,
            titles
        ]));
        soon(())
    }

    fn tool<'a>(&'a self, session: &'a str, used: ToolUse) -> BoxFuture<'a, Result<(), Error>> {
        let (files, prs) = (used.edited_files.join(","), used.pull_requests.join(","));
        self.say(json!(["tool", session, files, prs]));
        soon(Ok(()))
    }

    fn usage<'a>(
        &'a self,
        session: &'a str,
        source: &'a str,
        root: bool,
        observations: Vec<Observation>,
    ) -> BoxFuture<'a, ()> {
        let all = observations.iter();
        let all: Vec<Value> = all
            .map(|of| json!([of.observation_id, of.model, spent(&of.usage)]))
            .collect();
        self.say(json!(["usage", session, source, root, all]));
        soon(())
    }

    fn said<'a>(&'a self, session: &'a str, text: &'a str) -> BoxFuture<'a, ()> {
        self.say(json!(["said", session, text]));
        soon(())
    }

    fn replied<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        self.say(json!(["replied", session]));
        soon(())
    }

    fn named<'a>(&'a self, session: &'a str, title: &'a str) -> BoxFuture<'a, ()> {
        self.say(json!(["named", session, title]));
        soon(())
    }

    fn pick_failure<'a>(
        &'a self,
        session: &'a str,
        failure: Option<attn_harness::chatlog::FailureKind>,
    ) -> BoxFuture<'a, ()> {
        self.say(json!([
            "pick_failure",
            session,
            failure.map(|kind| kind.to_string())
        ]));
        soon(())
    }

    fn moved<'a>(&'a self, from: &'a Reporter, _: Move) -> BoxFuture<'a, Option<Receipt>> {
        self.say(json!(["moved", named(from)]));
        soon(None)
    }

    fn started(&self, _: StartedConversation) -> BoxFuture<'_, Option<Receipt>> {
        self.say(json!(["started"]));
        soon(None)
    }

    fn compaction<'a>(&'a self, session: &'a str, ended: Compaction) -> BoxFuture<'a, ()> {
        let result = ended.result as u8;
        self.say(json!([
            "compaction",
            session,
            ended.input,
            result,
            ended.reason,
            ended.turn_unknown
        ]));
        soon(())
    }

    fn model_called<'a>(
        &'a self,
        session: &'a str,
        at: SystemTime,
        call: ModelCall,
    ) -> BoxFuture<'a, ()> {
        let first = call.first_token.map_or(-1, |took| took.as_millis() as i64);
        self.say(json!([
            "modelCalled",
            session,
            at != UNIX_EPOCH,
            call.provider,
            call.model,
            call.attempt,
            call.answered,
            call.took.as_millis() as i64,
            first,
            spent(&call.usage)
        ]));
        soon(())
    }

    fn returned<'a>(
        &'a self,
        session: &'a str,
        id: &'a str,
        text: &'a str,
        turn: TurnUse,
    ) -> BoxFuture<'a, ()> {
        self.say(json!(["returned", session, id, text, turn as u8]));
        soon(())
    }

    fn settled<'a>(
        &'a self,
        delivery: &'a str,
        ring: InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        self.say(json!(["settled", delivery, ring.address, placed, taken_as]));
        done();
        soon(())
    }

    fn unread<'a>(
        &'a self,
        session: &'a str,
        messages: Vec<attn_protocol::ChatUnreadMessage>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()> {
        self.say(json!(["unread", session, messages]));
        done();
        soon(())
    }

    fn reach<'a>(&'a self, session: &'a str, _: Reach) -> BoxFuture<'a, ()> {
        self.say(json!(["reach", session]));
        soon(())
    }

    fn reloaded<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()> {
        self.say(json!(["reloaded", session]));
        soon(())
    }

    fn pick_turn<'a>(&'a self, _: &'a str) -> BoxFuture<'a, PickTurn> {
        soon(Box::new(()))
    }

    fn left<'a>(
        &'a self,
        _: &'a CancelCtx,
        session: &'a str,
        to: Choice,
    ) -> BoxFuture<'a, Result<(), Error>> {
        self.say(json!(["left", session, as_json(&to)]));
        soon(Ok(()))
    }
}
