use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use attn_protocol::{
    AppPerformanceResultMessage, AskReadMessage, AsksUpdatedMessage, AttachResultMessage,
    AuthorsUpdatedMessage, AutomationStatesMessage, AutomationVersionsMessage,
    AutomationsChangedMessage, BotExchangesMessage, BotMemoryMessage, BotSkillChangeMessage,
    BotSkillsMessage, BotVersionsMessage, BotsUpdatedMessage, ClientHelloMessage,
    CommandErrorMessage, CourierEndedEvent, CrewUpdatedMessage, DraftUpdatedMessage,
    DraftsUpdatedMessage, FsChangedMessage, GardenBedsUpdatedMessage, GardenPlotReadMessage,
    GardenSeedsChangedMessage, GardenSeedsUpdatedMessage, GetScreenSnapshotResultMessage,
    GitHubHostsUpdatedMessage, GitOperationStartedMessage, HarnessCatalogMessage,
    HarnessModelsChangedMessage, HomePathsResult, HomePathsResultMessage, HomeUnreachableMessage,
    InitialStateMessage, InstallCodexUpdateResultMessage, KittyImageResultMessage,
    KittyPlacementsMessage, ModuleDataChangedEvent, ModuleProblemsEvent, ModuleProgramsEvent,
    ModuleRemovedEvent, ModuleSourceEvent, ModuleSourcesEvent, NotificationListResultMessage,
    NotificationsUpdatedMessage, OutpostsUpdatedMessage, PROTOCOL_VERSION, PRsUpdatedMessage,
    PluginsUpdatedMessage, ProfileArrangementChangedMessage, ProfileID, ProfilesChangedMessage,
    PtyDesyncMessage, PtyResizedMessage, QueueOrderUpdatedMessage, QuickCaptureReadMessage,
    QuickCaptureUnreadMessage, RateLimitedMessage, ReposUpdatedMessage, RuntimeRespawnedMessage,
    SessionClosedMessage, SessionExitedMessage, SessionMessagesChangedMessage,
    SessionRegisteredMessage, SessionUnregisteredMessage, SessionsUpdatedMessage,
    SettingsUpdatedMessage, SharedCodexChangedMessage, TerminalBindingsUpdatedMessage,
    UpdateChangedMessage, VentsUpdatedMessage, WorktreeStateChangedEvent, WorktreeSweptEvent,
    go_values,
};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::tungstenite::Message;

use crate::chat::{self, Chat};
use crate::frame::{ChatFrame, Frame};
use crate::liveness::{Check, Heard, Liveness};
use crate::presence::Presence;
use crate::{
    CLIENT_KIND, Clock, Connection, HomeUnreachable, MigrationMarker, Performance, Pulse, Refusal,
    Sight, Slices, Store, SystemProbe, WallClock, setting,
};

const FIRST_RETRY: Duration = Duration::from_secs(1);
const LAST_RETRY: Duration = Duration::from_secs(5);
const CAPABILITIES: [&str; 2] = ["binary_pty_output", "kitty_images"];
const BROWSER_HOST: &str = "browser_host";

/// Where the link hands what it hears about terminals.
pub type TerminalSink = Box<dyn Fn(TerminalEvent) + Send + Sync>;
pub type ReplySink = Box<dyn Fn(Reply) + Send + Sync>;
/// Starts the daemon when it is not running, and returns once it answers, or says why it could
/// not start.
pub type StartDaemon = Arc<dyn Fn() -> Result<(), crate::StartFailure> + Send + Sync>;

/// Which of the daemon's connections a link holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// `/ws`: the app's whole state, from the daemon, or from the home it relays the app to.
    /// This link reads from `/health` whether the daemon relays, and this machine's id.
    #[default]
    Home,
    /// `/ws/machine`: the terminals that run on this machine, from its own daemon, while that
    /// daemon relays the app to a home elsewhere. It writes only `Facts::machine` and hands on
    /// terminal events and replies.
    Machine,
}

impl LinkConfig {
    /// The link to this machine's own daemon beside this one, which reaches the home: the same
    /// daemon, credentials and clocks, its own sinks, and no daemon of its own to start.
    pub fn for_machine(&self, terminals: TerminalSink, replies: ReplySink) -> LinkConfig {
        LinkConfig {
            daemon: self.daemon.clone(),
            reach: Reach::Machine,
            client_token: self.client_token.clone(),
            host_token: self.host_token.clone(),
            instance: self.instance.clone(),
            browser_host: false,
            profile_id: self.profile_id.clone(),
            client_id: format!("{}-machine", self.client_id),
            app_pid: self.app_pid,
            clock: self.clock.clone(),
            wall: self.wall.clone(),
            system: self.system.clone(),
            pulse: self.pulse.clone(),
            terminals,
            replies,
            start_daemon: None,
            migration_marker: None,
            performance: Performance::default(),
        }
    }
}

impl Reach {
    fn path(self) -> &'static str {
        match self {
            Reach::Home => "/ws",
            Reach::Machine => "/ws/machine",
        }
    }
}

pub struct LinkConfig {
    /// The daemon's `host:port`; the link speaks WebSocket on `/ws` and reads `/health`.
    pub daemon: String,
    pub reach: Reach,
    pub client_token: String,
    /// The app's own credential, `<data-dir>/browser-host-token`: with it, and no web origin,
    /// the daemon trusts this client as the attn app.
    pub host_token: Option<String>,
    /// The instance this app was built for, `default` for production.
    pub instance: String,
    /// Whether this client runs browser tiles' pages, so the daemon sends it agents'
    /// `attn browser` actions.
    pub browser_host: bool,
    /// The profile to ask for until the daemon has said which one this client is scoped to.
    pub profile_id: Option<String>,
    pub client_id: String,
    pub app_pid: u32,
    pub clock: Clock,
    /// The clock the person's idle time is read on.
    pub wall: WallClock,
    /// What the computer says of the person, read at each presence report.
    pub system: SystemProbe,
    pub pulse: Pulse,
    /// What the daemon says about terminals, on the link's thread, in arrival order.
    pub terminals: TerminalSink,
    /// Every message that answers a request by its `request_id`, and every `command_error`, on
    /// the link's thread.
    pub replies: ReplySink,
    /// Run before every connection, the first included, so a stopped daemon comes back. Its
    /// failure is shown and retried, and no connection is tried. `None` leaves starting the
    /// daemon to whoever runs it.
    pub start_daemon: Option<StartDaemon>,
    /// Where the daemon leaves `migration-failure.json` when a data migration fails at start.
    /// A failed start that finds the marker stops the link instead of retrying.
    pub migration_marker: Option<std::path::PathBuf>,
    /// What the link answers the daemon's `app_performance_request` with, on its own thread,
    /// so a sample never wakes the window.
    pub performance: Performance,
}

/// A daemon message that names the request it answers.
#[derive(Debug, Clone)]
pub struct Reply {
    /// Empty for a `command_error`, which names only its command.
    pub request_id: String,
    pub event: String,
    pub body: serde_json::Value,
}

impl Reply {
    /// The reply as the protocol type its event names.
    pub fn parse<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        serde_json::from_value(self.body.clone())
            .inspect_err(|why| eprintln!("attn-app: dropped an unreadable {}: {why}", self.event))
            .ok()
    }
}

/// A terminal's output and the daemon's answers about it, plus the connection's start and
/// end: a terminal attachment lasts only as long as the connection that made it.
#[derive(Debug, Clone)]
pub enum TerminalEvent {
    Frame(Frame),
    Attached(Box<AttachResultMessage>),
    Resized(PtyResizedMessage),
    Placements(KittyPlacementsMessage),
    ImageResult(KittyImageResultMessage),
    Snapshot(GetScreenSnapshotResultMessage),
    Desync(PtyDesyncMessage),
    Respawned(RuntimeRespawnedMessage),
    Exited(SessionExitedMessage),
    /// The agent's messages changed, so marks on them are found again.
    MessagesChanged(SessionMessagesChangedMessage),
}

/// Where the link's thread waits, for a caller that needs to know the link has nothing left
/// to do until the daemon or the clock moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parked {
    Busy,
    /// Reading the socket, and waking at this time to report presence again or to check that
    /// the daemon still answers.
    Reading(Duration),
    Until(Duration),
    Stopped,
}

/// What the link has exchanged with the daemon on its current connection. `connection`
/// counts the WebSocket connections the link has opened, and the counts start over with each.
/// `sent` counts commands as they are handed over, the hello included, before they reach the
/// socket, and the link's pings as they are written; `received` counts messages once applied,
/// pongs, and the daemon's hang-up once seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Traffic {
    pub connection: u64,
    pub sent: u64,
    pub received: u64,
    pub parked: Parked,
}

#[derive(Debug)]
pub struct NotConnected;

impl std::fmt::Display for NotConnected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the daemon is not connected")
    }
}

struct State {
    traffic: Traffic,
    outbox: Option<mpsc::UnboundedSender<String>>,
    presence: Presence,
}

struct Shared {
    state: Mutex<State>,
    network: watch::Sender<()>,
    pulse: Pulse,
    clock: Clock,
    wall: WallClock,
    system: SystemProbe,
    store: Store,
    client_id: String,
    daemon: String,
}

impl Shared {
    fn count(&self, f: impl FnOnce(&mut Traffic)) {
        f(&mut self.state.lock().traffic);
        self.pulse.beat();
    }

    /// Sends what chats said to send. One lost with a closing connection is sent again on the
    /// next, as the chat watches again from what it holds.
    fn send_chats(&self, commands: Vec<chat::Command>) {
        for command in commands {
            let _ = self.send(serde_json::to_string(&command).expect("a chat command serializes"));
        }
    }

    fn send(&self, text: String) -> Result<(), NotConnected> {
        let mut state = self.state.lock();
        let outbox = state.outbox.as_ref().ok_or(NotConnected)?;
        outbox.send(text).map_err(|_| NotConnected)?;
        state.traffic.sent += 1;
        drop(state);
        self.pulse.beat();
        Ok(())
    }

    /// Reports presence on the open connection when `news` says what changed is worth it.
    fn report_presence(&self, news: impl FnOnce(&mut Presence, i64, Duration) -> bool) {
        let (now_ms, now) = (self.wall.now_ms(), self.clock.now());
        let mut state = self.state.lock();
        if !news(&mut state.presence, now_ms, now) || state.outbox.is_none() {
            return;
        }
        let Some(report) = state.presence.report(now_ms, now, &self.system) else {
            return;
        };
        drop(state);
        let _ = self.send(report);
    }

    fn presence_due(&self) -> Option<Duration> {
        self.state.lock().presence.due()
    }

    /// Opens a connection whose first command is `hello`: the outbox is handed to senders
    /// only once the hello is in it, so nothing reaches the daemon ahead of it.
    fn open(&self, outbox: mpsc::UnboundedSender<String>, hello: String) {
        outbox
            .send(hello)
            .expect("the session holds the outbox's receiver");
        let mut state = self.state.lock();
        let connection = state.traffic.connection + 1;
        state.traffic = Traffic {
            connection,
            sent: 1,
            received: 0,
            parked: Parked::Busy,
        };
        state.outbox = Some(outbox);
        drop(state);
        self.pulse.beat();
    }

    fn close(&self) -> bool {
        let mut state = self.state.lock();
        let was_open = state.outbox.take().is_some();
        state.presence.disconnected();
        was_open
    }
}

/// Sends commands to the daemon on the link it came from. The default one belongs to no link
/// and is never connected.
#[derive(Clone, Default)]
pub struct Commands(Option<Arc<Shared>>);

impl Commands {
    /// The address of the daemon the link connects to, such as `127.0.0.1:9849`.
    pub fn daemon(&self) -> Option<&str> {
        self.0.as_ref().map(|shared| shared.daemon.as_str())
    }

    pub fn send(&self, command: &impl Serialize) -> Result<(), NotConnected> {
        let shared = self.0.as_ref().ok_or(NotConnected)?;
        shared.send(serde_json::to_string(command).expect("a protocol command serializes"))
    }

    /// Shows the chat of `session`: what the app holds of it at once, then what its courier
    /// carries, and its older rows read in the background until the app holds it whole.
    pub fn open_chat(&self, session: &str) {
        let Some(shared) = &self.0 else { return };
        let courier = format!("{}/{session}", shared.client_id);
        let commands = shared.store.change_chats(|chats| {
            let chat = chats
                .entry(session.to_owned())
                .or_insert_with(|| Arc::new(Chat::new(session.to_owned(), courier)));
            let commands = Arc::make_mut(chat).open();
            (!commands.is_empty(), commands)
        });
        shared.send_chats(commands);
    }

    /// Reads the calls work row `work` of the chat of `session` stands for, and again each time
    /// the row changes; the chat holds them for as long as the app runs.
    pub fn unfold_work(&self, session: &str, work: &str) {
        let Some(shared) = &self.0 else { return };
        let commands = shared.store.change_chats(|chats| {
            let Some(chat) = chats.get_mut(session) else {
                return (false, Vec::new());
            };
            let command = Arc::make_mut(chat).unfold(work);
            (command.is_some(), command.into_iter().collect())
        });
        shared.send_chats(commands);
    }

    /// Shows the branch of the chat of `session` that ends with `place`, or for `None` the chat's
    /// own again. The chat itself stays where it is.
    pub fn look_at(&self, session: &str, place: Option<i64>) {
        let Some(shared) = &self.0 else { return };
        let commands = shared.store.change_chats(|chats| {
            let Some(chat) = chats.get_mut(session) else {
                return (false, Vec::new());
            };
            (true, Arc::make_mut(chat).look(place))
        });
        shared.send_chats(commands);
    }

    /// Stops carrying the chat of `session`; the app keeps what it holds of it.
    pub fn close_chat(&self, session: &str) {
        let Some(shared) = &self.0 else { return };
        let commands = shared.store.change_chats(|chats| {
            let Some(chat) = chats.get_mut(session) else {
                return (false, Vec::new());
            };
            let shown = chat.live().clone();
            let commands = Arc::make_mut(chat).close();
            (chat.live() != &shown, commands)
        });
        shared.send_chats(commands);
    }

    /// Tells the daemon what the person sees of the app, now if it changed or this connection
    /// has had no report yet, and on every heartbeat after.
    pub fn see(&self, sight: Sight) {
        if let Some(shared) = &self.0 {
            shared.report_presence(|presence, _, _| presence.see(sight));
        }
    }

    /// The person gave the app an input: the daemon's next report says they are not idle.
    pub fn heard_input(&self) {
        if let Some(shared) = &self.0 {
            shared.report_presence(|presence, now_ms, _| presence.heard_input(now_ms));
        }
    }

    /// The system says the network changed: the link asks the daemon at once whether it still
    /// answers, and reconnects when no answer comes within [`crate::liveness::DEADLINE`].
    pub fn network_changed(&self) {
        if let Some(shared) = &self.0 {
            shared.count(|t| {
                if let Parked::Reading(_) = t.parked {
                    t.parked = Parked::Busy;
                }
                shared.network.send_replace(());
            });
        }
    }
}

/// The connection to the daemon, on a thread of its own. Dropping it closes the connection
/// and joins the thread.
pub struct Link {
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    thread: Option<JoinHandle<()>>,
}

impl Link {
    pub fn start(config: LinkConfig, store: Store) -> Link {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                traffic: Traffic {
                    connection: 0,
                    sent: 0,
                    received: 0,
                    parked: Parked::Busy,
                },
                outbox: None,
                presence: Presence::default(),
            }),
            network: watch::Sender::new(()),
            pulse: config.pulse.clone(),
            clock: config.clock.clone(),
            wall: config.wall.clone(),
            system: config.system.clone(),
            store: store.clone(),
            client_id: config.client_id.clone(),
            daemon: config.daemon.clone(),
        });
        let (stop, stopped) = watch::channel(false);
        let task = Task {
            config,
            store,
            shared: shared.clone(),
            stopped,
        };
        let thread = std::thread::Builder::new()
            .name("attn-daemon-link".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("the link's runtime");
                runtime.block_on(task.run());
            })
            .expect("the link's thread");
        Link {
            shared,
            stop,
            thread: Some(thread),
        }
    }

    /// Hands a command to the open connection. A command handed over as the connection drops
    /// is lost with it, as on any socket; the daemon's next `initial_state` says what holds.
    pub fn send(&self, command: &impl Serialize) -> Result<(), NotConnected> {
        self.commands().send(command)
    }

    /// A handle that sends commands on this link, for a window that outlives no link.
    pub fn commands(&self) -> Commands {
        Commands(Some(self.shared.clone()))
    }

    pub fn traffic(&self) -> Traffic {
        self.shared.state.lock().traffic
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct Task {
    config: LinkConfig,
    store: Store,
    shared: Arc<Shared>,
    stopped: watch::Receiver<bool>,
}

enum Ended {
    Lost {
        greeted: bool,
    },
    /// The daemon said its home is unreachable, then closed the connection as its dial changed.
    Away,
    Refused(Refusal),
    Stopped,
}

#[derive(Deserialize)]
struct Header {
    #[serde(default)]
    event: String,
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    probe_id: Option<String>,
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    protocol_version: Option<String>,
}

/// The request id under which a `list_plugins` waits for its answer.
pub const LIST_PLUGINS: &str = "list_plugins";

/// The request id under which a plugin command waits for the `plugin_action_result` that
/// names its `action`: `install`, `reload`, `update`, `remove` or `set_priority`.
pub fn plugin_action(action: &str) -> String {
    format!("plugin_action:{action}")
}

/// The id a pull request action is answered under: the daemon answers `approve_pr` and
/// `merge_pr` by the action and the pull request, not by a request id.
pub fn pr_action_id(action: &str, pr: &str) -> String {
    format!("{action}:{pr}")
}

/// The id `set_session_context_window_cap` is answered under: its answer names the session,
/// not a request id.
pub fn context_cap_id(session: &str) -> String {
    format!("context_cap:{session}")
}

/// The id `refresh_prs` is answered under: its answer carries no request id, so refreshes in
/// flight share it.
pub const REFRESH_PRS_ID: &str = "refresh_prs";

/// The id `fetch_pr_details` is answered under: its answer carries no request id.
pub const FETCH_PR_DETAILS_ID: &str = "fetch_pr_details";

/// The id a live document's own messages come under: `live_doc_ops`, `live_doc_refused` and the
/// snapshot a rename sends, which answer no request and name their document and client instead.
pub const LIVE_DOC_ID: &str = "live_doc";

impl Header {
    /// The request this message answers: its `request_id`, for `spawn_result`,
    /// `rename_result` and `reload_session_result` the session id the request named, for
    /// `session_context_window_cap_result` [`context_cap_id`] of the session it names, for
    /// `pty_input_probe_result` the input's `probe_id`, and for `pr_action_result`, `refresh_prs_result` and
    /// `fetch_pr_details_result` the ids above, and for a live document's own messages
    /// [`LIVE_DOC_ID`]. The plugin commands carry no id:
    /// `plugins_updated` answers `list_plugins` as [`LIST_PLUGINS`], and
    /// `plugin_action_result` answers its action as [`plugin_action`] names it. The arrangement a spawn changes carries
    /// that id too, ahead of `spawn_result`, and answers nothing.
    fn answers(&self) -> Option<String> {
        match self.event.as_str() {
            "spawn_result" | "rename_result" | "reload_session_result" => self.id.clone(),
            "plugins_updated" => Some(LIST_PLUGINS.into()),
            "plugin_action_result" => self.action.as_deref().map(plugin_action),
            "session_context_window_cap_result" => self.session_id.as_deref().map(context_cap_id),
            "pty_input_probe_result" => self.probe_id.clone(),
            "pr_action_result" => Some(pr_action_id(self.action.as_deref()?, self.id.as_deref()?)),
            "refresh_prs_result" => Some(REFRESH_PRS_ID.to_owned()),
            "fetch_pr_details_result" => Some(FETCH_PR_DETAILS_ID.to_owned()),
            "live_doc_ops" | "live_doc_refused" | "doc_collab_changed" | "doc_block_ops"
            | "doc_block_refused" => Some(LIVE_DOC_ID.to_owned()),
            "live_doc_snapshot" | "doc_block_snapshot" => Some(
                self.request_id
                    .clone()
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| LIVE_DOC_ID.to_owned()),
            ),
            "profile_arrangement_changed" => None,
            _ => self.request_id.clone(),
        }
    }
}

impl Task {
    async fn run(self) {
        let mut stopped = self.stopped.clone();
        let mut retry = FIRST_RETRY;
        loop {
            let start_failed = tokio::select! {
                failed = self.start_daemon() => failed,
                _ = stopped.wait_for(|stop| *stop) => return,
            };
            if start_failed.is_some()
                && let Some(marker) = self.migration_failed()
            {
                return self
                    .refuse(Refusal::MigrationFailed(marker), &mut stopped)
                    .await;
            }
            let mut away = false;
            let mut closed = false;
            if start_failed.is_none() {
                let ended = tokio::select! {
                    ended = self.session() => ended,
                    _ = stopped.wait_for(|stop| *stop) => Ended::Stopped,
                };
                closed = self.shared.close();
                if self.config.reach == Reach::Machine {
                    self.store.set_machine_connected(false);
                }
                self.config
                    .performance
                    .record(false, self.config.clock.now());
                match ended {
                    Ended::Stopped => {
                        if closed && self.config.reach == Reach::Home {
                            self.store.home_closed(None);
                        }
                        return;
                    }
                    Ended::Refused(_) if self.config.reach == Reach::Machine => {
                        self.park(Parked::Stopped);
                        let _ = stopped.wait_for(|stop| *stop).await;
                        return;
                    }
                    Ended::Refused(refusal) => {
                        if closed && self.config.reach == Reach::Home {
                            self.store.home_closed(Some(Connection::Refused(refusal)));
                            self.park(Parked::Stopped);
                            let _ = stopped.wait_for(|stop| *stop).await;
                            return;
                        }
                        return self.refuse(refusal, &mut stopped).await;
                    }
                    Ended::Away => {
                        away = true;
                        retry = FIRST_RETRY;
                    }
                    Ended::Lost { greeted } => {
                        if greeted {
                            retry = FIRST_RETRY;
                        }
                    }
                }
            }
            if self.config.reach == Reach::Home {
                let next = (!away).then_some(Connection::Reconnecting { start_failed });
                if closed {
                    self.store.home_closed(next);
                } else if let Some(connection) = next {
                    self.store.set_connection(connection);
                }
            }
            let at = self.config.clock.now() + retry;
            self.park(Parked::Until(at));
            tokio::select! {
                () = self.config.clock.sleep_until(at) => {}
                _ = stopped.wait_for(|stop| *stop) => return,
            }
            self.park(Parked::Busy);
            retry = (retry * 3 / 2).min(LAST_RETRY);
        }
    }

    /// Why the daemon could not be started, when it could not. The start runs on a thread of
    /// its own, so a link stopped meanwhile does not wait for it.
    async fn start_daemon(&self) -> Option<crate::StartFailure> {
        let start = self.config.start_daemon.clone()?;
        let (started, result) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("attn-daemon-start".into())
            .spawn(move || {
                let _ = started.send(start());
            })
            .expect("the daemon start's thread");
        result
            .await
            .unwrap_or_else(|_| Err(crate::StartFailure::plain("starting the daemon panicked")))
            .err()
    }

    /// Shows `refusal` and stops trying until the link is stopped.
    async fn refuse(&self, refusal: Refusal, stopped: &mut watch::Receiver<bool>) {
        self.store.set_connection(Connection::Refused(refusal));
        self.park(Parked::Stopped);
        let _ = stopped.wait_for(|stop| *stop).await;
    }

    fn migration_failed(&self) -> Option<MigrationMarker> {
        MigrationMarker::read(self.config.migration_marker.as_deref()?)
    }

    fn park(&self, parked: Parked) {
        self.shared.count(|t| t.parked = parked);
    }

    /// Parks reading until `wake` unless a network change waits to be handled, deciding under
    /// the lock [`Commands::network_changed`] takes, so the link never shows itself reading past
    /// a change it has not handled.
    fn park_reading(&self, wake: Duration, network: &watch::Receiver<()>) {
        self.shared.count(|t| {
            t.parked = match network.has_changed() {
                Ok(true) => Parked::Busy,
                _ => Parked::Reading(wake),
            };
        });
    }

    async fn session(&self) -> Ended {
        let (_watching, mut relays) = self.relays();
        if self.config.reach == Reach::Machine && relays.wait_for(|relays| *relays).await.is_err() {
            return Ended::Stopped;
        }
        if let Ok(health) = self.health().await {
            if health.instance != self.config.instance {
                return Ended::Refused(Refusal::InstanceMismatch {
                    app: self.config.instance.clone(),
                    daemon: health.instance,
                });
            }
            if self.config.reach == Reach::Home {
                self.store.set_machine(health.machine_id, health.home);
            }
        }
        let url = format!("ws://{}{}", self.config.daemon, self.config.reach.path());
        let Ok(stream) = TcpStream::connect(&self.config.daemon).await else {
            return Ended::Lost { greeted: false };
        };
        let _ = stream.set_nodelay(true);
        let stream = Heard::new(stream, self.config.clock.clone());
        let heard = stream.last();
        let Ok((socket, _)) =
            tokio_tungstenite::client_async_with_config(url, stream, Some(socket_config())).await
        else {
            return Ended::Lost { greeted: false };
        };
        let (mut write, mut read) = socket.split();
        let (outbox, mut commands) = mpsc::unbounded_channel();
        let hello = serde_json::to_string(&self.hello()).expect("client_hello serializes");
        self.shared.open(outbox, hello);
        let mut network = self.shared.network.subscribe();
        let mut liveness = Liveness::default();
        let mut greeted = false;
        let mut away = false;
        let lost = |greeted: bool, away: bool| {
            if away {
                Ended::Away
            } else {
                Ended::Lost { greeted }
            }
        };
        loop {
            let alive_due = liveness.due(heard.at());
            let wake = self
                .shared
                .presence_due()
                .map_or(alive_due, |presence| presence.min(alive_due));
            self.park_reading(wake, &network);
            tokio::select! {
                Ok(()) = relays.changed(), if self.config.reach == Reach::Machine => {
                    if !*relays.borrow_and_update() {
                        let _ = write.close().await;
                        return lost(greeted, away);
                    }
                }
                Ok(()) = network.changed() => {
                    self.park(Parked::Busy);
                    if liveness.ask_now(heard.at(), self.config.clock.now())
                        && self.ping(&mut write).await.is_err()
                    {
                        return lost(greeted, away);
                    }
                }
                () = self.config.clock.sleep_until(wake) => {
                    self.park(Parked::Busy);
                    match liveness.check(heard.at(), self.config.clock.now()) {
                        Check::Wait => {}
                        Check::Ping => {
                            if self.ping(&mut write).await.is_err() {
                                return lost(greeted, away);
                            }
                        }
                        Check::Lost => {
                            eprintln!("attn-app: the daemon stopped answering, so the link reconnects");
                            return lost(greeted, away);
                        }
                    }
                    self.shared.report_presence(|presence, _, now| {
                        presence.due().is_some_and(|due| due <= now)
                    });
                }
                message = read.next() => {
                    self.park(Parked::Busy);
                    let refusal = match message {
                        Some(Ok(Message::Text(text))) => self.apply(text.as_str(), &mut greeted, &mut away),
                        Some(Ok(Message::Binary(bytes))) => {
                            match ChatFrame::decode(&bytes) {
                                Some(Ok(frame)) => self.apply_chat_frame(frame),
                                Some(Err(why)) => eprintln!("attn-app: dropped {why}"),
                                None => match Frame::decode(&bytes) {
                                    Ok(frame) => (self.config.terminals)(TerminalEvent::Frame(frame)),
                                    Err(why) => eprintln!("attn-app: dropped {why}"),
                                },
                            }
                            None
                        }
                        Some(Ok(Message::Pong(_))) => None,
                        Some(Ok(Message::Ping(_) | Message::Frame(_))) => continue,
                        Some(Ok(Message::Close(_)) | Err(_)) | None => {
                            self.shared.count(|t| t.received += 1);
                            return lost(greeted, away);
                        }
                    };
                    self.shared.count(|t| t.received += 1);
                    if let Some(refusal) = refusal {
                        let _ = write.close().await;
                        return Ended::Refused(refusal);
                    }
                }
                Some(command) = commands.recv() => {
                    if write.send(Message::text(command)).await.is_err() {
                        return lost(greeted, away);
                    }
                }
            }
        }
    }

    async fn ping(
        &self,
        write: &mut (impl SinkExt<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin),
    ) -> Result<(), tokio_tungstenite::tungstenite::Error> {
        self.shared.count(|t| t.sent += 1);
        write.send(Message::Ping(Default::default())).await
    }

    /// Whether the daemon on the app's port relays the app to its home, as the home link last
    /// read it, kept current for as long as the receiver lives.
    fn relays(&self) -> (crate::Subscription, watch::Receiver<bool>) {
        let (tell, relays) = watch::channel(false);
        let watching = self.store.subscribe(Slices::MACHINE, move |facts, _| {
            tell.send_replace(facts.machine.home.is_some());
        });
        (watching, relays)
    }

    fn hello(&self) -> ClientHelloMessage {
        let selected = self.store.facts().profiles.selected.clone();
        ClientHelloMessage {
            client_kind: CLIENT_KIND.into(),
            version: format!("protocol-{PROTOCOL_VERSION}"),
            capabilities: CAPABILITIES
                .iter()
                .chain(self.config.browser_host.then_some(&BROWSER_HOST))
                .map(|c| c.to_string())
                .collect(),
            client_token: Some(self.config.client_token.clone()),
            browser_host_token: self.config.host_token.clone(),
            client_id: Some(self.config.client_id.clone()),
            profile_id: if selected.is_empty() {
                self.config.profile_id.as_ref().map(ProfileID::new)
            } else {
                Some(ProfileID::new(selected))
            },
            app_pid: Some(i64::from(self.config.app_pid)),
            ..ClientHelloMessage::new()
        }
    }

    fn follow_analytics(&self, settings: Option<&BTreeMap<String, String>>) {
        if let Some(settings) = settings {
            self.config.performance.record(
                setting::on(settings, "analytics.enabled"),
                self.config.clock.now(),
            );
        }
    }

    fn apply_chat_frame(&self, frame: ChatFrame) {
        match frame {
            ChatFrame::Courier {
                courier,
                n,
                fresh,
                deflated,
            } => {
                let commands = self.store.change_chats(|chats| {
                    let Some(chat) = chats.values_mut().find(|chat| chat.courier_id() == courier)
                    else {
                        return (false, Vec::new());
                    };
                    (true, Arc::make_mut(chat).deliver(n, fresh, &deflated))
                });
                self.shared.send_chats(commands);
            }
            ChatFrame::Rows { request, deflated } => {
                if request.starts_with(chat::READ_PREFIX) {
                    self.read_chat(&request, Some(&deflated));
                    return;
                }
                let body = match chat::inflated(&deflated) {
                    Some(page) => serde_json::json!({"success": true, "page": page}),
                    None => serde_json::json!({"error": "the daemon's answer could not be read"}),
                };
                (self.config.replies)(Reply {
                    request_id: request,
                    event: "chat_page".into(),
                    body,
                });
            }
        }
    }

    fn read_chat(&self, request: &str, deflated: Option<&[u8]>) {
        let commands = self.store.change_chats(|chats| {
            let Some(chat) = chats.values_mut().find(|chat| chat.asked(request)) else {
                return (false, Vec::new());
            };
            (true, Arc::make_mut(chat).read(request, deflated))
        });
        self.shared.send_chats(commands);
    }

    fn apply(&self, text: &str, greeted: &mut bool, away: &mut bool) -> Option<Refusal> {
        let Ok(header) = serde_json::from_str::<Header>(text) else {
            eprintln!("attn-app: dropped a daemon message that is not a JSON object");
            return None;
        };
        if self.config.reach == Reach::Machine {
            self.apply_machine(&header, text, greeted);
            return None;
        }
        if header.event == "app_performance_request" {
            if let Some(performance) = self.config.performance.take(self.config.clock.now()) {
                let _ = self.shared.send(
                    serde_json::to_string(&AppPerformanceResultMessage {
                        request_id: header.request_id.unwrap_or_default(),
                        performance,
                        ..AppPerformanceResultMessage::new()
                    })
                    .expect("app_performance_result serializes"),
                );
            }
            return None;
        }
        let request_id = header.answers().filter(|id| !id.is_empty());
        if header.event == "chat_rows_result"
            && let Some(request) = request_id
                .as_deref()
                .filter(|id| id.starts_with(chat::READ_PREFIX))
        {
            self.read_chat(request, None);
            return None;
        }
        if (request_id.is_some() || header.event == "command_error")
            && let Ok(body) = serde_json::from_str(text)
        {
            (self.config.replies)(Reply {
                request_id: request_id.unwrap_or_default(),
                event: header.event.clone(),
                body,
            });
        }
        match header.event.as_str() {
            "initial_state" => {
                if let Some(daemon) = header
                    .protocol_version
                    .filter(|v| !v.is_empty() && v != PROTOCOL_VERSION)
                {
                    return Some(Refusal::ProtocolMismatch {
                        app: PROTOCOL_VERSION.into(),
                        daemon,
                    });
                }
                let state: InitialStateMessage = match serde_json::from_str(text) {
                    Ok(state) => state,
                    Err(why) => {
                        eprintln!("attn-app: dropped an unreadable initial_state: {why}");
                        return None;
                    }
                };
                let reconnected = !std::mem::replace(greeted, true);
                self.follow_analytics(state.settings.as_ref());
                self.store.apply_initial_state(state);
                if reconnected {
                    let commands = self.store.change_chats(|chats| {
                        let commands: Vec<_> = chats
                            .values_mut()
                            .flat_map(|chat| Arc::make_mut(chat).reconnected())
                            .collect();
                        (!commands.is_empty(), commands)
                    });
                    self.shared.send_chats(commands);
                }
                None
            }
            "courier_ended" => {
                let message: CourierEndedEvent = parse(&header.event, text)?;
                self.store.change_chats(|chats| {
                    let Some(chat) = chats
                        .values_mut()
                        .find(|chat| chat.courier_id() == message.courier)
                    else {
                        return (false, ());
                    };
                    (
                        true,
                        Arc::make_mut(chat).ended(message.reason, message.outpost),
                    )
                });
                None
            }
            "terminal_bindings_updated" => {
                let message: TerminalBindingsUpdatedMessage = parse(&header.event, text)?;
                self.store.set_held_terminals(message.terminal_bindings);
                None
            }
            "desktop_tile_content" => {
                self.store.set_tile_content(parse(&header.event, text)?);
                None
            }
            "settings_updated" => {
                let message: SettingsUpdatedMessage = parse(&header.event, text)?;
                self.follow_analytics(message.settings.as_ref());
                if let Some(settings) = message.settings {
                    self.store
                        .set_settings(message.profile_id.map(ProfileID::into_inner), settings);
                }
                None
            }
            "profile_arrangement_changed" => {
                let message: ProfileArrangementChangedMessage = parse(&header.event, text)?;
                self.store.apply_arrangement(
                    message.profile,
                    message.desktops,
                    message.moved_leaves.unwrap_or_default(),
                );
                None
            }
            "garden_seeds_updated" => {
                let message: GardenSeedsUpdatedMessage = parse(&header.event, text)?;
                self.store.set_garden(
                    message.profile_id.into_inner(),
                    message.seeds,
                    message.total,
                    message.beds,
                    message.closed_counts,
                );
                None
            }
            "garden_beds_updated" => {
                let message: GardenBedsUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_garden_beds(message.profile_id.into_inner(), message.beds);
                None
            }
            "garden_seeds_changed" => {
                let message: GardenSeedsChangedMessage = parse(&header.event, text)?;
                self.store.change_garden(
                    message.profile_id.into_inner(),
                    message.order,
                    message.seeds,
                    message.total,
                    message.closed_counts,
                    message.touched.unwrap_or_default(),
                );
                None
            }
            "github_hosts_updated" => {
                let message: GitHubHostsUpdatedMessage = parse(&header.event, text)?;
                self.store.set_github(crate::store::GitHub {
                    hosts: message.github_hosts,
                    polling_off_reason: message.github_polling_off_reason.filter(|r| !r.is_empty()),
                });
                None
            }
            "notifications_updated" => {
                let m: NotificationsUpdatedMessage = parse(&header.event, text)?;
                self.store.count_notifications(
                    count(m.unread_count),
                    count(m.unread_critical_count),
                    m.critical_title,
                    true,
                );
                None
            }
            "notification_list_result" => {
                let m: NotificationListResultMessage = parse(&header.event, text)?;
                if m.success {
                    self.store.count_notifications(
                        count(m.unread_count),
                        count(m.unread_critical_count),
                        m.critical_title,
                        false,
                    );
                }
                None
            }
            "plugins_updated" => {
                let message: PluginsUpdatedMessage = parse(&header.event, text)?;
                self.store.set_plugins(crate::store::Plugins {
                    plugins: message.plugins,
                    issues: message.issues.unwrap_or_default(),
                });
                None
            }
            "shared_codex_changed" => {
                let message: SharedCodexChangedMessage = parse(&header.event, text)?;
                self.store
                    .set_shared_codex(message.profile_id.into_inner(), message.shared_codex);
                None
            }
            "install_codex_update_result" => {
                let message: InstallCodexUpdateResultMessage = parse(&header.event, text)?;
                if message.profile_id.as_str() == self.store.facts().profiles.selected {
                    self.store
                        .set_shared_codex(message.profile_id.into_inner(), message.shared_codex);
                }
                None
            }
            "harness_catalog" => {
                let message: HarnessCatalogMessage = parse(&header.event, text)?;
                self.store.set_harnesses(message.harnesses);
                None
            }
            "harness_models_changed" => {
                let message: HarnessModelsChangedMessage = parse(&header.event, text)?;
                self.store
                    .harness_models_changed(message.harness, message.kind.as_str().to_owned());
                None
            }
            "outposts_updated" => {
                let message: OutpostsUpdatedMessage = parse(&header.event, text)?;
                let reachable: Vec<String> = message
                    .outposts
                    .iter()
                    .filter(|outpost| outpost.reach == attn_protocol::OutpostReach::Reachable)
                    .map(|outpost| outpost.id.clone())
                    .collect();
                self.store
                    .set_outposts(message.outposts, message.home_name, message.home_groups);
                let commands = self.store.change_chats(|chats| {
                    let commands: Vec<_> = chats
                        .values_mut()
                        .filter(|chat| chat.returns_with(&reachable))
                        .flat_map(|chat| Arc::make_mut(chat).watch_again())
                        .collect();
                    (!commands.is_empty(), commands)
                });
                self.shared.send_chats(commands);
                None
            }
            "phones_updated" => {
                self.store.set_phones(parse(&header.event, text)?);
                None
            }
            "module_source" => {
                self.store
                    .set_module(parse::<ModuleSourceEvent>(&header.event, text)?);
                None
            }
            "module_sources" => {
                self.store
                    .set_modules(parse::<ModuleSourcesEvent>(&header.event, text)?);
                None
            }
            "module_data_changed" => {
                self.store
                    .change_module_data(parse::<ModuleDataChangedEvent>(&header.event, text)?);
                None
            }
            "module_programs" => {
                self.store
                    .set_module_programs(parse::<ModuleProgramsEvent>(&header.event, text)?);
                None
            }
            "module_problems" => {
                self.store
                    .set_module_problems(parse::<ModuleProblemsEvent>(&header.event, text)?);
                None
            }
            "module_removed" => {
                let message: ModuleRemovedEvent = parse(&header.event, text)?;
                self.store
                    .remove_module(message.profile_id.as_str(), &message.module);
                None
            }
            "crew_updated" => {
                let message: CrewUpdatedMessage = parse(&header.event, text)?;
                self.store.set_crew(message.members);
                None
            }
            "bots_updated" => {
                let message: BotsUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_bots(message.profile_id.as_str(), message.bots);
                None
            }
            "ask_read" => {
                let message: AskReadMessage = parse(&header.event, text)?;
                self.store.set_ask_read(message.ask_id, message.ask);
                None
            }
            "garden_plot_read" => {
                let message: GardenPlotReadMessage = parse(&header.event, text)?;
                self.store.set_plot_read(message);
                None
            }
            "bot_versions" => {
                let message: BotVersionsMessage = parse(&header.event, text)?;
                self.store.set_bot_versions(message.bot, message.versions);
                None
            }
            "bot_exchanges" => {
                let message: BotExchangesMessage = parse(&header.event, text)?;
                (self.store).set_bot_exchanges(message.exchanges);
                None
            }
            "bot_memory" => {
                let message: BotMemoryMessage = parse(&header.event, text)?;
                self.store.set_bot_memory(message.bot, message.facts);
                None
            }
            "bot_skills" => {
                let message: BotSkillsMessage = parse(&header.event, text)?;
                self.store.set_bot_skills(message.bot, message.skills);
                None
            }
            "bot_skill_change" => {
                let message: BotSkillChangeMessage = parse(&header.event, text)?;
                let asked = crate::store::SkillChangeRef {
                    bot: message.bot,
                    skill: message.skill,
                    version: message.version,
                };
                self.store.set_bot_skill_change(asked, message.change);
                None
            }
            "home_paths_result" => {
                let message: HomePathsResultMessage = parse(&header.event, text)?;
                self.store.set_home_paths(HomePathsResult {
                    paths: message.paths,
                    fix_seed: message.fix_seed,
                });
                None
            }
            "quick_capture_read" => {
                let message: QuickCaptureReadMessage = parse(&header.event, text)?;
                self.store
                    .set_capture_read(message.capture_id, Some(message.read_at));
                None
            }
            "quick_capture_unread" => {
                let message: QuickCaptureUnreadMessage = parse(&header.event, text)?;
                self.store.set_capture_read(message.capture_id, None);
                None
            }
            "senders_updated" => {
                self.store.set_senders(parse(&header.event, text)?);
                None
            }
            "asks_updated" => {
                let message: AsksUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_asks(message.profile_id.as_str(), message.asks);
                None
            }
            "queue_order_updated" => {
                let message: QueueOrderUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_queue_order(message.profile_id.as_str(), message.queue_order);
                None
            }
            "draft_updated" => {
                let message: DraftUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_draft(message.profile_id.as_str(), message.draft);
                None
            }
            "drafts_updated" => {
                let message: DraftsUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_drafts(message.profile_id.as_str(), message.drafts);
                None
            }
            "profiles_changed" => {
                let message: ProfilesChangedMessage = parse(&header.event, text)?;
                self.store.set_profiles(message.profiles);
                None
            }
            "session_registered" | "session_state_changed" => {
                let message: SessionRegisteredMessage = parse(&header.event, text)?;
                self.store.upsert_session(message.session);
                None
            }
            "vents_updated" => {
                let message: VentsUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_vents(message.profile_id.as_str(), message.vents);
                None
            }
            "prs_updated" => {
                let message: PRsUpdatedMessage = parse(&header.event, text)?;
                let prs = message.prs.unwrap_or_default();
                self.store.change_pull_requests(|p| p.prs = prs);
                None
            }
            "rate_limited" => {
                let message: RateLimitedMessage = parse(&header.event, text)?;
                let until = message.rate_limit_reset_at;
                self.store
                    .change_pull_requests(|p| p.rate_limited_until = Some(until));
                None
            }
            "repos_updated" => {
                let message: ReposUpdatedMessage = parse(&header.event, text)?;
                let repos = message.repos.unwrap_or_default();
                self.store.change_pull_requests(|p| p.repos = repos);
                None
            }
            "authors_updated" => {
                let message: AuthorsUpdatedMessage = parse(&header.event, text)?;
                let authors = message.authors.unwrap_or_default();
                self.store.change_pull_requests(|p| p.authors = authors);
                None
            }
            "update_changed" => {
                let message: UpdateChangedMessage = parse(&header.event, text)?;
                self.store.set_update_run(message.run);
                None
            }
            "tasks_changed" => {
                self.store.tasks_changed();
                None
            }
            "delegation_preferences_changed" => {
                self.store.delegation_changed();
                None
            }
            "automations_changed" => {
                let message: AutomationsChangedMessage = parse(&header.event, text)?;
                self.store.automations_changed(message.definition_ids);
                None
            }
            "automation_states" => {
                let message: AutomationStatesMessage = parse(&header.event, text)?;
                self.store.set_automations(
                    message.profile_id.as_str(),
                    message.definition_ids,
                    message.automations,
                );
                None
            }
            "automation_versions" => {
                let message: AutomationVersionsMessage = parse(&header.event, text)?;
                (self.store).set_automation_versions(message.definition_id, message.versions);
                None
            }
            "kept_conversations_changed" => {
                self.store.kept_conversations_changed();
                None
            }
            "fs_changed" => {
                let message: FsChangedMessage = parse(&header.event, text)?;
                self.store.files_changed(message.root, message.paths);
                None
            }
            "worktree_state_changed" => {
                let message: WorktreeStateChangedEvent = parse(&header.event, text)?;
                self.store.observe_worktrees(message.worktrees);
                None
            }
            "worktree_swept" => {
                let message: WorktreeSweptEvent = parse(&header.event, text)?;
                self.store.sweep_worktree(message.sweep_entry);
                None
            }
            "git_operation_started" | "git_operation_finished" => {
                let message: GitOperationStartedMessage = parse(&header.event, text)?;
                self.store.git_operation(message.operation);
                None
            }
            "session_closed" => {
                let message: SessionClosedMessage = parse(&header.event, text)?;
                self.store.add_close(message.session_ledger_entry);
                None
            }
            "session_unregistered" => {
                let message: SessionUnregisteredMessage = parse(&header.event, text)?;
                self.store.remove_session(message.session.id.as_str());
                None
            }
            "sessions_updated" => {
                let message: SessionsUpdatedMessage = parse(&header.event, text)?;
                self.store
                    .set_sessions(message.sessions.unwrap_or_default());
                None
            }
            "home_unreachable" => {
                let told: HomeUnreachableMessage = parse(&header.event, text)?;
                let fresh = !*away;
                *away = true;
                self.store.set_home_unreachable(
                    HomeUnreachable {
                        home: told.home,
                        dial: told.state,
                        reason: told.reason,
                        refusal: told.refusal,
                    },
                    fresh,
                );
                None
            }
            "command_error" => {
                let error: CommandErrorMessage = serde_json::from_str(text).ok()?;
                (error.error_code.as_deref() == Some(go_values::ERROR_CODE_UNAUTHORIZED_CLIENT))
                    .then_some(Refusal::Unauthorized(error.error))
            }
            event => {
                self.hand_on_terminal_event(event, text);
                None
            }
        }
    }

    fn hand_on_terminal_event(&self, event: &str, text: &str) {
        if let Some(event) = terminal_event(event, text) {
            (self.config.terminals)(event);
        }
    }

    fn apply_machine(&self, header: &Header, text: &str, greeted: &mut bool) {
        let request_id = header.answers().filter(|id| !id.is_empty());
        if (request_id.is_some() || header.event == "command_error")
            && let Ok(body) = serde_json::from_str(text)
        {
            (self.config.replies)(Reply {
                request_id: request_id.unwrap_or_default(),
                event: header.event.clone(),
                body,
            });
        }
        match header.event.as_str() {
            "initial_state" => {
                let Some(state) = parse::<InitialStateMessage>(&header.event, text) else {
                    return;
                };
                *greeted = true;
                self.store.machine_greeted(
                    state.daemon_instance_id.unwrap_or_default(),
                    state.sessions.unwrap_or_default(),
                    state.terminal_bindings.unwrap_or_default(),
                    state.settings.unwrap_or_default(),
                    state.update_run,
                );
            }
            "update_changed" => {
                let Some(message) = parse::<UpdateChangedMessage>(&header.event, text) else {
                    return;
                };
                self.store.set_machine_update_run(message.run);
            }
            "settings_updated" => {
                if let Some(settings) =
                    parse::<SettingsUpdatedMessage>(&header.event, text).and_then(|m| m.settings)
                {
                    self.store.set_machine_settings(settings);
                }
            }
            "session_registered" | "session_state_changed" => {
                let Some(message) = parse::<SessionRegisteredMessage>(&header.event, text) else {
                    return;
                };
                self.store.change_machine_sessions(|sessions| {
                    match sessions.iter_mut().find(|s| s.id == message.session.id) {
                        Some(known) => *known = message.session,
                        None => sessions.push(message.session),
                    }
                });
            }
            "session_unregistered" => {
                let Some(message) = parse::<SessionUnregisteredMessage>(&header.event, text) else {
                    return;
                };
                self.store.change_machine_sessions(|sessions| {
                    sessions.retain(|s| s.id != message.session.id)
                });
            }
            "sessions_updated" => {
                let Some(message) = parse::<SessionsUpdatedMessage>(&header.event, text) else {
                    return;
                };
                self.store.change_machine_sessions(|sessions| {
                    *sessions = message.sessions.unwrap_or_default();
                });
            }
            "terminal_bindings_updated" => {
                let Some(message) = parse::<TerminalBindingsUpdatedMessage>(&header.event, text)
                else {
                    return;
                };
                self.store.set_machine_terminals(message.terminal_bindings);
            }
            event => {
                self.hand_on_terminal_event(event, text);
            }
        }
    }

    /// What the daemon on our port says of itself. An unreachable `/health` is not a mismatch:
    /// the WebSocket connect that follows fails the same way and retries.
    async fn health(&self) -> Result<Health, ()> {
        let mut stream = TcpStream::connect(&self.config.daemon)
            .await
            .map_err(drop)?;
        stream
            .write_all(
                format!(
                    "GET /health HTTP/1.0\r\nHost: {}\r\n\r\n",
                    self.config.daemon
                )
                .as_bytes(),
            )
            .await
            .map_err(drop)?;
        let mut response = Vec::new();
        stream.read_to_end(&mut response).await.map_err(drop)?;
        let mut headers = [httparse::EMPTY_HEADER; 32];
        let mut head = httparse::Response::new(&mut headers);
        let httparse::Status::Complete(body) = head.parse(&response).map_err(drop)? else {
            return Err(());
        };
        if head.code != Some(200) {
            return Err(());
        }
        let mut health: Health = serde_json::from_slice(&response[body..]).map_err(drop)?;
        if health.instance.is_empty() {
            health.instance = "default".into();
        }
        Ok(health)
    }
}

#[derive(Deserialize)]
struct Health {
    #[serde(default)]
    instance: String,
    #[serde(default)]
    machine_id: String,
    /// The home's name, while the daemon passes its apps to a home that runs elsewhere.
    home: Option<String>,
}

fn terminal_event(event: &str, text: &str) -> Option<TerminalEvent> {
    Some(match event {
        "attach_result" => TerminalEvent::Attached(Box::new(parse(event, text)?)),
        "pty_resized" => TerminalEvent::Resized(parse(event, text)?),
        "kitty_placements" => TerminalEvent::Placements(parse(event, text)?),
        "kitty_image_result" => TerminalEvent::ImageResult(parse(event, text)?),
        "get_screen_snapshot_result" => TerminalEvent::Snapshot(parse(event, text)?),
        "pty_desync" => TerminalEvent::Desync(parse(event, text)?),
        "runtime_respawned" => TerminalEvent::Respawned(parse(event, text)?),
        "session_messages_changed" => TerminalEvent::MessagesChanged(parse(event, text)?),
        "session_exited" => TerminalEvent::Exited(parse(event, text)?),
        _ => return None,
    })
}

fn parse<T: serde::de::DeserializeOwned>(event: &str, text: &str) -> Option<T> {
    serde_json::from_str(text)
        .inspect_err(|why| eprintln!("attn-app: dropped an unreadable {event}: {why}"))
        .ok()
}

const DAEMON_MESSAGE_BYTES: usize = 512 * 1024 * 1024;
const _: () =
    assert!(DAEMON_MESSAGE_BYTES > attn_protocol::go_values::MAX_KITTY_IMAGE_BYTES as usize);

fn socket_config() -> tokio_tungstenite::tungstenite::protocol::WebSocketConfig {
    tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(DAEMON_MESSAGE_BYTES))
        .max_frame_size(Some(DAEMON_MESSAGE_BYTES))
}

fn count(n: i64) -> u32 {
    u32::try_from(n).unwrap_or(0)
}
