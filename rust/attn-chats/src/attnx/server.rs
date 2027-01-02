//! The attnx server of each profile, which all chats of the profile use at once.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use std::time::Duration;

use attn_adapters::chatdef::ATTNX_SERVER_TERMINAL_PREFIX;
use attn_adapters::server::{
    self, Adopted, After, Config, EnsureOps, Instance, Probe, Server, ServerProcesses, Spec,
    Supervisor, Swapped, Waited, last_line, not_found, profile_key,
};
use attn_foundation::launchenv::{self, Agent};
use attn_foundation::setting::{self, ATTNX_SERVER_ENABLED};
use attn_foundation::unixsock::{self, SocketDirKind};
use attn_harness::Error;
use attn_harness::harness::{Exited, Host, TerminalID, TerminalSpec};
use attn_rt::clock::FuncTimer;
use attn_rt::golang::filepath::{join, mkdir_all};
use attn_rt::{CancelCtx, CtxError, files, gojson, pausepoint, random};
use futures_util::future::BoxFuture;
use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::sync::{oneshot, watch};

use super::Attnx;
use super::accounts::ReadAccount;
use super::agents::conversation_name;
use super::caller::subject_of;
use super::keys::{OPEN_AI, OPEN_CODE, PROVIDERS};
use super::link::Link;
use super::registry::Registry;
use super::spawn::mcp_servers;
use super::transport::ServerAgent;
use super::wire_v2::{
    Auth, EXIT_CORRUPT, EXIT_NEWER_SCHEMA, EXIT_USAGE, Mcp, PROTOCOL_V2, RELOAD_CATALOG,
    ServerCommand, ServerConfig, ServerMessage, Subject,
};
use crate::chat::{self, Acted, Tools, doing, exists, plugin_servers, remove_folder};
use crate::points;

const NAME: &str = "attnx server";
const SERVER_AGENT: &str = "attnx-server";
const DATABASES: &str = "chat-databases";
const DATABASE: &str = "attnx.db";
/// Names the profile of a folder that goes, until it is gone.
const DELETED: &str = "deleted";
/// Tells the conversations of a database from those of the one before it.
const DATABASE_NAME: &str = "name";
const IDLE_TIMER: &str = "attnx-server-idle";
const HELLO_TIMER: &str = "attnx-server-hello";
const STOP_TIMER: &str = "attnx-server-stop";
const ACT_TIMER: &str = "attnx-server-act";
const SETTLE_TIMER: &str = "attnx-server-settle";

/// Receipt s-bp96d3: 77% of 4,915 follow-up prompts came within 15 minutes.
pub(super) const QUIET_FOR: Duration = Duration::from_mins(15);
/// A tripwire. Receipt s-54ex85 F3: a cold server answers after 3.3 to 6.4 ms.
const START_LIMIT: Duration = Duration::from_secs(30);
/// A tripwire on one answer. Receipt s-54ex85 F1: the slowest commit of 100 busy chats took 35.1 ms.
pub(super) const CALL_LIMIT: Duration = Duration::from_secs(10);
const STOP_GRACE: Duration = Duration::from_secs(5);
/// How long attn waits before it settles a conversation again, twice as long each time.
const SETTLE_AGAIN_AFTER: Duration = Duration::from_secs(5);
/// What waits for an outpost's home is due as soon as the home is back, so this is only for what else may pass.
const SETTLE_AGAIN_WITHIN: Duration = Duration::from_mins(15);
/// How often in a row the server may end on a chat that stores nothing in between, before attn stops that chat's run. The
/// same tripwire as MAX_CUT in mapper.rs.
const MAX_CRASHES: u32 = 10;
/// The server ended as often again before it had stopped such a chat, so attn starts it only when it is asked to.
const MAX_CRASHES_TO_STOP: u32 = 2 * MAX_CRASHES;

pub(super) const STOP: &str = "stop";
pub(super) const MOVE: &str = "move";

const NOT_CONNECTED: &str = "attn is not connected to Attnx. Try again in a moment.";
const NO_ANSWER: &str = "Attnx did not respond in time. Try again.";

const LAUNCH: &str = r#"
errors=$1
shift
exec "$@" 2>"$errors"
"#;

pub(super) type Running = Arc<Instance<ProfileServer>>;

pub(super) struct ProfileServers {
    pub(super) attnx: Arc<Attnx>,
    servers: Supervisor<ProfileServer>,
    chats: OnceLock<chat::Harness>,
    have_chats_recovered: AtomicBool,
    this: Weak<ProfileServers>,
}

pub(super) struct ProfileServer {
    socket: String,
    folder: String,
    seen: Mutex<Seen>,
    /// Goes up with each change of the link or of the registry.
    changes: watch::Sender<u64>,
}

#[derive(Default)]
struct Seen {
    link: Option<Arc<Link>>,
    handshake: Handshake,
    /// The models that the server offers, as it wrote them.
    models: String,
    /// What the server said is wrong with its tools, for the chats that open later.
    problems: Vec<Vec<u8>>,
    registry: Registry,
    due: BTreeMap<i64, Restored>,
    /// The archive as it was last seen, also before the connection was lost. None until attn has seen it.
    archived: Option<HashSet<i64>>,
    /// Those that could not be settled, until they are due again.
    unsettled: BTreeMap<i64, Unsettled>,
    /// Those that were in the archive, or on their way there, while their chat was closed.
    put_away: HashSet<i64>,
    /// The chat that attn has read on by itself, which takes nothing out of its archive.
    looks_at: Option<String>,
    is_settling: bool,
    /// The name of the database that the server runs on.
    database: String,
    agents: HashMap<String, Arc<ServerAgent>>,
    /// The conversations to stop, each by its request, until the server says that it has.
    owed_stops: HashMap<i64, OwedStop>,
    /// Who waits for what the server did with a program, each by its request.
    acts: HashMap<String, oneshot::Sender<Result<(), String>>>,
    crashes: HashMap<i64, Crashes>,
    starts: u64,
    /// attn has started the server and not configured it yet.
    is_new: bool,
    /// attn could not read the configuration when it connected, so the server has the one from before.
    lacks_config: bool,
    exit: Option<i32>,
    /// attn ends the server itself, so its chats have no part in that.
    is_ending: bool,
    /// Why the server does not run, for as long as it could not be brought up.
    failure: Option<String>,
    quiet: Option<Quiet>,
    /// The profile is gone, so nothing starts its server again.
    is_closed: bool,
}

/// Whether attnx itself took the conversation out of its archive.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Restored {
    #[default]
    No,
    /// It is not in the archive, and attn was away before.
    Perhaps,
    Yes,
}

struct Unsettled {
    why: String,
    waits: Duration,
    restored: Restored,
    _timer: FuncTimer,
}

struct Looking<'a>(&'a ProfileServer);

impl Drop for Looking<'_> {
    fn drop(&mut self) {
        self.0.seen.lock().looks_at = None;
    }
}

struct OwedStop {
    request: String,
    /// Why the server did not stop the conversation.
    refused: Option<String>,
}

pub(super) enum NotStopped {
    Refused(String),
    Unanswered(CtxError),
}

/// How often in a row the server ended while the conversation went on, and the entry that it had stored last.
#[derive(Default)]
struct Crashes {
    count: u32,
    last_entry: Option<i64>,
}

#[derive(Default)]
enum Handshake {
    #[default]
    Waiting,
    Ready,
    Refused(String),
}

/// What to do with the program that a call started.
pub(super) struct ProgramAct<'a> {
    pub(super) request: &'a str,
    pub(super) call: &'a str,
    pub(super) op: &'static str,
}

struct Quiet {
    since: Duration,
    _timer: FuncTimer,
}

impl ProfileServer {
    fn changed(&self) {
        self.changes.send_modify(|changes| *changes += 1);
    }

    pub(super) fn link(&self) -> Option<Arc<Link>> {
        let seen = self.seen.lock();
        let ready = matches!(seen.handshake, Handshake::Ready);
        seen.link.clone().filter(|link| ready && link.is_open())
    }

    pub(super) fn models(&self) -> String {
        self.seen.lock().models.clone()
    }

    pub(super) fn problems(&self) -> Vec<Vec<u8>> {
        self.seen.lock().problems.clone()
    }

    /// Reads the registry. None until the server has sent all of it.
    pub(super) fn registry<T>(&self, read: impl FnOnce(&Registry) -> T) -> Option<T> {
        let seen = self.seen.lock();
        seen.registry.is_full().then(|| read(&seen.registry))
    }

    pub(super) fn agent(&self, id: &str) -> Option<Arc<ServerAgent>> {
        self.seen.lock().agents.get(id).cloned()
    }

    pub(super) fn hold(&self, agent: &Arc<ServerAgent>) {
        let mut seen = self.seen.lock();
        seen.agents.insert(agent.id().into(), agent.clone());
        seen.quiet = None;
    }

    /// Whether an agent of the chat goes on in the conversation, or is about to open one.
    pub(super) fn agent_for(&self, session: &str, conversation: i64) -> Option<Arc<ServerAgent>> {
        let is_its = |agent: &Arc<ServerAgent>| {
            agent.is_of(session) && [0, conversation].contains(&agent.conversation())
        };
        self.agents().into_iter().find(is_its)
    }

    pub(super) fn send(&self, line: String) {
        if let Some(link) = self.link() {
            link.send(line);
        }
    }

    pub(super) fn name_of(&self, conversation: i64) -> String {
        conversation_name(&self.seen.lock().database, conversation)
    }

    pub(super) fn is_due(&self, conversation: i64) {
        self.seen.lock().due.entry(conversation).or_default();
    }

    pub(super) fn session_is_due(&self, session: &str) {
        let mut seen = self.seen.lock();
        for conversation in seen.registry.conversations_of(session) {
            seen.due.entry(conversation).or_default();
        }
    }

    pub(super) fn all_are_due(&self) {
        let mut seen = self.seen.lock();
        for conversation in seen.registry.conversations() {
            seen.due.entry(conversation).or_default();
        }
    }

    /// False when nothing is due yet, or a task settles it already.
    pub(super) fn begin_settling(&self) -> bool {
        let mut seen = self.seen.lock();
        let may_begin = seen.registry.is_full() && !seen.due.is_empty();
        may_begin && !std::mem::replace(&mut seen.is_settling, true)
    }

    /// None also while the server has not sent its registry, and then they stay due.
    pub(super) fn next_due(&self) -> Option<(i64, Restored)> {
        let mut seen = self.seen.lock();
        let is_full = seen.registry.is_full();
        let next = is_full.then(|| seen.due.pop_first()).flatten();
        seen.is_settling = next.is_some();
        next
    }

    /// Until what it returns is dropped.
    pub(super) fn looks_at(&self, session: &str) -> impl Drop + use<'_> {
        self.seen.lock().looks_at = Some(session.into());
        Looking(self)
    }

    pub(super) fn only_looks_at(&self, session: &str) -> bool {
        self.seen.lock().looks_at.as_deref() == Some(session)
    }

    pub(super) fn put_away(&self, conversation: i64) {
        self.seen.lock().put_away.insert(conversation);
    }

    /// Whether the conversation is in the archive since before its chat was opened again.
    pub(super) fn is_put_away(&self, conversation: i64) -> bool {
        self.seen.lock().put_away.contains(&conversation)
    }

    pub(super) fn settled(&self, conversation: i64) {
        self.seen.lock().unsettled.remove(&conversation);
    }

    pub(super) fn drop_agent(&self, id: &str) {
        self.seen.lock().agents.remove(id);
    }

    /// Whether the agent, or a program of its chat, was at work when the connection ended.
    pub(super) fn goes_on(&self, agent: &ServerAgent) -> bool {
        let conversation = agent.conversation();
        let is_active = |registry: &Registry| {
            let active = registry.active_conversations();
            active.contains_key(&conversation)
        };
        agent.is_unfinished() || self.registry(is_active).unwrap_or_default()
    }

    fn agents(&self) -> Vec<Arc<ServerAgent>> {
        self.seen.lock().agents.values().cloned().collect()
    }

    fn is_busy(&self) -> bool {
        let agents = self.agents();
        let seen = self.seen.lock();
        let has_work = seen.owes_a_stop() || seen.registry.has_active_work();
        drop(seen);
        has_work || agents.iter().any(|agent| agent.is_unfinished())
    }

    /// Has the conversation stopped by this server, or by the next one before it does anything else for a chat.
    fn owe_stop(&self, conversation: i64) {
        let mut seen = self.seen.lock();
        let was_refused = |owed: &OwedStop| owed.refused.is_some();
        if seen.owed_stops.get(&conversation).is_some_and(was_refused) {
            seen.owed_stops.remove(&conversation);
        }
        let new = || OwedStop {
            request: format!("attn/stop/{}", random::hex(8)),
            refused: None,
        };
        let owed = seen.owed_stops.entry(conversation).or_insert_with(new);
        let stop = stop_of(conversation, &owed.request);
        let ready = matches!(seen.handshake, Handshake::Ready);
        if let Some(link) = seen.link.as_ref().filter(|link| ready && link.is_open()) {
            link.send(stop);
        }
    }

    async fn has_stopped(&self, ctx: &CancelCtx, conversation: i64) -> Result<(), NotStopped> {
        let mut changes = self.changes.subscribe();
        loop {
            match self.seen.lock().owed_stops.get(&conversation) {
                None => return Ok(()),
                Some(owed) => {
                    if let Some(why) = &owed.refused {
                        return Err(NotStopped::Refused(why.clone()));
                    }
                }
            }
            tokio::select! {
                _ = changes.changed() => {}
                err = ctx.done() => return Err(NotStopped::Unanswered(err)),
            }
        }
    }

    /// Notes for each conversation that went on that the server ended on it, and gives those that it did too often.
    fn count_crashes(&self, unfinished: &HashSet<i64>) -> (Vec<i64>, bool) {
        let mut seen = self.seen.lock();
        let mut on = seen.registry.active_conversations();
        for conversation in unfinished {
            let last_entry = seen.registry.last_entry(*conversation);
            on.entry(*conversation).or_insert(last_entry);
        }
        let (mut stuck, mut is_hopeless) = (Vec::new(), false);
        for (conversation, last_entry) in on {
            let crashes = seen.crashes.entry(conversation).or_default();
            crashes.count += 1;
            crashes.last_entry = last_entry.or(crashes.last_entry);
            if crashes.count > MAX_CRASHES {
                stuck.push(conversation);
            }
            is_hopeless |= crashes.count > MAX_CRASHES_TO_STOP;
        }
        (stuck, is_hopeless)
    }
}

impl Seen {
    fn owes_a_stop(&self) -> bool {
        self.owed_stops.values().any(|owed| owed.refused.is_none())
    }

    /// Whether the receipt was for a stop that attn owes. A conversation that the server does not have needs none.
    fn take_receipt(&mut self, conversation: i64, receipt: &ServerMessage) -> bool {
        let is_unknown = self.registry.is_full() && !self.registry.has(conversation);
        let owed = self.owed_stops.get_mut(&conversation);
        let Some(owed) = owed.filter(|owed| owed.request == receipt.request) else {
            return false;
        };
        if receipt.accepted || is_unknown {
            self.owed_stops.remove(&conversation);
            self.crashes.remove(&conversation);
        } else {
            owed.refused = Some(receipt.reason.clone());
        }
        true
    }

    fn is_due(&mut self, conversation: i64, restored: Restored) {
        let due = self.due.entry(conversation).or_default();
        *due = restored.max(*due);
    }

    fn unsettled_are_due(&mut self) {
        let unsettled = self.unsettled.iter();
        let waiting: Vec<_> = unsettled.map(|(id, last)| (*id, last.restored)).collect();
        for (conversation, restored) in waiting {
            self.is_due(conversation, restored);
        }
    }

    /// Notes whether the conversation is in the archive, and says whether attnx took it out.
    fn restored(&mut self, conversation: i64, is_archived: bool) -> Restored {
        let Some(archived) = &mut self.archived else {
            return match is_archived {
                true => Restored::No,
                false => Restored::Perhaps,
            };
        };
        if is_archived {
            archived.insert(conversation);
            return Restored::No;
        }
        match archived.remove(&conversation) {
            true => Restored::Yes,
            false => Restored::No,
        }
    }

    fn take_registry(&mut self, message: ServerMessage) {
        for work in &message.changed {
            if let Subject::Conversation(id) = work.subject {
                let got_further = |crashes: &Crashes| work.last_entry > crashes.last_entry;
                if self.crashes.get(&id).is_some_and(got_further) {
                    self.crashes.remove(&id);
                }
                let restored = self.restored(id, work.archived);
                self.is_due(id, restored);
                if restored == Restored::Yes {
                    self.put_away.remove(&id);
                }
            }
        }
        let is_first = message.full && self.archived.is_none();
        self.registry.take(message);
        if is_first {
            self.archived = Some(self.registry.archived());
        }
    }
}

fn stop_of(conversation: i64, request: &str) -> String {
    let operation = Map::from_iter([("op".to_string(), Value::from("stop"))]);
    let stop = ServerCommand::Work {
        subject: Subject::Conversation(conversation),
        request,
        operation: &operation,
    };
    stop.encode()
}

/// The folder of a profile's database.
pub(super) fn database_folder(data_dir: &str, profile: &str) -> String {
    join(&[data_dir, DATABASES, &profile_key(profile)])
}

impl ProfileServers {
    pub(super) fn new(attnx: Arc<Attnx>) -> Arc<ProfileServers> {
        let host = attnx.host.clone();
        Arc::new_cyclic(|this| ProfileServers {
            attnx,
            chats: OnceLock::new(),
            have_chats_recovered: AtomicBool::default(),
            servers: Supervisor::new(Config {
                name: NAME,
                terminal_prefix: ATTNX_SERVER_TERMINAL_PREFIX,
                host,
                stop_grace: STOP_GRACE,
                start_timeout: START_LIMIT,
                start_cooldown: Duration::ZERO,
                idle_pause_point: None,
                exit_pause_point: None,
            }),
            this: this.clone(),
        })
    }

    /// Has the servers run for those chats.
    pub(super) fn serve(&self, chats: chat::Harness) {
        let _ = self.chats.set(chats);
    }

    pub(super) fn chats(&self) -> &chat::Harness {
        self.chats.get().expect("it is set where both are made")
    }

    pub(super) fn have_chats_recovered(&self) -> bool {
        self.have_chats_recovered.load(Ordering::Acquire)
    }

    pub(super) fn this(&self) -> Arc<Self> {
        self.this.upgrade().expect("it is borrowed from there")
    }

    pub(super) fn host(&self) -> &Arc<dyn Host> {
        &self.attnx.host
    }

    pub(super) fn logf(&self, line: &str) {
        self.host().logf(&format!("{NAME}: {line}"));
    }

    pub(super) fn server(&self, profile: &str) -> Running {
        server::instance(self, profile)
    }

    pub(super) fn server_with(&self, agent: &str) -> Option<Running> {
        let all = self.servers.all();
        all.into_iter()
            .find(|server| server.state.agent(agent).is_some())
    }

    /// Why the server of a profile does not run, when one could not be brought up.
    pub(super) async fn failure(&self) -> Option<String> {
        if !self.are_on().await {
            return None;
        }
        let all = self.servers.all();
        all.iter().find_map(|server| {
            let seen = server.state.seen.lock();
            seen.failure.clone().filter(|_| !seen.is_closed)
        })
    }

    /// Gives the server of the profile once it answers.
    pub(super) async fn ensure(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
    ) -> Result<Running, Error> {
        let server = self.server(profile);
        let mut set_aside = false;
        loop {
            let starts = server.state.seen.lock().starts;
            let bringing = |server| Bringing {
                servers: self.clone(),
                server,
                ctx: ctx.clone(),
            };
            let Err(err) = server::ensure(self, ctx, profile, false, bringing).await else {
                server.state.seen.lock().failure = None;
                return Ok(server);
            };
            if let Some(ended) = ctx.err() {
                return Err(ended.into());
            }
            let (ran_before, is_corrupt) = {
                let seen = server.state.seen.lock();
                (
                    seen.starts == starts && !seen.is_closed,
                    seen.exit == Some(EXIT_CORRUPT),
                )
            };
            if ran_before && !self.is_live(&server).await {
                continue;
            }
            if is_corrupt && !set_aside {
                set_aside = true;
                self.set_database_aside(&server).await?;
                continue;
            }
            server.state.seen.lock().failure = Some(err.to_string());
            return Err(err);
        }
    }

    async fn set_database_aside(&self, server: &Running) -> Result<(), Error> {
        let at = crate::chat::millis_of(self.host().clock().wall());
        let folder = server.state.folder.clone();
        files::run(move |fs| {
            match fs.remove_file(join(&[&folder, DATABASE_NAME])) {
                Err(err) if err.kind() != ErrorKind::NotFound => return Err(err),
                _ => {}
            }
            for side in ["", "-wal", "-shm"] {
                let from = join(&[&folder, &format!("{DATABASE}{side}")]);
                match fs.rename(&from, format!("{from}.corrupt-{at}")) {
                    Err(err) if err.kind() != ErrorKind::NotFound => return Err(err),
                    _ => {}
                }
            }
            Ok(())
        })
        .await
        .map_err(|err| doing("set the corrupt attnx database aside", err))?;
        {
            let mut seen = server.state.seen.lock();
            seen.crashes.clear();
            seen.owed_stops.clear();
        }
        server.state.changed();
        self.logf(&format!(
            "the database of profile {} was corrupt, so it is set aside as {DATABASE}.corrupt-{at} and its chats start new ones",
            server.profile
        ));
        Ok(())
    }

    async fn start(&self, ctx: &CancelCtx, server: &Running) -> Result<(), Error> {
        let state = &server.state;
        {
            let mut seen = state.seen.lock();
            if seen.is_closed {
                return Err("the profile was deleted".into());
            }
            seen.starts += 1;
            (seen.exit, seen.is_ending, seen.is_new) = (None, false, true);
        }
        let host = self.host();
        let terminals = host.terminals();
        terminals
            .remove(ctx, server.terminal.as_str())
            .await
            .map_err(|err| doing("clear the attnx server that ended", err))?;
        let executable = self.attnx.executable().await?;
        let version = fingerprint(&executable).await?;
        let sockets = unixsock::socket_dir(SocketDirKind::AttnxServer, host.data_dir());
        let (folder, ran) = (state.folder.clone(), version.clone());
        files::run(move |fs| -> Result<(), Error> {
            unixsock::ensure_private_dir(fs, &sockets)?;
            mkdir_all(fs, &folder, 0o700)?;
            let name = join(&[&folder, DATABASE_NAME]);
            if fs
                .read(&name)
                .is_err_and(|err| err.kind() == ErrorKind::NotFound)
            {
                fs.write(&name, random::hex(8), 0o600)?;
            }
            Ok(server::write_config_hash(
                fs,
                &join(&[&folder, "program"]),
                &ran,
            )?)
        })
        .await?;
        let environment = self.attnx.environment()?;
        let (own, away): (Vec<_>, Vec<_>) =
            environment.into_iter().partition(|set| set.contains('='));
        let unset = format!("unset {}\n{LAUNCH}", away.join(" "));
        let database = join(&[&state.folder, DATABASE]);
        let argv = [
            "/bin/sh",
            "-c",
            &unset,
            "attn-attnx-server",
            &state.errors(),
            &executable,
            "serve",
            "--socket",
            &state.socket,
            "--session",
            &database,
        ];
        let inside = Agent {
            name: self.attnx.def.id().clone(),
            caller: server.terminal.to_string(),
            attn: files::outside(launchenv::active_attn_executable).await,
            routing: host.spawn_routing_env(),
            own,
        };
        let spec = TerminalSpec {
            id: server.terminal.clone(),
            agent: SERVER_AGENT.into(),
            label: "Attnx server".into(),
            dir: state.folder.clone(),
            executable: executable.clone(),
            argv: argv.map(String::from).into(),
            env: inside.env(&host.login_env().await),
        };
        terminals
            .start(ctx, spec)
            .await
            .map_err(|err| doing("start the attnx server", err))?;
        server.update_applied(|applied| {
            applied.binary = executable;
            applied.version = version;
        });
        self.logf(&format!("started the server of profile {}", server.profile));
        Ok(())
    }

    async fn connect_once(self: &Arc<Self>, ctx: &CancelCtx, server: &Running) -> Probe {
        let host = self.host();
        let config = match self.attnx.server_config(ctx, &server.profile).await {
            Ok(config) => Some(config),
            Err(err) if server.state.seen.lock().is_new => return Probe::Failed(err),
            Err(err) => {
                self.logf(&format!(
                    "read the configuration, so the server keeps its own: {err}"
                ));
                None
            }
        };
        let named = join(&[&server.state.folder, DATABASE_NAME]);
        let database = match files::run(move |fs| fs.read(&named)).await {
            Ok(name) => String::from_utf8_lossy(&name).into(),
            Err(err) => return Probe::Failed(doing("read the name of the attnx database", err)),
        };
        let (servers, of) = (self.this.clone(), Arc::downgrade(server));
        let got = move |link: &Arc<Link>, line: &[u8]| {
            if let (Some(servers), Some(server)) = (servers.upgrade(), of.upgrade()) {
                servers.got(&server, link, line);
            }
        };
        let state = &server.state;
        let link = match Link::connect(host.life(), &state.socket, got).await {
            Ok(link) => link,
            Err(err) => return Probe::Waiting(Some(err.into())),
        };
        let mut changes = state.changes.subscribe();
        {
            let mut seen = state.seen.lock();
            seen.handshake = Handshake::Waiting;
            seen.registry = Registry::default();
            if seen.database != database {
                seen.put_away.clear();
                seen.due.clear();
                (seen.archived, seen.database) = (None, database);
            }
            seen.problems.clear();
            if let Some(before) = seen.link.replace(link.clone()) {
                before.close();
            }
        }
        let hello = ServerCommand::Hello {
            protocol: PROTOCOL_V2,
            config: config.as_ref(),
        };
        link.send(hello.encode());
        let (within, _limit) = host.clock().with_timeout(ctx, HELLO_TIMER, CALL_LIMIT);
        loop {
            let handshake = std::mem::take(&mut state.seen.lock().handshake);
            match handshake {
                Handshake::Waiting => {}
                Handshake::Ready => break,
                Handshake::Refused(why) => {
                    link.close();
                    return Probe::Failed(why.into());
                }
            }
            tokio::select! {
                _ = changes.changed() => {}
                () = link.gone() => return Probe::Waiting(Some("it closed the connection".into())),
                _ = within.done() => {
                    link.close();
                    if ctx.err().is_none() {
                        self.logf(&format!("the server of profile {} does not answer, so attn ends it", server.profile));
                        self.end(server).await;
                    }
                    return Probe::Waiting(Some("it gave no answer".into()));
                }
            }
        }
        {
            let mut seen = state.seen.lock();
            seen.handshake = Handshake::Ready;
            (seen.is_new, seen.lacks_config) = (false, config.is_none());
            let owed = seen.owed_stops.iter();
            for (conversation, owed) in owed.filter(|(_, owed)| owed.refused.is_none()) {
                link.send(stop_of(*conversation, &owed.request));
            }
        }
        link.send(ServerCommand::SubscribeProfile.encode());
        let mut applied = server.applied();
        if applied.version.is_empty() {
            let program = join(&[&state.folder, "program"]);
            let ran = files::run(move |fs| server::read_config_hash(fs, &program)).await;
            applied.version = ran.unwrap_or_default();
        }
        server.connect(CtxError::Canceled, applied);
        let watching = self.clone().watch_link(server.clone(), link.clone());
        if !host.life().go("attnxServerLink", watching) {
            link.close();
            return Probe::Failed("attn is stopping".into());
        }
        for agent in state.agents() {
            agent.linked(&link);
        }
        pausepoint::at(points::ATTNX_SERVER_LINKED).await;
        Probe::Ready
    }

    fn got(self: &Arc<Self>, server: &Running, link: &Arc<Link>, line: &[u8]) {
        let state = &server.state;
        let message: ServerMessage = match gojson::parse(line) {
            Ok(message) => message,
            Err(err) => return self.logf(&format!("it wrote a line attn cannot read: {err}")),
        };
        let is_current = {
            let seen = state.seen.lock();
            seen.link.as_ref().is_some_and(|now| Arc::ptr_eq(now, link))
        };
        if !is_current {
            return;
        }
        match &message.kind[..] {
            "ready" => {
                let mut seen = state.seen.lock();
                seen.handshake = match message.protocol {
                    PROTOCOL_V2 => Handshake::Ready,
                    speaks => Handshake::Refused(format!(
                        "This version of Attnx uses protocol {speaks}, but attn requires protocol {PROTOCOL_V2}."
                    )),
                };
                seen.models = message.models.text().into();
                drop(seen);
                state.changed();
            }
            "configUpdated" => state.seen.lock().models = message.models.text().into(),
            "registry" => {
                state.seen.lock().take_registry(message);
                state.changed();
                for agent in state.agents() {
                    agent.registry_changed(link);
                }
                self.settle_soon(server);
                self.look_for_quiet(server);
            }
            "receipt" => {
                let Some(subject) = message.subject else {
                    return;
                };
                if let Subject::Conversation(id) = subject {
                    let was_owed = state.seen.lock().take_receipt(id, &message);
                    if was_owed {
                        return state.changed();
                    }
                }
                let waiting = state.seen.lock().acts.remove(&message.request);
                if let Some(waiting) = waiting {
                    let _ = waiting.send(match message.accepted {
                        true => Ok(()),
                        false => Err(message.reason),
                    });
                    return;
                }
                for agent in state.agents() {
                    agent.answered(link, &message.request, message.accepted, &message.reason);
                }
            }
            "created" => {
                if let Some(agent) = state.agent(&message.request) {
                    agent.created(link, message.conversation);
                }
            }
            "refused" if message.request.is_empty() => {
                let mut seen = state.seen.lock();
                if matches!(seen.handshake, Handshake::Waiting) {
                    seen.handshake = Handshake::Refused(message.why);
                    drop(seen);
                    state.changed();
                    return;
                }
                drop(seen);
                self.logf(&format!("it refused a command: {}", message.why));
            }
            "refused" => {
                if let Some(agent) = state.agent(&message.request) {
                    agent.refused(&message.why);
                }
            }
            "problem" => {
                state.seen.lock().problems.push(line.into());
                for agent in state.agents() {
                    agent.pass_on(line);
                }
            }
            "stream" | "lost" | "followEnded" => {
                let Some(subject) = message.subject else {
                    return;
                };
                for agent in state.agents() {
                    match &message.kind[..] {
                        "lost" if agent.opens_from(subject) => agent.lost(),
                        _ if !agent.follows(subject) => {}
                        "stream" => agent.frame(link, subject, message.frame.text()),
                        _ => agent.follow_ended(subject, &message.why),
                    }
                }
            }
            _ => {}
        }
    }

    /// Settles the conversation again after a while.
    pub(super) fn settle_later(
        &self,
        server: &Running,
        conversation: i64,
        restored: Restored,
        why: String,
    ) {
        let (servers, again) = (self.this(), server.clone());
        let due = move || -> attn_rt::BoxFuture<()> {
            Box::pin(async move {
                again.state.seen.lock().is_due(conversation, restored);
                servers.settle_soon(&again);
            })
        };
        let host = self.host();
        let life = host.life();
        let mut seen = server.state.seen.lock();
        let waited = seen.unsettled.get(&conversation).map(|last| last.waits);
        let waits = waited.map_or(SETTLE_AGAIN_AFTER, |waited| {
            SETTLE_AGAIN_WITHIN.min(2 * waited)
        });
        let unsettled = Unsettled {
            why: why.clone(),
            waits,
            restored,
            _timer: life.after_func(host.clock(), SETTLE_TIMER, waits, due),
        };
        let before = seen.unsettled.insert(conversation, unsettled);
        drop(seen);
        if before.is_none_or(|before| before.why != why) {
            self.logf(&format!("settle conversation {conversation}: {why}"));
        }
    }

    /// Starts to count the quiet time once nothing runs, and stops the server when it is over.
    pub(super) fn look_for_quiet(self: &Arc<Self>, server: &Running) {
        let state = &server.state;
        let is_full = state.registry(|_| ()).is_some();
        if !is_full || state.is_busy() {
            state.seen.lock().quiet = None;
            return;
        }
        let host = self.host();
        let mut seen = state.seen.lock();
        if seen.quiet.is_none() {
            let (servers, profile) = (self.clone(), server.profile.clone());
            let over = move || -> attn_rt::BoxFuture<()> {
                Box::pin(async move { server::release_if_idle(&servers, &profile).await })
            };
            let timer = host
                .life()
                .after_func(host.clock(), IDLE_TIMER, QUIET_FOR, over);
            seen.quiet = Some(Quiet {
                since: host.clock().monotonic(),
                _timer: timer,
            });
        }
        drop(seen);
        let (servers, profile) = (self.clone(), server.profile.clone());
        host.life().go("attnxServerQuiet", async move {
            server::reconcile_when_quiet(&servers, &profile).await;
        });
    }

    /// Boxed because it goes on to connect again, which starts it.
    fn watch_link(self: Arc<Self>, server: Running, link: Arc<Link>) -> BoxFuture<'static, ()> {
        Box::pin(async move {
            let life = self.host().life().clone();
            tokio::select! {
                () = life.done().cancelled() => return link.close(),
                () = link.gone() => {}
            }
            let state = &server.state;
            {
                let mut seen = state.seen.lock();
                if !seen
                    .link
                    .as_ref()
                    .is_some_and(|now| Arc::ptr_eq(now, &link))
                {
                    return;
                }
                (seen.link, seen.quiet) = (None, None);
            }
            let agents = state.agents();
            let (goes_on, rests): (Vec<_>, Vec<_>) =
                agents.into_iter().partition(|agent| state.goes_on(agent));
            let unfinished = goes_on.iter().map(|agent| agent.conversation());
            let unfinished = unfinished.filter(|id| *id != 0).collect();
            let is_ending = state.seen.lock().is_ending;
            let (stuck, is_hopeless) = match is_ending {
                true => (Vec::new(), false),
                false => state.count_crashes(&unfinished),
            };
            let (was_active, is_closed) = {
                let mut seen = state.seen.lock();
                let was_active = seen.registry.has_active_work() || seen.owes_a_stop();
                seen.registry = Registry::default();
                if seen.is_closed {
                    seen.owed_stops.clear();
                }
                (was_active, seen.is_closed)
            };
            state.changed();
            for agent in rests {
                agent.exited(0, "");
            }
            if is_closed || (goes_on.is_empty() && !was_active) {
                return;
            }
            for agent in &goes_on {
                if stuck.contains(&agent.conversation()) {
                    agent.hush();
                }
            }
            for conversation in &stuck {
                state.owe_stop(*conversation);
            }
            let brought_up = match is_hopeless {
                true => Err(
                    "Attnx stopped repeatedly, so attn will not start it again automatically. Send a message to try again."
                        .into(),
                ),
                false => self.ensure(life.ctx(), &server.profile).await.map(drop),
            };
            if life.ended() {
                return;
            }
            if let Err(err) = brought_up {
                self.logf(&format!(
                    "the server of profile {} does not come back: {err}",
                    server.profile
                ));
                return goes_on
                    .iter()
                    .for_each(|agent| agent.went_down(&err.to_string()));
            }
            for agent in goes_on {
                if stuck.contains(&agent.conversation()) {
                    agent
                        .give_up("Attnx stopped each time it tried to continue this chat.")
                        .await;
                }
            }
        })
    }

    /// Returns once the server has stopped the conversation, so that it does nothing more with the words it was given. A
    /// server that does not answer is replaced first.
    pub(super) async fn halt(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &Running,
        conversation: i64,
    ) -> Result<(), Error> {
        if conversation == 0 {
            return Ok(());
        }
        server.state.owe_stop(conversation);
        self.ensure(ctx, &server.profile).await?;
        let clock = self.host().clock();
        let limited = || clock.with_timeout(ctx, STOP_TIMER, CALL_LIMIT);
        let (within, _limit) = limited();
        match server.state.has_stopped(&within, conversation).await {
            Ok(()) => return Ok(()),
            Err(NotStopped::Refused(why)) => return Err(why.into()),
            Err(NotStopped::Unanswered(_)) => {}
        }
        if let Some(ended) = ctx.err() {
            return Err(ended.into());
        }
        self.logf(&format!(
            "the server of profile {} did not stop conversation {conversation}, so attn replaces it",
            server.profile
        ));
        self.replace(ctx, server).await?;
        let (within, _limit) = limited();
        let stopped = server.state.has_stopped(&within, conversation).await;
        stopped.map_err(|err| match err {
            NotStopped::Refused(why) => why.into(),
            NotStopped::Unanswered(err) => doing("stop the run on the attnx server", err),
        })
    }

    /// Stops one program, or lets its conversation go on while it runs. The same request again does nothing more.
    pub(super) async fn act_on_program(
        &self,
        ctx: &CancelCtx,
        server: &Running,
        conversation: i64,
        asked: ProgramAct<'_>,
    ) -> Result<Acted, Error> {
        let state = &server.state;
        let Some(link) = state.link() else {
            return Err(NOT_CONNECTED.into());
        };
        let runs = || state.registry(|registry| registry.program_of(conversation, asked.call));
        let program = runs();
        let Some(program) = program.ok_or(NOT_CONNECTED)? else {
            return Ok(Acted::Nothing);
        };
        let operation = match asked.op {
            STOP => json!({"op": STOP, "expectedRun": program}),
            op => json!({"op": op}),
        };
        let work = ServerCommand::Work {
            subject: Subject::Program(program),
            request: asked.request,
            operation: operation.as_object().expect("it is an object"),
        };
        let (done, answer) = oneshot::channel();
        state.seen.lock().acts.insert(asked.request.into(), done);
        link.send(work.encode());
        let clock = self.host().clock();
        let (within, _limit) = clock.with_timeout(ctx, ACT_TIMER, CALL_LIMIT);
        let answered = tokio::select! {
            answer = answer => answer.ok(),
            _ = within.done() => None,
        };
        state.seen.lock().acts.remove(asked.request);
        match answered {
            Some(Ok(())) => Ok(Acted::Done),
            Some(Err(why)) => {
                self.logf(&format!("it did not {} a program: {why}", asked.op));
                Ok(match runs().flatten() {
                    Some(_) if asked.op == MOVE => Acted::InBackground,
                    _ => Acted::Nothing,
                })
            }
            None => Err(NO_ANSWER.into()),
        }
    }

    pub(super) async fn are_on(&self) -> bool {
        setting::parse_bool(&self.host().setting(&ATTNX_SERVER_ENABLED).await)
    }

    /// Whether chats start on the server of their profile. The attnx that is released has none.
    pub(super) async fn take_chats(&self, ctx: &CancelCtx) -> Result<bool, Error> {
        Ok(self.are_on().await && self.attnx.has_server(ctx).await?)
    }

    /// Whether the process of the server runs, connected or not.
    pub(super) async fn is_live(&self, server: &Running) -> bool {
        let (ctx, terminals) = (self.host().life().ctx(), self.host().terminals());
        match terminals.info(ctx, server.terminal.as_str()).await {
            Ok(Some(info)) => info.running,
            Ok(None) => terminals.live(ctx).await.contains(&server.terminal),
            Err(err) => !not_found(&err),
        }
    }

    pub(super) async fn terminal_exited(self: &Arc<Self>, terminal: &str, exited: Exited) {
        if !self.servers.runs_terminal(terminal) {
            return;
        }
        if let Some(server) = self.servers.by_terminal(terminal) {
            server.state.seen.lock().exit = Some(exited.code);
        }
        server::terminal_exited(self, terminal, exited).await;
    }

    pub(super) async fn recover(self: &Arc<Self>, ctx: &CancelCtx) {
        let host = self.host().clone();
        self.forget_the_rest().await;
        server::recover_processes(ctx, &*host, NAME, &Recovering(self.clone())).await;
        let all = self.servers.all();
        if all
            .iter()
            .any(|server| server.state.seen.lock().lacks_config)
        {
            self.config_changed(ctx).await;
        }
        self.have_chats_recovered.store(true, Ordering::Release);
        for server in all {
            server.state.all_are_due();
            self.settle_soon(&server);
        }
    }

    /// Hands the servers new keys, models and tools without interrupting a chat. An outpost gets its keys again each time
    /// its home is back, and then what waits for the home can go on.
    pub(super) async fn config_changed(&self, ctx: &CancelCtx) {
        for server in self.servers.all() {
            server.state.seen.lock().unsettled_are_due();
            self.settle_soon(&server);
            let Some(link) = server.state.link() else {
                continue;
            };
            let config = match self.attnx.server_config(ctx, &server.profile).await {
                Ok(config) => config,
                Err(err) => {
                    self.logf(&format!("read the configuration: {err}"));
                    continue;
                }
            };
            link.send(ServerCommand::UpdateConfig { config: &config }.encode());
        }
    }

    pub(super) async fn program_changed(self: &Arc<Self>) {
        for server in self.servers.all() {
            server.state.seen.lock().failure = None;
        }
        server::reconcile_all_when_quiet(self).await;
    }

    /// Stops the server of a deleted profile for good, and then removes its chats.
    pub(super) async fn forget(self: &Arc<Self>, profile: &str) {
        let folder = database_folder(self.host().data_dir(), profile);
        if !exists(&folder).await.unwrap_or(true) {
            return;
        }
        if let Err(err) = self.forget_folder(profile, &folder).await {
            self.logf(&format!(
                "forget the chats of the deleted profile {profile}: {err}"
            ));
        }
    }

    async fn forget_folder(self: &Arc<Self>, profile: &str, folder: &str) -> Result<(), Error> {
        let server = self.server(profile);
        server.state.seen.lock().is_closed = true;
        let (mark, named) = (join(&[folder, DELETED]), profile.to_string());
        files::run(move |fs| fs.write(&mark, named, 0o600)).await?;
        pausepoint::at(points::ATTNX_PROFILE_FORGETTING).await;
        let _ensuring = server.ensuring.lock().await;
        self.end(&server).await;
        if self.is_live(&server).await {
            return Err("its server still runs".into());
        }
        remove_folder(folder).await?;
        let socket = server.state.socket.clone();
        match files::run(move |fs| fs.remove_file(&socket)).await {
            Err(err) if err.kind() != ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    }

    /// Goes on with the deleted profiles whose chats the last daemon did not remove.
    async fn forget_the_rest(self: &Arc<Self>) {
        let all = join(&[self.host().data_dir(), DATABASES]);
        let deleted = files::run(move |fs| -> std::io::Result<Vec<String>> {
            let mut deleted = Vec::new();
            for folder in fs.read_dir(&all)? {
                let mark = join(&[&all, &folder.file_name().to_string_lossy(), DELETED]);
                match fs.read(&mark) {
                    Ok(profile) => deleted.push(String::from_utf8_lossy(&profile).into()),
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                }
            }
            Ok(deleted)
        });
        match deleted.await {
            Ok(deleted) => {
                for profile in deleted {
                    self.forget(&profile).await;
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => self.logf(&format!("look for the chats of deleted profiles: {err}")),
        }
    }

    /// Replaces a server that does not do what it is told, and returns once the new one answers.
    pub(super) async fn replace(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        server: &Running,
    ) -> Result<(), Error> {
        if let Some(link) = server.state.link() {
            server::request_restart(self, &server.profile, true).await;
            tokio::select! {
                () = link.gone() => {}
                err = ctx.done() => return Err(err.into()),
            }
        }
        self.ensure(ctx, &server.profile).await.map(drop)
    }

    async fn end(&self, server: &Running) {
        server.state.seen.lock().is_ending = true;
        server::stop_process(self, server, STOP_GRACE).await;
    }

    pub(super) fn close(&self) {
        for server in self.servers.all() {
            if let Some(link) = server.state.link() {
                link.close();
            }
        }
    }
}

impl Attnx {
    async fn server_config(&self, ctx: &CancelCtx, profile: &str) -> Result<ServerConfig, Error> {
        let account = self.account(ctx, ReadAccount::Cached).await?;
        let mut auth = Auth {
            reload_chatgpt: true,
            ..Auth::default()
        };
        for provider in &PROVIDERS {
            let key = self.host.secret(ctx, provider.key).await?;
            match provider.id {
                OPEN_AI if account.chatgpt.is_some() => {}
                OPEN_AI => auth.openai_api_key = key,
                OPEN_CODE => auth.opencode_api_key = key,
                _ => auth.anthropic_api_key = key,
            }
        }
        let attn = self.host.server_tools(&subject_of(profile)).await;
        let tools = Tools {
            attn: attn.map(|attn| attn.map_at_launch().0.for_chats_of_bots_too()),
            plugins: plugin_servers(&*self.host, true).await,
            ..Tools::default()
        };
        Ok(ServerConfig {
            auth,
            catalog: RELOAD_CATALOG,
            mcp: Mcp {
                servers: mcp_servers(tools, true),
            },
        })
    }
}

impl ProfileServer {
    fn errors(&self) -> String {
        join(&[&self.folder, "stderr"])
    }
}

/// Changes whenever another program is put at the path.
pub(super) async fn fingerprint(executable: &str) -> Result<String, Error> {
    let path = executable.to_string();
    let found = files::run(move |fs| fs.metadata(&path)).await?;
    Ok(format!(
        "{}-{}-{}.{}",
        found.ino(),
        found.len(),
        found.mtime(),
        found.mtime_nsec()
    ))
}

struct Bringing {
    servers: Arc<ProfileServers>,
    server: Running,
    ctx: CancelCtx,
}

impl Bringing {
    async fn last_words(&self) -> String {
        let errors = self.server.state.errors();
        let said = files::run(move |fs| fs.read(&errors)).await;
        let said = said.unwrap_or_default();
        last_line(&String::from_utf8_lossy(&said)).into()
    }
}

impl Waited for Bringing {
    async fn probe(&mut self) -> Probe {
        self.servers.connect_once(&self.ctx, &self.server).await
    }

    async fn exited(&mut self, last: Option<Error>) -> Error {
        let exited = self.server.exit_signal();
        let is_known = self.server.state.seen.lock().exit.is_some();
        if !is_known {
            tokio::select! {
                () = exited.cancelled() => {}
                _ = self.ctx.done() => {}
            }
        }
        let code = self.server.state.seen.lock().exit;
        let said = self.last_words().await;
        match (code, &said[..]) {
            (Some(EXIT_NEWER_SCHEMA), _) => "A newer version of Attnx saved this profile's chats. Nothing is lost. Update Attnx in Settings → Chat to continue.".into(),
            (Some(EXIT_USAGE), _) => "This version of Attnx cannot run multiple chats on one server. Update Attnx, or turn off attnx_server_enabled.".into(),
            (_, "") => format!(
                "Attnx stopped before it responded: {}",
                last.map_or_else(|| "it said nothing".into(), |last| last.to_string())
            )
            .into(),
            (_, said) => said.strip_prefix("attnx: ").unwrap_or(said).into(),
        }
    }

    async fn timed_out(&mut self, last: Option<Error>) -> Error {
        let last = last.map_or_else(|| "it said nothing".into(), |last| last.to_string());
        format!("Attnx did not respond in time: {last}").into()
    }
}

impl EnsureOps<ProfileServers> for Bringing {
    fn already_connected(&mut self) -> bool {
        self.server.state.link().is_some()
    }

    async fn adopt(&mut self, ctx: &CancelCtx, running: bool) -> Result<Adopted, Error> {
        if !running {
            return Ok(Adopted::Restart);
        }
        let terminals = self.servers.host().terminals();
        terminals.adopt(ctx, self.server.terminal.as_str()).await;
        Ok(Adopted::NeedsProbe)
    }

    async fn start(&mut self, ctx: &CancelCtx) -> Result<(), Error> {
        self.servers.start(ctx, &self.server).await
    }
}

impl Server for ProfileServers {
    type State = ProfileServer;
    type Prepared = ();

    fn supervisor(&self) -> &Supervisor<ProfileServer> {
        &self.servers
    }

    fn state(&self, profile: &str, _terminal: &str) -> ProfileServer {
        let data_dir = self.host().data_dir();
        let sockets = unixsock::socket_dir(SocketDirKind::AttnxServer, data_dir);
        ProfileServer {
            socket: join(&[&sockets, &format!("{}.sock", profile_key(profile))]),
            folder: database_folder(data_dir, profile),
            seen: Mutex::default(),
            changes: watch::Sender::new(0),
        }
    }

    async fn desired(&self, _profile: &str) -> Option<Spec> {
        let has_server = self.attnx.has_server(self.host().life().ctx()).await;
        if !has_server.ok()? {
            return None;
        }
        let binary = self.attnx.executable().await.ok()?;
        let version = fingerprint(&binary).await.ok()?;
        Some(Spec {
            binary,
            version,
            ..Spec::default()
        })
    }

    async fn is_quiet(&self, server: &Running) -> bool {
        let state = &server.state;
        state.registry(|_| ()).is_some() && !state.is_busy()
    }

    async fn is_needed(&self, server: &Running) -> bool {
        let state = &server.state;
        if state.is_busy() {
            return true;
        }
        let now = self.host().clock().monotonic();
        let seen = state.seen.lock();
        let quiet = seen.quiet.as_ref();
        quiet.is_none_or(|quiet| now.saturating_sub(quiet.since) < QUIET_FOR)
    }

    async fn prepare_swap(
        self: &Arc<Self>,
        _server: &Running,
        _desired: &Spec,
        _now: bool,
    ) -> Result<(), Error> {
        let terminals = self.host().terminals();
        terminals.require_startable(self.host().life().ctx()).await
    }

    async fn swap(
        self: &Arc<Self>,
        server: &Running,
        _desired: &Spec,
        _now: bool,
        (): (),
    ) -> Swapped {
        self.end(server).await;
        server.clear_requested();
        let ctx = self.host().life().ctx().clone();
        let mut bringing = Bringing {
            servers: self.clone(),
            server: server.clone(),
            ctx: ctx.clone(),
        };
        let started = async {
            self.start(&ctx, server).await?;
            let terminal = server.terminal.as_str();
            server::poll_ready(&**self, &ctx, terminal, START_LIMIT, &mut bringing).await
        };
        Swapped {
            after: None,
            refused: started.await.err(),
        }
    }

    async fn stop_idle(self: &Arc<Self>, _ctx: &CancelCtx, server: &Running) -> Result<(), Error> {
        self.end(server).await;
        self.logf(&format!(
            "stopped the server of profile {}, which was quiet",
            server.profile
        ));
        Ok(())
    }

    async fn on_exit(self: &Arc<Self>, _ctx: &CancelCtx, server: &Running) -> Option<After> {
        server.clear(CtxError::Canceled);
        None
    }
}

struct Recovering(Arc<ProfileServers>);

impl ServerProcesses for Recovering {
    fn terminal(&self, profile: &str) -> TerminalID {
        self.0.server(profile).terminal.clone()
    }

    async fn launched(&self, session: &str) -> bool {
        let host = self.0.host();
        let Some(session) = host.sessions().get(session).await else {
            return false;
        };
        let folder = database_folder(host.data_dir(), session.profile_id.as_str());
        exists(&folder).await.unwrap_or(true)
    }

    async fn reconnect(&self, ctx: &CancelCtx, profile: &str) -> Result<(), Error> {
        self.0.ensure(ctx, profile).await.map(drop)
    }

    async fn missing(&self, _profile: &str) {}
}
