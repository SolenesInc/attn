use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock, Weak};

use parking_lot::Mutex;

use crate::chat::Chat;
use crate::layout::{Leaf, Node};
use attn_protocol::{
    Ask, AuthorState, AutomationState, AutomationVersion, Bot, BotExchange, BotFact,
    BotSkillChange, BotSkillShown, BotVersion, CrewMember, DaemonWarning,
    DesktopTileContentMessage, Draft, DraftKind, GardenBed, GardenClosedCounts,
    GardenPlotReadMessage, GitOperation, Harness, HomePathsResult, InitialStateMessage,
    ModuleDataChangedEvent, ModuleOrigin, ModulePersonCommand, ModuleProblemsEvent,
    ModuleProgramsEvent, ModuleScreen, ModuleScreenProgram, ModuleSourceEvent, ModuleSourcesEvent,
    OutpostInfo, PR, PairedSender, PhonesUpdatedMessage, PluginInfo, PluginIssue, Profile,
    ProfileID, QueueOrder, RepoState, Seed, SenderPairingRequest, SendersUpdatedMessage, Session,
    SessionLedgerEntry, SharedCodexState, TerminalBinding, UpdateRun, Vent, Worktree,
    WorktreeSweepEntry,
};

/// A desktop as the daemon sent it, with its layout tree and its panes read once on arrival.
#[derive(Clone, Debug, Default)]
pub struct Desktop {
    sent: attn_protocol::Desktop,
    tree: Option<Node>,
    /// The desktop's panes, each read as what it shows, in place of the panes the daemon sent.
    pub panes: Vec<Pane>,
}

/// A pane of a desktop: a session's tile, and what it shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pane {
    pub pane_id: String,
    pub session_id: String,
    pub title: String,
    pub shows: Shows,
}

/// What a pane shows. A chat pane names no terminal; an agent pane names one once its session
/// has started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Shows {
    #[default]
    Starting,
    Terminal(String),
    Chat,
}

impl Pane {
    fn read(sent: &attn_protocol::DesktopPane) -> Pane {
        let shows = match (&sent.kind, sent.runtime_id.as_str()) {
            (attn_protocol::LayoutPaneKind::Chat, _) => Shows::Chat,
            (_, "") => Shows::Starting,
            (_, terminal) => Shows::Terminal(terminal.to_owned()),
        };
        Pane {
            pane_id: sent.pane_id.clone(),
            session_id: sent.session_id.as_str().to_owned(),
            title: sent.title.clone(),
            shows,
        }
    }

    /// The terminal the pane shows: none for a chat, or before its session's terminal starts.
    pub fn terminal(&self) -> Option<&str> {
        match &self.shows {
            Shows::Terminal(id) => Some(id),
            Shows::Starting | Shows::Chat => None,
        }
    }

    pub fn is_chat(&self) -> bool {
        self.shows == Shows::Chat
    }
}

impl Desktop {
    /// The desktop's tiles; None for an empty desktop or a tree this app cannot read.
    pub fn tree(&self) -> Option<&Node> {
        self.tree.as_ref()
    }

    /// The desktop's leaves in reading order: first child before second.
    pub fn leaves(&self) -> Vec<&Leaf> {
        self.tree().map(Node::leaves).unwrap_or_default()
    }

    pub fn has_tile_of(&self, kind: &str) -> bool {
        self.tree().is_some_and(|tree| tree.has_tile_of(kind))
    }

    /// Whether this is its profile's Home desktop.
    pub fn is_home(&self) -> bool {
        self.sent.kind == attn_protocol::DesktopKind::Home
    }
}

impl From<attn_protocol::Desktop> for Desktop {
    fn from(sent: attn_protocol::Desktop) -> Desktop {
        let tree = Node::parse(&sent.tree_json);
        let panes = sent.panes.iter().map(Pane::read).collect();
        Desktop { sent, tree, panes }
    }
}

impl serde::Serialize for Desktop {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.sent.serialize(serializer)
    }
}

impl std::ops::Deref for Desktop {
    type Target = attn_protocol::Desktop;

    fn deref(&self) -> &attn_protocol::Desktop {
        &self.sent
    }
}

fn arrived(desktops: Vec<attn_protocol::Desktop>) -> Arc<Vec<Desktop>> {
    Arc::new(desktops.into_iter().map(Desktop::from).collect())
}

/// The shared Codex app server's state, as the daemon said it of `profile_id`.
#[derive(Clone, Debug, Default)]
pub struct SharedCodex {
    pub profile_id: String,
    pub state: Option<SharedCodexState>,
}

/// Settings stored per profile by the daemon, dropped from `Facts::settings` when the
/// selected profile changes until the replacement snapshot arrives.
const PROFILE_SETTINGS: &[&str] = &[
    "notebook.root",
    "notebook.root.effective",
    "profile.instructions",
    "profile.instructions.file",
    "pull_requests.own_comments",
    "garden.tender_resume",
    "phone_push.roles",
    "phone_push.asks_always",
    "home_paths.fix_seed",
    "sidebar.screen",
    "queue.fold",
    "shelf.screen",
    "dialog.screen",
    "file_openers",
    "file_openers.effective",
    "module.keys",
    "browser.favorites",
];

/// One change of a skill, by the version it made.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SkillChangeRef {
    pub bot: String,
    pub skill: String,
    pub version: i64,
}

/// What this process asked for of the bots' skills.
#[derive(Clone, Default)]
pub struct BotSkills {
    /// What each bot's skills hold, by the bot's id.
    pub shown: BTreeMap<String, Vec<BotSkillShown>>,
    /// None when the home does not keep the versions that show the change.
    pub changes: BTreeMap<SkillChangeRef, Option<BotSkillChange>>,
}

/// The daemon's facts as this process last heard them. Each slice sits behind its own `Arc`,
/// so a slice that did not change keeps its pointer and a view's `memo` can key on it.
#[derive(Clone, Default)]
pub struct Facts {
    pub connection: Connection,
    /// Counts `Reach::Home` WebSocket sessions that closed, including `Ended::Away`.
    pub home_closes: u64,
    /// The daemon process the connection reached; a new one started every terminal's stream
    /// over.
    pub daemon_instance: String,
    pub sessions: Arc<Vec<Session>>,
    /// Each session's revision, by id: it rises whenever the daemon sends that session again.
    pub session_revisions: Arc<SessionRevisions>,
    pub profiles: Arc<Profiles>,
    /// The modules that run for the selected profile, by name, as the daemon last sent them.
    pub modules: Arc<BTreeMap<String, Arc<ModuleSource>>>,
    /// Each module's own data for the selected profile, by module: a map by the top-level name the
    /// module declares.
    pub module_data: Arc<BTreeMap<String, Arc<ModuleData>>>,
    /// Each program's state as screens read it, by module and then program, for the selected
    /// profile.
    pub module_programs:
        Arc<BTreeMap<String, BTreeMap<String, attn_protocol::ModuleProgramStatus>>>,
    /// Load problems of modules in the selected profile, by module.
    pub module_problems: Arc<BTreeMap<String, Vec<ModuleLoadProblem>>>,
    pub desktops: Arc<Vec<Desktop>>,
    /// The tiles the last arrangement moved between the selected profile's desktops, each from
    /// where it was to where it is, as the daemon said; each arrangement replaces them.
    pub moved_tiles: Arc<Vec<(TileKey, TileKey)>>,
    pub settings: Arc<BTreeMap<String, String>>,
    /// Whether `settings` has received a snapshot for the currently selected profile.
    pub profile_settings_ready: bool,
    /// Every harness the home can run a session on, offered or not, as the daemon last sent it.
    pub harnesses: Arc<Vec<Harness>>,
    /// Whether the daemon has pushed its harness catalog on this connection.
    pub harnesses_loaded: bool,
    /// The machines that host remote sessions, by the id a session's `host` names.
    pub outposts: Arc<Vec<OutpostInfo>>,
    /// The name of the home's own machine, which an address names it by as well as `home`.
    pub home_name: String,
    /// The lasting machine id of the home's own machine.
    pub home_machine_id: String,
    /// The groups the person put the home's own machine in, for delegation routing.
    pub home_groups: Vec<String>,
    /// The machine this app runs on, as its own daemon's `/health` last said.
    pub machine: AppMachine,
    /// The build the home daemon runs, which an outpost on another build is offered.
    pub home_build: String,
    /// The Codex app server a profile's Codex tiles share, by the profile the daemon last said
    /// it of.
    pub shared_codex: Arc<Option<SharedCodex>>,
    /// The phones' link to Attn Cloud, their pairings and the pairing codes shown; `None` until
    /// the daemon first lists them.
    pub phones: Arc<Option<PhonesUpdatedMessage>>,
    /// The home's paths that don't exist on its machine, with the selected profile's open seed that
    /// hands them to an agent; `None` until the home first lists them on this connection.
    pub home_paths: Arc<Option<HomePathsResult>>,
    /// The programs paired to send as the selected profile; `None` until the daemon first
    /// lists them.
    pub senders: Arc<Option<Vec<PairedSender>>>,
    /// The program waiting for the user to allow or deny it as a sender; the daemon asks about
    /// one at a time.
    pub sender_pairing: Arc<Option<SenderPairingRequest>>,
    /// The home daemon's loopback MCP URL; `None` when external MCP is off or this client is
    /// relayed to a remote home.
    pub mcp_url: Arc<Option<String>>,
    /// Every crew member of every profile, in session or not.
    pub crew: Arc<Vec<CrewMember>>,
    /// The selected profile's bots, as the daemon last sent them.
    pub bots: Arc<Vec<Bot>>,
    /// The kept versions of the texts of each bot the app asked about, by bot id: of its
    /// instructions and its description, each newest first.
    pub bot_versions: Arc<BTreeMap<String, Vec<BotVersion>>>,
    /// Each exchange between bots that the app asked about, by its id, with those that belong to its group.
    pub bot_exchanges: Arc<BTreeMap<String, BotExchange>>,
    /// Rises each time the daemon says that a bot of the selected profile changed, also when `bots` stays the same.
    pub bots_changed: u64,
    pub bot_skills: Arc<BotSkills>,
    /// The facts that each bot remembers, by the bot's id, of the bots whose memory this process asked for.
    pub bot_memory: Arc<BTreeMap<String, Vec<BotFact>>>,
    /// When the daemon last said an agent retrieved a quick capture from its inbox, by capture
    /// id; `None` once it said the capture is unread again.
    pub capture_reads: Arc<BTreeMap<String, Option<String>>>,
    /// What each document tile holds, as the daemon last sent it.
    pub tile_contents: Arc<TileContents>,
    pub garden: Arc<Garden>,
    /// The selected profile's open asks, then the ones answered in the last day.
    pub asks: Arc<Vec<Ask>>,
    /// What waits for the user in the selected profile, in the home's order; `None` while Queue v2
    /// or queue flow is off.
    pub queue_order: Arc<Option<QueueOrder>>,
    /// What the selected profile's user has written and not sent, as the daemon holds it.
    pub drafts: Arc<Drafts>,
    /// The asks out of that list that the app read by id, such as one a chat's card names; none
    /// for an id with no ask in the profile.
    pub asks_read: Arc<BTreeMap<String, Option<Ask>>>,
    /// Each plot that the app read by the id of its seed, closed seeds too. It has no seeds for an id with no seed in
    /// the profile.
    pub plots_read: Arc<BTreeMap<String, GardenPlotReadMessage>>,
    /// The terminals an ask or a home move's check holds in place of a pane, as the home last
    /// bound them.
    pub held_terminals: Arc<Vec<TerminalBinding>>,
    /// What the daemon warned of at the last handshake, such as terminals it could not
    /// recover.
    pub warnings: Arc<Vec<DaemonWarning>>,
    /// The selected profile's vents: what its agents said got in their way.
    pub vents: Arc<Vec<Vent>>,
    pub closes: Arc<Closes>,
    /// Rises each time the daemon says attn's kept conversations changed.
    pub kept_conversations: u64,
    /// Rises for a root, the resolved absolute folder, each time the daemon says files under it
    /// changed.
    pub file_changes: Arc<BTreeMap<String, u64>>,
    /// Bounded recent `fs_changed` batches for single-file pinned surfaces.
    pub file_change_events: Arc<FileChangeEvents>,
    /// Rises each time the daemon says its background tasks changed.
    pub tasks_changed: u64,
    /// Rises each time the daemon says the delegation preferences changed.
    pub delegation_changed: u64,
    /// Rises per `(harness, kind)` each time the daemon says a harness's model catalog changed.
    pub harness_models_changed: Arc<BTreeMap<(String, String), u64>>,
    /// Rises each time the daemon says automation definitions or their runs changed.
    pub automations_changed: u64,
    /// What `automations_changed` rose to when the daemon last named each automation, by id.
    pub automation_changes: Arc<BTreeMap<i64, u64>>,
    /// The selected profile's automations as the app last read them, by id.
    pub automations: Arc<BTreeMap<i64, AutomationState>>,
    /// The kept versions of each automation the app asked about, by its id, newest first.
    pub automation_versions: Arc<BTreeMap<i64, Vec<AutomationVersion>>>,
    pub github: Arc<GitHub>,
    pub worktrees: Arc<WorktreePushes>,
    /// The paths git operations run on now, by operation id.
    pub git_running: Arc<BTreeMap<String, String>>,
    pub notifications: Notifications,
    /// The latest update run, open or finished, when the home has had one.
    pub update_run: Arc<Option<UpdateRun>>,
    pub pull_requests: Arc<PullRequests>,
    /// The installed plugins and the plugin folders that failed to load, as the daemon last
    /// listed them; empty until the first list.
    pub plugins: Arc<Plugins>,
    /// The chats this app has shown since it started, by session, as their couriers left them.
    pub chats: Arc<BTreeMap<String, Arc<Chat>>>,
}

/// The revision of every session, so a reader that keeps its own copy of sessions learns which
/// changed without comparing them.
#[derive(Clone, Debug, Default)]
pub struct SessionRevisions {
    pub of: HashMap<attn_protocol::SessionID, u64>,
    last: u64,
}

impl SessionRevisions {
    fn all(sessions: &[Session], last: u64) -> SessionRevisions {
        let last = last + 1;
        SessionRevisions {
            of: sessions.iter().map(|s| (s.id.clone(), last)).collect(),
            last,
        }
    }

    fn bump(&mut self, id: attn_protocol::SessionID) {
        self.last += 1;
        self.of.insert(id, self.last);
    }
}

/// The name session surfaces travel under in `Facts::module_data`, beside the modules' own data.
pub const SURFACES: &str = "_surface";

/// One problem that keeps a module from loading, in a file and on a line where known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleLoadProblem {
    pub file: Option<String>,
    pub line: Option<i64>,
    pub text: String,
}

/// One module's files as they run for the selected profile, the screens its manifest declares
/// and the commands the person may run.
#[derive(Clone, Debug)]
pub struct ModuleSource {
    pub title: String,
    pub version: i64,
    pub built_in: bool,
    pub origin: Option<ModuleOrigin>,
    pub files: Arc<BTreeMap<String, String>>,
    pub screens: Vec<ModuleScreen>,
    pub commands: Vec<ModulePersonCommand>,
}

fn same_origin(a: Option<&ModuleOrigin>, b: Option<&ModuleOrigin>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.kind == b.kind
                && a.plugin == b.plugin
                && a.url == b.url
                && a.r#ref == b.r#ref
                && a.commit == b.commit
                && a.machine == b.machine
                && a.path == b.path
        }
        _ => false,
    }
}

impl ModuleSource {
    fn runs_as(&self, other: &ModuleSource) -> bool {
        self.version == other.version
            && self.built_in == other.built_in
            && self.files == other.files
    }
}

fn states(
    programs: Vec<ModuleScreenProgram>,
) -> BTreeMap<String, attn_protocol::ModuleProgramStatus> {
    (programs.into_iter())
        .map(|program| (program.program, program.state))
        .collect()
}

/// A module's data as the home's changes left it. Each map holds its entries behind their own
/// `Arc`, so a change copies only the maps on its path and every other part keeps its pointer.
#[derive(Clone, Debug, PartialEq)]
pub enum ModuleData {
    Map(BTreeMap<String, Arc<ModuleData>>),
    Value(serde_json::Value),
}

impl Default for ModuleData {
    fn default() -> Self {
        ModuleData::Map(BTreeMap::new())
    }
}

impl ModuleData {
    pub fn of(value: serde_json::Value) -> Self {
        match value {
            serde_json::Value::Object(fields) => ModuleData::Map(
                (fields.into_iter())
                    .map(|(key, value)| (key, Arc::new(ModuleData::of(value))))
                    .collect(),
            ),
            value => ModuleData::Value(value),
        }
    }

    /// Puts `value` at `path`, or removes what is there when `value` is none, as the home did.
    pub fn change(&mut self, path: &[String], value: Option<serde_json::Value>) {
        let Some((first, rest)) = path.split_first() else {
            return;
        };
        if !matches!(self, ModuleData::Map(_)) {
            if value.is_none() {
                return;
            }
            *self = ModuleData::default();
        }
        let ModuleData::Map(map) = self else {
            return;
        };
        if rest.is_empty() {
            match value {
                Some(value) => map.insert(first.clone(), Arc::new(ModuleData::of(value))),
                None => map.remove(first),
            };
            return;
        }
        if value.is_none() && !map.contains_key(first) {
            return;
        }
        Arc::make_mut(map.entry(first.clone()).or_default()).change(rest, value);
    }
}

#[derive(Clone, Debug, Default)]
pub struct Plugins {
    pub plugins: Vec<PluginInfo>,
    pub issues: Vec<PluginIssue>,
}

/// The user's pull requests and review requests the daemon polled from GitHub, with the
/// repositories and authors the user muted.
#[derive(Clone, Debug, Default)]
pub struct PullRequests {
    pub prs: Vec<PR>,
    pub repos: Vec<RepoState>,
    pub authors: Vec<AuthorState>,
    /// When GitHub lets the daemon poll again, as the daemon's last `rate_limited` said.
    pub rate_limited_until: Option<String>,
}

/// The selected profile's unread notifications, as counted by the daemon's last list answer
/// or broadcast.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Notifications {
    pub unread: u32,
    pub unread_critical: u32,
    /// The newest unread critical notification's title, while one is unread.
    pub critical_title: Option<String>,
    /// Rises with each broadcast that the feed changed, so an open feed reads it again.
    pub changes: u64,
}

/// The GitHub hosts the daemon found signed in, or why it does not look for pull requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitHub {
    pub hosts: Vec<String>,
    pub polling_off_reason: Option<String>,
}

/// What the daemon pushed about worktrees, numbered in arrival order, so a list read earlier
/// takes in what changed since.
#[derive(Clone, Default)]
pub struct WorktreePushes {
    /// How many pushes this process has heard of.
    pub seq: u64,
    /// Each worktree's latest pushed state, and its push number.
    pub observed: BTreeMap<String, (u64, Worktree)>,
    /// The last [`SWEEPS_KEPT`] sweeps, newest last, with their push numbers.
    pub swept: Vec<(u64, WorktreeSweepEntry)>,
}

/// One worktree push.
pub enum WorktreePush<'a> {
    Observed(&'a Worktree),
    Swept(&'a WorktreeSweepEntry),
}

/// The sweeps kept from pushes; a reader that missed more reads again.
pub const SWEEPS_KEPT: usize = 200;

impl WorktreePushes {
    /// The pushes after push number `seen`, oldest first, or `None` when some sweep among them
    /// is no longer kept.
    pub fn since(&self, seen: u64) -> Option<Vec<WorktreePush<'_>>> {
        if self.swept.len() == SWEEPS_KEPT && self.swept[0].0 > seen + 1 {
            return None;
        }
        let mut news: Vec<(u64, WorktreePush<'_>)> = self
            .observed
            .values()
            .filter(|(at, _)| *at > seen)
            .map(|(at, w)| (*at, WorktreePush::Observed(w)))
            .chain(
                self.swept
                    .iter()
                    .filter(|(at, _)| *at > seen)
                    .map(|(at, e)| (*at, WorktreePush::Swept(e))),
            )
            .collect();
        news.sort_by_key(|(at, _)| *at);
        Some(news.into_iter().map(|(_, push)| push).collect())
    }
}

/// Far past the `fs_changed` batches (debounced at 400 ms) between frames; matches [`CLOSES_KEPT`].
pub const FILE_CHANGES_KEPT: usize = 64;
/// Above this many paths in one `fs_changed` batch (e.g. a directory rescan), record a coarse
/// root rescan so bounded memory holds even on large repository events.
pub const FILE_CHANGE_PATHS_CAP: usize = 64;

#[derive(Clone)]
pub struct FileChangeBatch {
    pub root: String,
    pub paths: Option<Vec<String>>,
}

#[derive(Clone, Default)]
pub struct FileChangeEvents {
    pub seq: u64,
    pub recent: Vec<FileChangeBatch>,
}

impl FileChangeEvents {
    pub fn file_changed_since(&self, root: &str, path: &str, seen: u64) -> bool {
        if self.seq <= seen {
            return false;
        }
        let Ok(missed) = usize::try_from(self.seq - seen) else {
            return true;
        };
        let Some(from) = self.recent.len().checked_sub(missed) else {
            return true;
        };
        self.recent[from..].iter().any(|batch| {
            batch.root == root
                && match &batch.paths {
                    None => true,
                    Some(paths) => paths.iter().any(|p| p == path),
                }
        })
    }
}

/// The sessions the daemon said closed, newest last, as their ledger rows.
#[derive(Clone, Default)]
pub struct Closes {
    /// How many closes this process has heard of; the last of `recent` is close number `seq`.
    pub seq: u64,
    /// The last [`CLOSES_KEPT`] closes. A reader that missed more than these reads the ledger
    /// again.
    pub recent: Vec<SessionLedgerEntry>,
}

/// Far past the closes that arrive between two frames, even when a desktop of agents closes at
/// once; a reader that falls further behind reads its page again rather than losing one.
pub const CLOSES_KEPT: usize = 64;

impl Closes {
    /// The closes after close number `seen`, oldest first, or `None` when some of them are no
    /// longer kept.
    pub fn since(&self, seen: u64) -> Option<&[SessionLedgerEntry]> {
        let missed = usize::try_from(self.seq.saturating_sub(seen)).ok()?;
        self.recent
            .len()
            .checked_sub(missed)
            .map(|from| &self.recent[from..])
    }
}

/// Document tiles' contents by desktop and tile.
#[derive(Clone, Default)]
pub struct TileContents {
    /// Rises with every change to the tiles, so a view can key a `memo` on it.
    pub revision: u64,
    pub tiles: BTreeMap<TileKey, TileContent>,
}

#[derive(Clone)]
pub struct TileContent {
    /// The contents' revision when this arrived.
    pub revision: u64,
    pub message: Arc<DesktopTileContentMessage>,
}

impl TileContents {
    pub fn get(&self, key: &TileKey) -> Option<&TileContent> {
        self.tiles.get(key)
    }

    fn held_by(&self, desktops: &[Desktop]) -> Option<TileContents> {
        let held = |k: &TileKey| k.desktop == ASKS_DESKTOP || holds_tile(desktops, k);
        if self.tiles.keys().all(held) {
            return None;
        }
        let mut kept = self.clone();
        kept.tiles.retain(|k, _| held(k));
        kept.revision += 1;
        Some(kept)
    }
}

/// The desktop the Asks panel's view stands on: no desktop of the arrangement, so one view at a
/// time, the panel's, is kept there.
pub const ASKS_DESKTOP: &str = "asks";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TileKey {
    pub desktop: String,
    pub tile: String,
}

impl Facts {
    pub fn is_home_machine(&self, machine: &str) -> bool {
        machine.is_empty() || (!self.home_machine_id.is_empty() && machine == self.home_machine_id)
    }

    pub fn remote_host(&self, machine: Option<&str>) -> Option<String> {
        machine
            .filter(|machine| !self.is_home_machine(machine))
            .map(str::to_owned)
    }

    /// The ask with this id, listed or read by its id.
    pub fn ask(&self, id: &str) -> Option<&Ask> {
        (self.asks.iter().find(|ask| ask.id == id))
            .or_else(|| self.asks_read.get(id).and_then(Option::as_ref))
    }

    /// The selected profile's Home desktop, while the daemon lists it.
    pub fn home_desktop(&self) -> Option<&Desktop> {
        self.desktops
            .iter()
            .find(|d| d.profile_id.as_str() == self.profiles.selected && d.is_home())
    }

    /// The desktop the selected profile shows.
    pub fn current_desktop(&self) -> Option<&Desktop> {
        let profile = self
            .profiles
            .all
            .iter()
            .find(|p| p.id.as_str() == self.profiles.selected)?;
        self.desktops
            .iter()
            .find(|d| d.id == profile.current_desktop_id)
    }
}

/// One profile's garden as the daemon pushes it: its newest seeds, newest first, and how many it
/// holds in all. A seed the daemon did not change keeps its `Arc`, so a row built from it is
/// reused.
#[derive(Clone, Default)]
pub struct Garden {
    pub profile: String,
    pub seeds: Vec<Arc<Seed>>,
    pub total: i64,
    pub beds: Vec<GardenBed>,
    pub closed_counts: Option<GardenClosedCounts>,
    pub revision: u64,
    pub full_push: u64,
    /// The revision at which something last happened to each seed since the whole garden came.
    pub touched: Arc<HashMap<String, u64>>,
    by_id: Arc<OnceLock<HashMap<String, usize>>>,
}

impl Garden {
    /// The seeds, when they are the profile's that `selected` names; none for another's.
    pub fn of(&self, selected: &str) -> &[Arc<Seed>] {
        if self.profile == selected {
            &self.seeds
        } else {
            &[]
        }
    }

    /// One seed of `selected`'s garden by id, indexed lazily for O(1) lookups across mentions and cards.
    pub fn seed_of(&self, selected: &str, id: &str) -> Option<&Arc<Seed>> {
        if self.profile != selected {
            return None;
        }
        let index = self.by_id.get_or_init(|| {
            self.seeds
                .iter()
                .enumerate()
                .map(|(i, seed)| (seed.id.clone(), i))
                .collect()
        });
        let &at = index.get(id)?;
        self.seeds.get(at)
    }

    /// How many seeds the garden of the profile `selected` names holds.
    pub fn total_of(&self, selected: &str) -> i64 {
        if self.profile == selected {
            self.total
        } else {
            0
        }
    }

    /// The curated beds of the profile `selected` names; none for another's.
    pub fn beds_of(&self, selected: &str) -> &[GardenBed] {
        if self.profile == selected {
            &self.beds
        } else {
            &[]
        }
    }

    /// Exact root-level closed counts of the profile `selected` names, when the daemon sent them.
    pub fn closed_counts_of(&self, selected: &str) -> Option<&GardenClosedCounts> {
        if self.profile == selected {
            self.closed_counts.as_ref()
        } else {
            None
        }
    }
}

#[derive(Clone, Default)]
pub struct Profiles {
    pub all: Vec<Profile>,
    pub selected: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StartFailure {
    pub message: String,
    pub install_command: Option<String>,
}

impl StartFailure {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            install_command: None,
        }
    }

    pub fn with_command(message: impl Into<String>, command: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            install_command: Some(command.into()),
        }
    }
}

impl From<String> for StartFailure {
    fn from(message: String) -> Self {
        Self::plain(message)
    }
}

impl From<&str> for StartFailure {
    fn from(message: &str) -> Self {
        Self::plain(message)
    }
}

impl std::fmt::Display for StartFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)?;
        if let Some(command) = &self.install_command {
            f.write_str(command)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Connection {
    #[default]
    Connecting,
    Connected,
    /// The link lost the daemon, or never reached it, and retries on its own. `start_failed`
    /// says why the last try to start the daemon failed.
    Reconnecting {
        start_failed: Option<StartFailure>,
    },
    /// The link stopped and will not retry: the user has to act.
    Refused(Refusal),
    /// The daemon on the app's port passes the app to its home, and cannot reach it now. That
    /// daemon closes the connection once its dial to the home changes, and the link connects
    /// again; the screen stays until the home answers.
    HomeUnreachable(HomeUnreachable),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HomeUnreachable {
    pub home: String,
    /// How the daemon's dial to the home stands: `dialing`, `refused`, or `off`.
    pub dial: String,
    pub reason: Option<String>,
    /// What the home refused this machine for, such as `build`, while the dial is `refused`.
    pub refusal: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    ProtocolMismatch {
        app: String,
        daemon: String,
    },
    InstanceMismatch {
        app: String,
        daemon: String,
    },
    Unauthorized(String),
    /// Starting the daemon failed, and it left a marker saying a data migration failed: the
    /// user takes the details to someone who can repair the data.
    MigrationFailed(MigrationMarker),
}

/// The daemon's `migration-failure.json`, as the app found it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct MigrationMarker {
    pub path: String,
    /// The file's text, or why it could not be read.
    pub contents: Result<String, String>,
}

impl MigrationMarker {
    /// The marker at `path`, if the daemon left one there.
    pub fn read(path: &std::path::Path) -> Option<MigrationMarker> {
        let contents = match std::fs::read_to_string(path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
            read => read.map_err(|error| error.to_string()),
        };
        Some(MigrationMarker {
            path: path.display().to_string(),
            contents,
        })
    }
}

/// The machine this app runs on: the id its home knows it by, and the home's name when the home
/// runs on another machine. The terminals that run here then go over the app's own link to this
/// machine's daemon, so they keep echoing at local speed, and keep working while the home is
/// away.
#[derive(Clone, Debug, Default)]
pub struct AppMachine {
    pub id: String,
    pub home: Option<String>,
    /// Whether the link to this machine's own daemon has its state.
    pub connected: bool,
    /// The daemon process that link reached; a new one starts its terminals' streams over.
    pub daemon_instance: String,
    /// The sessions that run here, as this machine's daemon last listed them.
    pub sessions: Arc<Vec<Session>>,
    /// The terminal each of those sessions runs in.
    pub terminals: Arc<Vec<TerminalBinding>>,
    /// This machine's settings, as its own daemon last listed them.
    pub settings: Arc<BTreeMap<String, String>>,
    /// This machine's own latest update run: its update of its home, which the home cannot show
    /// while it refuses this machine and which the home's next answer settles, or its update from
    /// its source, which brings the home along.
    pub update_run: Option<Arc<UpdateRun>>,
}

impl PartialEq for AppMachine {
    fn eq(&self, other: &AppMachine) -> bool {
        self.id == other.id
            && self.home == other.home
            && self.connected == other.connected
            && self.daemon_instance == other.daemon_instance
            && Arc::ptr_eq(&self.sessions, &other.sessions)
            && Arc::ptr_eq(&self.terminals, &other.terminals)
            && Arc::ptr_eq(&self.settings, &other.settings)
            && match (&self.update_run, &other.update_run) {
                (Some(ours), Some(theirs)) => Arc::ptr_eq(ours, theirs),
                (None, None) => true,
                _ => false,
            }
    }
}

impl AppMachine {
    /// Whether the session `host` names runs on this machine while its home runs on another,
    /// so this machine's own daemon serves it.
    pub fn runs(&self, host: Option<&str>) -> bool {
        self.home.is_some() && !self.id.is_empty() && host == Some(self.id.as_str())
    }
}

/// One profile's drafts. `profile` is empty until the daemon sent them.
#[derive(Clone, Debug, Default)]
pub struct Drafts {
    pub profile: String,
    of: BTreeMap<DraftKind, BTreeMap<String, Arc<Draft>>>,
}

/// An upload that ends says so in the draft it belongs to, without a new generation.
fn files_changed(held: &Draft, draft: &Draft) -> bool {
    let files = |draft: &Draft| -> Vec<(String, bool)> {
        (draft.files.iter().flatten())
            .map(|file| (file.attachment.id.clone(), file.ready))
            .collect()
    };
    files(held) != files(draft)
}

impl Drafts {
    fn all(profile: &str, drafts: Vec<Draft>) -> Drafts {
        let mut held = Drafts {
            profile: profile.to_owned(),
            ..Drafts::default()
        };
        drafts.into_iter().for_each(|draft| _ = held.take(draft));
        held
    }

    fn take(&mut self, draft: Draft) -> bool {
        let kind = self.of.entry(draft.owner.kind.clone()).or_default();
        let news = kind.get(&draft.owner.id).is_none_or(|held| {
            draft.generation > held.generation
                || draft.generation == held.generation && files_changed(held, &draft)
        });
        if !news {
            return false;
        }
        kind.insert(draft.owner.id.clone(), Arc::new(draft));
        true
    }

    fn forget(&mut self, kind: &DraftKind, id: &str) {
        if let Some(kind) = self.of.get_mut(kind) {
            kind.remove(id);
        }
    }

    pub fn get(&self, kind: &DraftKind, id: &str) -> Option<&Arc<Draft>> {
        self.of.get(kind)?.get(id)
    }
}

/// Which slices of `Facts` a change touched, and which a window reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Slices(u64);

impl Slices {
    pub const NONE: Slices = Slices(0);
    pub const CONNECTION: Slices = Slices(1);
    pub const SESSIONS: Slices = Slices(1 << 1);
    pub const PROFILES: Slices = Slices(1 << 2);
    pub const DESKTOPS: Slices = Slices(1 << 3);
    pub const SETTINGS: Slices = Slices(1 << 4);
    pub const OUTPOSTS: Slices = Slices(1 << 5);
    pub const TILE_CONTENTS: Slices = Slices(1 << 6);
    pub const GARDEN: Slices = Slices(1 << 7);
    pub const ASKS: Slices = Slices(1 << 8);
    pub const CLOSES: Slices = Slices(1 << 9);
    pub const KEPT_CONVERSATIONS: Slices = Slices(1 << 10);
    pub const GITHUB: Slices = Slices(1 << 11);
    pub const WORKTREES: Slices = Slices(1 << 12);
    pub const GIT_OPERATIONS: Slices = Slices(1 << 13);
    pub const TASKS: Slices = Slices(1 << 14);
    pub const NOTIFICATIONS: Slices = Slices(1 << 15);
    pub const VENTS: Slices = Slices(1 << 16);
    pub const UPDATE_RUN: Slices = Slices(1 << 17);
    pub const PULL_REQUESTS: Slices = Slices(1 << 18);
    pub const PLUGINS: Slices = Slices(1 << 19);
    pub const DELEGATION: Slices = Slices(1 << 20);
    pub const PHONES: Slices = Slices(1 << 21);
    pub const SENDERS: Slices = Slices(1 << 22);
    pub const HARNESSES: Slices = Slices(1 << 23);
    pub const FILES: Slices = Slices(1 << 24);
    pub const CREW: Slices = Slices(1 << 25);
    pub const CAPTURE_READS: Slices = Slices(1 << 26);
    pub const SHARED_CODEX: Slices = Slices(1 << 27);
    pub const AUTOMATIONS: Slices = Slices(1 << 28);
    pub const MACHINE: Slices = Slices(1 << 29);
    pub const HOME_PATHS: Slices = Slices(1 << 30);
    pub const CHATS: Slices = Slices(1 << 31);
    pub const MODULES: Slices = Slices(1 << 32);
    pub const BOTS: Slices = Slices(1 << 33);
    pub const DRAFTS: Slices = Slices(1 << 34);
    pub const QUEUE: Slices = Slices(1 << 35);
    pub const ALL: Slices = Slices(u64::MAX);

    pub const fn union(self, other: Slices) -> Slices {
        Slices(self.0 | other.0)
    }

    pub fn intersects(self, other: Slices) -> bool {
        self.0 & other.0 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl std::ops::BitOr for Slices {
    type Output = Slices;
    fn bitor(self, other: Slices) -> Slices {
        Slices(self.0 | other.0)
    }
}

impl std::ops::BitOrAssign for Slices {
    fn bitor_assign(&mut self, other: Slices) {
        self.0 |= other.0;
    }
}

type Notify = dyn Fn(&Facts, Slices) + Send + Sync;

struct Subscriber {
    id: u64,
    reads: Slices,
    notify: Box<Notify>,
}

#[derive(Default)]
struct Inner {
    facts: Facts,
    subscribers: Vec<Subscriber>,
    next_id: u64,
}

/// One per process. The link writes it from its own thread; each window subscribes to the
/// slices it reads and hears only about changes to those.
#[derive(Clone, Default)]
pub struct Store(Arc<Mutex<Inner>>);

/// Ends its subscription when dropped.
pub struct Subscription {
    store: Weak<Mutex<Inner>>,
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(store) = self.store.upgrade() {
            store.lock().subscribers.retain(|s| s.id != self.id);
        }
    }
}

impl Store {
    pub fn facts(&self) -> Facts {
        self.0.lock().facts.clone()
    }

    /// Calls `notify` now with every slice, then on the link's thread after each change to a
    /// slice in `reads`, in the order the changes happen. `notify` runs while the store is
    /// locked, so it hands the facts on and must not call the store.
    pub fn subscribe(
        &self,
        reads: Slices,
        notify: impl Fn(&Facts, Slices) + Send + Sync + 'static,
    ) -> Subscription {
        let mut inner = self.0.lock();
        notify(&inner.facts, Slices::ALL);
        let id = inner.next_id;
        inner.next_id += 1;
        inner.subscribers.push(Subscriber {
            id,
            reads,
            notify: Box::new(notify),
        });
        Subscription {
            store: Arc::downgrade(&self.0),
            id,
        }
    }

    pub(crate) fn set_connection(&self, connection: Connection) {
        self.change(|facts| {
            if facts.connection == connection {
                return Slices::NONE;
            }
            facts.connection = connection;
            Slices::CONNECTION
        });
    }

    pub(crate) fn set_home_unreachable(&self, away: HomeUnreachable, fresh: bool) {
        self.change(|facts| {
            let connection = Connection::HomeUnreachable(away);
            let changed = facts.connection != connection;
            facts.connection = connection;
            if changed || fresh {
                Slices::CONNECTION
            } else {
                Slices::NONE
            }
        });
    }

    pub(crate) fn home_closed(&self, next: Option<Connection>) {
        self.change(|facts| {
            facts.home_closes += 1;
            let cleared_mcp_url = facts.mcp_url.is_some();
            facts.mcp_url = Arc::default();
            if let Some(connection) = next {
                facts.connection = connection;
            }
            if cleared_mcp_url {
                Slices::CONNECTION | Slices::SENDERS
            } else {
                Slices::CONNECTION
            }
        });
    }

    pub(crate) fn set_machine_connected(&self, connected: bool) {
        self.change_machine(|machine| machine.connected = connected);
    }

    pub(crate) fn machine_greeted(
        &self,
        daemon_instance: String,
        sessions: Vec<Session>,
        terminals: Vec<TerminalBinding>,
        settings: BTreeMap<String, String>,
        update_run: Option<UpdateRun>,
    ) {
        self.change_machine(|machine| {
            machine.connected = true;
            machine.daemon_instance = daemon_instance;
            machine.sessions = Arc::new(sessions);
            machine.terminals = Arc::new(terminals);
            machine.settings = Arc::new(settings);
            machine.update_run = update_run.map(Arc::new);
        });
    }

    pub(crate) fn set_machine_settings(&self, settings: BTreeMap<String, String>) {
        self.change_machine(|machine| machine.settings = Arc::new(settings));
    }

    pub(crate) fn set_machine_update_run(&self, run: UpdateRun) {
        self.change_machine(|machine| machine.update_run = Some(Arc::new(run)));
    }

    pub(crate) fn set_held_terminals(&self, bindings: Vec<TerminalBinding>) {
        let held = held_in_place_of_panes(bindings);
        self.change(|facts| {
            let same = |a: &TerminalBinding, b: &TerminalBinding| {
                (
                    &a.terminal_id,
                    &a.session_id,
                    &a.ask_id,
                    &a.move_check,
                    a.chat_sign_in.as_ref().map(|s| &s.agent),
                ) == (
                    &b.terminal_id,
                    &b.session_id,
                    &b.ask_id,
                    &b.move_check,
                    b.chat_sign_in.as_ref().map(|s| &s.agent),
                )
            };
            if facts.held_terminals.len() == held.len()
                && facts
                    .held_terminals
                    .iter()
                    .zip(&held)
                    .all(|(a, b)| same(a, b))
            {
                return Slices::NONE;
            }
            facts.held_terminals = Arc::new(held);
            Slices::ASKS
        });
    }

    pub(crate) fn set_machine_terminals(&self, terminals: Vec<TerminalBinding>) {
        self.change_machine(|machine| machine.terminals = Arc::new(terminals));
    }

    pub(crate) fn change_machine_sessions(&self, change: impl FnOnce(&mut Vec<Session>)) {
        self.change_machine(|machine| {
            let mut sessions = (*machine.sessions).clone();
            change(&mut sessions);
            machine.sessions = Arc::new(sessions);
        });
    }

    fn change_machine(&self, change: impl FnOnce(&mut AppMachine)) {
        self.change(|facts| {
            let mut machine = facts.machine.clone();
            change(&mut machine);
            if machine == facts.machine {
                return Slices::NONE;
            }
            facts.machine = machine;
            Slices::MACHINE
        });
    }

    pub(crate) fn apply_initial_state(&self, state: InitialStateMessage) {
        self.change(|facts| {
            facts.connection = Connection::Connected;
            facts.machine.update_run = facts
                .machine
                .update_run
                .take()
                .filter(|run| run.install_kind != "home");
            facts.daemon_instance = state.daemon_instance_id.unwrap_or_default();
            facts.sessions = Arc::new(state.sessions.unwrap_or_default());
            facts.session_revisions = Arc::new(SessionRevisions::all(
                &facts.sessions,
                facts.session_revisions.last,
            ));
            if state.selected_profile_id.as_ref().map(ProfileID::as_str)
                != Some(facts.profiles.selected.as_str())
            {
                facts.modules = Arc::default();
                facts.module_data = Arc::default();
                facts.module_programs = Arc::default();
                facts.module_problems = Arc::default();
            } else if facts.module_data.contains_key(SURFACES) {
                Arc::make_mut(&mut facts.module_data).remove(SURFACES);
            }
            facts.shared_codex = Arc::new(Some(SharedCodex {
                profile_id: state
                    .selected_profile_id
                    .clone()
                    .unwrap_or_default()
                    .into_inner(),
                state: state.shared_codex,
            }));
            facts.profiles = Arc::new(Profiles {
                all: state.profiles.unwrap_or_default(),
                selected: state.selected_profile_id.unwrap_or_default().into_inner(),
            });
            facts.desktops = arrived(state.desktops.unwrap_or_default());
            if let Some(kept) = facts.tile_contents.held_by(&facts.desktops) {
                facts.tile_contents = Arc::new(kept);
            }
            facts.settings = Arc::new(state.settings.unwrap_or_default());
            facts.profile_settings_ready = true;
            facts.outposts = Arc::new(state.outposts.unwrap_or_default());
            facts.home_name = state.home_name.unwrap_or_default();
            facts.home_machine_id = state.home_machine_id.unwrap_or_default();
            facts.home_groups = state.home_groups.unwrap_or_default();
            facts.home_build = state.home_build.unwrap_or_default();
            facts.crew = Arc::new(state.crew.unwrap_or_default());
            facts.bots = Arc::new(state.bots.unwrap_or_default());
            let seeds: Vec<Arc<Seed>> = state
                .seeds
                .unwrap_or_default()
                .into_iter()
                .map(Arc::new)
                .collect();
            facts.garden = Arc::new(Garden {
                profile: facts.profiles.selected.clone(),
                total: state.seeds_total.unwrap_or(seeds.len() as i64),
                seeds,
                beds: state.garden_beds.unwrap_or_default(),
                closed_counts: state.garden_closed_counts,
                revision: facts.garden.revision + 1,
                full_push: facts.garden.full_push + 1,
                touched: Arc::default(),
                by_id: Arc::default(),
            });
            facts.asks = Arc::new(state.asks.unwrap_or_default());
            facts.queue_order = Arc::new(state.queue_order);
            facts.drafts = Arc::new(Drafts::all(
                &facts.profiles.selected,
                state.drafts.unwrap_or_default(),
            ));
            facts.held_terminals = Arc::new(held_in_place_of_panes(
                state.terminal_bindings.unwrap_or_default(),
            ));
            facts.warnings = Arc::new(state.warnings.unwrap_or_default());
            facts.vents = Arc::new(state.vents.unwrap_or_default());
            facts.update_run = Arc::new(state.update_run);
            facts.pull_requests = Arc::new(PullRequests {
                prs: state.prs.unwrap_or_default(),
                repos: state.repos.unwrap_or_default(),
                authors: state.authors.unwrap_or_default(),
                rate_limited_until: facts.pull_requests.rate_limited_until.clone(),
            });
            facts.github = Arc::new(GitHub {
                hosts: state.github_hosts.unwrap_or_default(),
                polling_off_reason: state.github_polling_off_reason.filter(|r| !r.is_empty()),
            });
            facts.git_running = Arc::default();
            facts.home_paths = Arc::default();
            facts.mcp_url = Arc::default();
            Slices::ALL
        });
    }

    pub(crate) fn set_settings(
        &self,
        profile_id: Option<String>,
        settings: BTreeMap<String, String>,
    ) {
        self.change(|facts| {
            if let Some(profile) = profile_id.filter(|p| !p.is_empty())
                && !facts.profiles.selected.is_empty()
                && profile != facts.profiles.selected
            {
                return Slices::NONE;
            }
            let became_ready = !facts.profile_settings_ready;
            facts.profile_settings_ready = true;
            if *facts.settings == settings {
                return if became_ready {
                    Slices::SETTINGS
                } else {
                    Slices::NONE
                };
            }
            facts.settings = Arc::new(settings);
            Slices::SETTINGS
        });
    }

    pub(crate) fn set_github(&self, github: GitHub) {
        self.change(|facts| {
            if *facts.github == github {
                return Slices::NONE;
            }
            facts.github = Arc::new(github);
            Slices::GITHUB
        });
    }

    /// The feed's counts; `changed` says the feed itself changed, as a broadcast does and a
    /// list answer does not.
    pub(crate) fn count_notifications(
        &self,
        unread: u32,
        unread_critical: u32,
        critical_title: Option<String>,
        changed: bool,
    ) {
        self.change(|facts| {
            let was = facts.notifications.clone();
            let n = &mut facts.notifications;
            n.unread = unread;
            n.unread_critical = unread_critical;
            n.critical_title = critical_title.filter(|_| unread_critical > 0);
            n.changes += u64::from(changed);
            if *n == was {
                return Slices::NONE;
            }
            Slices::NOTIFICATIONS
        });
    }

    pub(crate) fn set_plugins(&self, plugins: Plugins) {
        self.change(|facts| {
            facts.plugins = Arc::new(plugins);
            Slices::PLUGINS
        });
    }

    pub(crate) fn set_shared_codex(&self, profile_id: String, state: Option<SharedCodexState>) {
        self.change(|facts| {
            facts.shared_codex = Arc::new(Some(SharedCodex { profile_id, state }));
            Slices::SHARED_CODEX
        });
    }

    pub(crate) fn set_harnesses(&self, harnesses: Vec<Harness>) {
        self.change(|facts| {
            facts.harnesses = Arc::new(harnesses);
            facts.harnesses_loaded = true;
            Slices::HARNESSES
        });
    }

    pub(crate) fn set_machine(&self, id: String, home: Option<String>) {
        self.change(|facts| {
            if facts.machine.id == id && facts.machine.home == home {
                return Slices::NONE;
            }
            facts.machine = match home {
                Some(_) if facts.machine.id == id => AppMachine {
                    home,
                    ..facts.machine.clone()
                },
                _ => AppMachine {
                    id,
                    home,
                    ..AppMachine::default()
                },
            };
            Slices::CONNECTION | Slices::OUTPOSTS | Slices::MACHINE
        });
    }

    pub(crate) fn set_outposts(
        &self,
        outposts: Vec<OutpostInfo>,
        home_name: Option<String>,
        home_groups: Option<Vec<String>>,
    ) {
        self.change(|facts| {
            facts.outposts = Arc::new(outposts);
            facts.home_name = home_name.unwrap_or_default();
            facts.home_groups = home_groups.unwrap_or_default();
            Slices::OUTPOSTS
        });
    }

    /// The selected profile's whole garden window, as the daemon sends it on connect and profile
    /// switch. A window for another profile arrived late and is dropped.
    pub(crate) fn set_garden(
        &self,
        profile: String,
        seeds: Vec<Seed>,
        total: i64,
        beds: Vec<GardenBed>,
        closed_counts: Option<GardenClosedCounts>,
    ) {
        self.change(|facts| {
            if facts.profiles.selected != profile {
                return Slices::NONE;
            }
            facts.garden = Arc::new(Garden {
                profile,
                seeds: seeds.into_iter().map(Arc::new).collect(),
                total,
                beds,
                closed_counts,
                revision: facts.garden.revision + 1,
                full_push: facts.garden.full_push + 1,
                touched: Arc::default(),
                by_id: Arc::default(),
            });
            Slices::GARDEN
        });
    }

    /// The selected profile's curated beds, as the daemon pushes them on bed changes.
    pub(crate) fn set_garden_beds(&self, profile: String, beds: Vec<GardenBed>) {
        self.change(|facts| {
            if facts.profiles.selected != profile {
                return Slices::NONE;
            }
            let (seeds, total, closed_counts, by_id) = if facts.garden.profile == profile {
                (
                    facts.garden.seeds.clone(),
                    facts.garden.total,
                    facts.garden.closed_counts.clone(),
                    facts.garden.by_id.clone(),
                )
            } else {
                (Vec::new(), 0, None, Arc::default())
            };
            facts.garden = Arc::new(Garden {
                profile,
                seeds,
                total,
                beds,
                closed_counts,
                revision: facts.garden.revision + 1,
                full_push: facts.garden.full_push,
                touched: facts.garden.touched.clone(),
                by_id,
            });
            Slices::GARDEN
        });
    }

    /// The garden window in the daemon's `order`, from the seeds that changed and the ones this
    /// store already holds. A change for another garden than the selected profile's one held is
    /// dropped: the whole window of the new profile comes first.
    pub(crate) fn change_garden(
        &self,
        profile: String,
        order: Vec<String>,
        changed: Vec<Seed>,
        total: i64,
        closed_counts: Option<GardenClosedCounts>,
        touched: Vec<String>,
    ) {
        self.change(|facts| {
            if facts.garden.profile != profile || facts.profiles.selected != profile {
                return Slices::NONE;
            }
            let mut known: std::collections::HashMap<&str, &Arc<Seed>> = facts
                .garden
                .seeds
                .iter()
                .map(|s| (s.id.as_str(), s))
                .collect();
            let changed: Vec<Arc<Seed>> = changed.into_iter().map(Arc::new).collect();
            for seed in &changed {
                known.insert(seed.id.as_str(), seed);
            }
            let mut missing = Vec::new();
            let seeds = order
                .iter()
                .filter_map(|id| {
                    let seed = known.get(id.as_str()).map(|s| Arc::clone(s));
                    if seed.is_none() {
                        missing.push(id.as_str());
                    }
                    seed
                })
                .collect();
            if !missing.is_empty() {
                eprintln!(
                    "attn-app: a garden change lists seeds this app never received: {}",
                    missing.join(", ")
                );
            }
            let revision = facts.garden.revision + 1;
            let mut touched_at = facts.garden.touched.clone();
            let changed = changed.iter().map(|seed| seed.id.clone());
            for id in changed.chain(touched) {
                Arc::make_mut(&mut touched_at).insert(id, revision);
            }
            facts.garden = Arc::new(Garden {
                profile,
                seeds,
                total,
                beds: facts.garden.beds.clone(),
                closed_counts: closed_counts.or_else(|| facts.garden.closed_counts.clone()),
                revision,
                full_push: facts.garden.full_push,
                touched: touched_at,
                by_id: Arc::default(),
            });
            Slices::GARDEN
        });
    }

    /// A profile's asks; another profile's change nothing here.
    pub(crate) fn set_asks(&self, profile: &str, asks: Vec<Ask>) {
        self.change(|facts| {
            if profile != facts.profiles.selected {
                return Slices::NONE;
            }
            if asks.iter().any(|ask| facts.asks_read.contains_key(&ask.id)) {
                let read = Arc::make_mut(&mut facts.asks_read);
                asks.iter().for_each(|ask| _ = read.remove(&ask.id));
            }
            facts.asks = Arc::new(asks);
            Slices::ASKS
        });
    }

    /// The order of a profile's queue. One that the home made before the order shown changes nothing.
    pub(crate) fn set_queue_order(&self, profile: &str, order: Option<QueueOrder>) {
        self.change(|facts| {
            let shown = facts.queue_order.as_ref().as_ref();
            let news = match (shown, order.as_ref()) {
                (Some(shown), Some(sent)) => sent.revision > shown.revision,
                (None, None) => false,
                _ => true,
            };
            if profile != facts.profiles.selected || !news {
                return Slices::NONE;
            }
            facts.queue_order = Arc::new(order);
            Slices::QUEUE
        });
    }

    pub(crate) fn set_drafts(&self, profile: &str, drafts: Vec<Draft>) {
        self.change(|facts| {
            if profile != facts.profiles.selected {
                return Slices::NONE;
            }
            facts.drafts = Arc::new(Drafts::all(profile, drafts));
            Slices::DRAFTS
        });
    }

    pub(crate) fn set_draft(&self, profile: &str, draft: Draft) {
        self.change(|facts| {
            if profile != facts.drafts.profile || !Arc::make_mut(&mut facts.drafts).take(draft) {
                return Slices::NONE;
            }
            Slices::DRAFTS
        });
    }

    pub(crate) fn set_plot_read(&self, read: GardenPlotReadMessage) {
        self.change(|facts| {
            Arc::make_mut(&mut facts.plots_read).insert(read.seed_id.clone(), read);
            Slices::GARDEN
        });
    }

    pub(crate) fn set_ask_read(&self, id: String, ask: Option<Ask>) {
        self.change(|facts| {
            if facts.asks.iter().any(|listed| listed.id == id) {
                return Slices::NONE;
            }
            Arc::make_mut(&mut facts.asks_read).insert(id, ask);
            Slices::ASKS
        });
    }

    /// A profile's vents; another profile's change nothing here.
    pub(crate) fn set_vents(&self, profile: &str, vents: Vec<Vent>) {
        self.change(|facts| {
            if profile != facts.profiles.selected {
                return Slices::NONE;
            }
            facts.vents = Arc::new(vents);
            Slices::VENTS
        });
    }

    pub(crate) fn change_pull_requests(&self, change: impl FnOnce(&mut PullRequests)) {
        self.change(|facts| {
            change(Arc::make_mut(&mut facts.pull_requests));
            Slices::PULL_REQUESTS
        });
    }

    pub(crate) fn set_phones(&self, phones: PhonesUpdatedMessage) {
        self.change(|facts| {
            facts.phones = Arc::new(Some(phones));
            Slices::PHONES
        });
    }

    pub(crate) fn set_home_paths(&self, paths: HomePathsResult) {
        self.change(|facts| {
            facts.home_paths = Arc::new(Some(paths));
            Slices::HOME_PATHS
        });
    }

    pub(crate) fn set_senders(&self, message: SendersUpdatedMessage) {
        self.change(|facts| {
            facts.senders = Arc::new(Some(message.senders));
            facts.sender_pairing = Arc::new(message.request);
            facts.mcp_url = Arc::new(message.mcp_url);
            Slices::SENDERS
        });
    }

    /// A module's files for a profile; only the selected profile's are kept.
    pub(crate) fn set_module(&self, event: ModuleSourceEvent) {
        self.change(|facts| {
            if event.profile_id.as_str() != facts.profiles.selected {
                return Slices::NONE;
            }
            let source = ModuleSource {
                title: event.title,
                version: event.version,
                built_in: event.built_in == Some(true) && event.version == 0,
                origin: event.origin,
                files: Arc::new(event.files),
                screens: event.screens,
                commands: event.commands,
            };
            if let Some(had) = facts.modules.get(&event.module)
                && had.runs_as(&source)
            {
                if same_origin(had.origin.as_ref(), source.origin.as_ref()) {
                    return Slices::NONE;
                }
                let mut updated = (**had).clone();
                updated.origin = source.origin;
                Arc::make_mut(&mut facts.modules).insert(event.module, Arc::new(updated));
                return Slices::MODULES;
            }
            Arc::make_mut(&mut facts.module_problems).remove(&event.module);
            Arc::make_mut(&mut facts.modules).insert(event.module, Arc::new(source));
            Slices::MODULES
        });
    }

    /// Replaces every module of the selected profile with its data and its programs, at once. A
    /// module that runs as before, and data that is as it was, keep their pointers. The home sends
    /// each module's folder after it.
    pub(crate) fn set_modules(&self, event: ModuleSourcesEvent) {
        self.change(|facts| {
            if event.profile_id.as_str() != facts.profiles.selected {
                return Slices::NONE;
            }
            let mut modules = BTreeMap::new();
            let mut programs = BTreeMap::new();
            let mut data: BTreeMap<String, Arc<ModuleData>> = (facts.module_data.get(SURFACES))
                .map(|surfaces| (SURFACES.to_owned(), surfaces.clone()))
                .into_iter()
                .collect();
            for loaded in event.modules {
                let source = ModuleSource {
                    title: loaded.title,
                    version: loaded.version,
                    built_in: loaded.built_in == Some(true) && loaded.version == 0,
                    origin: loaded.origin,
                    files: Arc::new(loaded.files),
                    screens: loaded.screens,
                    commands: loaded.commands,
                };
                let source = match facts.modules.get(&loaded.module) {
                    Some(had) if had.runs_as(&source) => {
                        if same_origin(had.origin.as_ref(), source.origin.as_ref()) {
                            had.clone()
                        } else {
                            let mut updated = (**had).clone();
                            updated.origin = source.origin;
                            Arc::new(updated)
                        }
                    }
                    _ => Arc::new(source),
                };
                modules.insert(loaded.module.clone(), source);
                programs.insert(loaded.module.clone(), states(loaded.programs));
                if !loaded.data.is_empty() {
                    let values = ModuleData::Map(
                        (loaded.data.into_iter())
                            .map(|(name, value)| (name, Arc::new(ModuleData::of(value))))
                            .collect(),
                    );
                    let values = (facts.module_data.get(&loaded.module))
                        .filter(|had| ***had == values)
                        .cloned()
                        .unwrap_or_else(|| Arc::new(values));
                    data.insert(loaded.module, values);
                }
            }
            facts.modules = Arc::new(modules);
            facts.module_data = Arc::new(data);
            facts.module_programs = Arc::new(programs);
            facts.module_problems = Arc::default();
            Slices::MODULES
        });
    }

    pub(crate) fn remove_module(&self, profile: &str, module: &str) {
        self.change(|facts| {
            let known =
                facts.modules.contains_key(module) || facts.module_problems.contains_key(module);
            if profile != facts.profiles.selected || !known {
                return Slices::NONE;
            }
            Arc::make_mut(&mut facts.module_problems).remove(module);
            Arc::make_mut(&mut facts.modules).remove(module);
            Arc::make_mut(&mut facts.module_data).remove(module);
            if facts.module_programs.contains_key(module) {
                Arc::make_mut(&mut facts.module_programs).remove(module);
            }
            Slices::MODULES
        });
    }

    pub(crate) fn set_module_problems(&self, event: ModuleProblemsEvent) {
        self.change(|facts| {
            if event.profile_id.as_str() != facts.profiles.selected {
                return Slices::NONE;
            }
            let problems: Vec<ModuleLoadProblem> = (event.problems.into_iter())
                .map(|problem| ModuleLoadProblem {
                    file: problem.file,
                    line: problem.line,
                    text: problem.text,
                })
                .collect();
            if facts.module_problems.get(&event.module) == Some(&problems) {
                return Slices::NONE;
            }
            Arc::make_mut(&mut facts.module_problems).insert(event.module, problems);
            Slices::MODULES
        });
    }

    pub(crate) fn set_module_programs(&self, event: ModuleProgramsEvent) {
        self.change(|facts| {
            if event.profile_id.as_str() != facts.profiles.selected {
                return Slices::NONE;
            }
            let programs = states(event.programs);
            if facts.module_programs.get(&event.module) == Some(&programs) {
                return Slices::NONE;
            }
            Arc::make_mut(&mut facts.module_programs).insert(event.module, programs);
            Slices::MODULES
        });
    }

    pub(crate) fn change_module_data(&self, event: ModuleDataChangedEvent) {
        self.change(|facts| {
            if event.profile_id.as_str() != facts.profiles.selected || event.changes.is_empty() {
                return Slices::NONE;
            }
            let all = Arc::make_mut(&mut facts.module_data);
            let data = Arc::make_mut(all.entry(event.module).or_default());
            for change in event.changes {
                data.change(&change.path, change.value);
            }
            Slices::MODULES
        });
    }

    pub(crate) fn set_crew(&self, crew: Vec<CrewMember>) {
        self.change(|facts| {
            facts.crew = Arc::new(crew);
            Slices::CREW
        });
    }

    pub(crate) fn set_bots(&self, profile: &str, bots: Vec<Bot>) {
        self.change(|facts| {
            if profile != facts.profiles.selected {
                return Slices::NONE;
            }
            facts.bots_changed += 1;
            if facts.bots.len() == bots.len()
                && facts.bots.iter().zip(&bots).all(|(a, b)| same_bot(a, b))
            {
                return Slices::BOTS;
            }
            if facts
                .bot_versions
                .keys()
                .any(|id| !bots.iter().any(|b| b.id == *id))
            {
                Arc::make_mut(&mut facts.bot_versions)
                    .retain(|id, _| bots.iter().any(|b| b.id == *id));
            }
            let is_there = |id: &String| bots.iter().any(|b| b.id == *id);
            if !facts.bot_memory.keys().all(is_there) {
                Arc::make_mut(&mut facts.bot_memory).retain(|id, _| is_there(id));
            }
            let held = &facts.bot_skills;
            let ids = held
                .shown
                .keys()
                .chain(held.changes.keys().map(|change| &change.bot));
            if !ids.clone().all(is_there) {
                let held = Arc::make_mut(&mut facts.bot_skills);
                held.shown.retain(|id, _| is_there(id));
                held.changes.retain(|change, _| is_there(&change.bot));
            }
            facts.bots = Arc::new(bots);
            Slices::BOTS
        });
    }

    pub(crate) fn set_bot_exchanges(&self, exchanges: Vec<BotExchange>) {
        self.change(|facts| {
            let held = |new: &BotExchange| {
                (facts.bot_exchanges.get(&new.id))
                    .is_some_and(|held| serde_json::json!(held) == serde_json::json!(new))
            };
            if exchanges.iter().all(held) {
                return Slices::NONE;
            }
            let read = (exchanges.into_iter()).map(|exchange| (exchange.id.clone(), exchange));
            Arc::make_mut(&mut facts.bot_exchanges).extend(read);
            Slices::BOTS
        });
    }

    pub(crate) fn set_bot_memory(&self, bot: String, memory: Vec<BotFact>) {
        self.change(|facts| {
            if !facts.bots.iter().any(|b| b.id == bot) {
                return Slices::NONE;
            }
            Arc::make_mut(&mut facts.bot_memory).insert(bot, memory);
            Slices::BOTS
        });
    }

    pub(crate) fn set_bot_skills(&self, bot: String, skills: Vec<BotSkillShown>) {
        self.change_bot_skills(&bot.clone(), |held| {
            held.shown.insert(bot, skills);
        });
    }

    pub(crate) fn set_bot_skill_change(
        &self,
        asked: SkillChangeRef,
        change: Option<BotSkillChange>,
    ) {
        self.change_bot_skills(&asked.bot.clone(), |held| {
            held.changes.insert(asked, change);
        });
    }

    fn change_bot_skills(&self, bot: &str, change: impl FnOnce(&mut BotSkills)) {
        self.change(|facts| {
            if !facts.bots.iter().any(|b| b.id == bot) {
                return Slices::NONE;
            }
            change(Arc::make_mut(&mut facts.bot_skills));
            Slices::BOTS
        });
    }

    pub(crate) fn set_bot_versions(&self, bot: String, versions: Vec<BotVersion>) {
        self.change(|facts| {
            if !facts.bots.iter().any(|b| b.id == bot) {
                return Slices::NONE;
            }
            Arc::make_mut(&mut facts.bot_versions).insert(bot, versions);
            Slices::BOTS
        });
    }

    pub(crate) fn set_capture_read(&self, capture: String, read_at: Option<String>) {
        self.change(|facts| {
            Arc::make_mut(&mut facts.capture_reads).insert(capture, read_at);
            Slices::CAPTURE_READS
        });
    }

    pub(crate) fn set_update_run(&self, run: UpdateRun) {
        self.change(|facts| {
            facts.update_run = Arc::new(Some(run));
            Slices::UPDATE_RUN
        });
    }

    pub(crate) fn tasks_changed(&self) {
        self.change(|facts| {
            facts.tasks_changed += 1;
            Slices::TASKS
        });
    }

    pub(crate) fn delegation_changed(&self) {
        self.change(|facts| {
            facts.delegation_changed += 1;
            Slices::DELEGATION
        });
    }

    pub(crate) fn harness_models_changed(&self, harness: String, kind: String) {
        self.change(|facts| {
            *Arc::make_mut(&mut facts.harness_models_changed)
                .entry((harness, kind))
                .or_default() += 1;
            Slices::HARNESSES
        });
    }

    pub(crate) fn automations_changed(&self, ids: Vec<i64>) {
        self.change(|facts| {
            facts.automations_changed += 1;
            let changes = Arc::make_mut(&mut facts.automation_changes);
            changes.extend(ids.into_iter().map(|id| (id, facts.automations_changed)));
            Slices::AUTOMATIONS
        });
    }

    /// Takes in what a read of the automations `asked` for found, or of every automation when it
    /// named none: one that was asked for and not found is gone.
    pub(crate) fn set_automations(
        &self,
        profile: &str,
        asked: Option<Vec<i64>>,
        found: Vec<AutomationState>,
    ) {
        self.change(|facts| {
            if profile != facts.profiles.selected {
                return Slices::NONE;
            }
            let automations = Arc::make_mut(&mut facts.automations);
            match asked {
                Some(asked) => automations.retain(|id, _| !asked.contains(id)),
                None => automations.clear(),
            }
            automations.extend(found.into_iter().map(|a| (a.id, a)));
            Arc::make_mut(&mut facts.automation_versions)
                .retain(|id, _| facts.automations.contains_key(id));
            Slices::AUTOMATIONS
        });
    }

    pub(crate) fn set_automation_versions(&self, id: i64, versions: Vec<AutomationVersion>) {
        self.change(|facts| {
            if !facts.automations.contains_key(&id) {
                return Slices::NONE;
            }
            Arc::make_mut(&mut facts.automation_versions).insert(id, versions);
            Slices::AUTOMATIONS
        });
    }

    pub(crate) fn kept_conversations_changed(&self) {
        self.change(|facts| {
            facts.kept_conversations += 1;
            Slices::KEPT_CONVERSATIONS
        });
    }

    pub(crate) fn files_changed(&self, root: String, paths: Vec<String>) {
        self.change(|facts| {
            *Arc::make_mut(&mut facts.file_changes)
                .entry(root.clone())
                .or_default() += 1;
            let events = Arc::make_mut(&mut facts.file_change_events);
            events.seq += 1;
            let kept = if paths.len() > FILE_CHANGE_PATHS_CAP || paths.iter().any(|p| p == ".") {
                None
            } else {
                Some(paths)
            };
            events.recent.push(FileChangeBatch { root, paths: kept });
            if let Some(excess) = events.recent.len().checked_sub(FILE_CHANGES_KEPT)
                && excess > 0
            {
                events.recent.drain(..excess);
            }
            Slices::FILES
        });
    }

    pub(crate) fn observe_worktrees(&self, worktrees: Vec<Worktree>) {
        self.change(|facts| {
            let pushes = Arc::make_mut(&mut facts.worktrees);
            for worktree in worktrees {
                pushes.seq += 1;
                pushes
                    .observed
                    .insert(worktree.path.clone(), (pushes.seq, worktree));
            }
            Slices::WORKTREES
        });
    }

    pub(crate) fn sweep_worktree(&self, entry: WorktreeSweepEntry) {
        self.change(|facts| {
            let pushes = Arc::make_mut(&mut facts.worktrees);
            pushes.seq += 1;
            pushes.observed.remove(&entry.path);
            pushes.swept.push((pushes.seq, entry));
            let over = pushes.swept.len().saturating_sub(SWEEPS_KEPT);
            pushes.swept.drain(..over);
            Slices::WORKTREES
        });
    }

    pub(crate) fn git_operation(&self, operation: GitOperation) {
        self.change(|facts| {
            let running = Arc::make_mut(&mut facts.git_running);
            match (operation.status.as_str(), operation.path) {
                ("running", Some(path)) => {
                    running.insert(operation.id, path);
                }
                _ => {
                    if running.remove(&operation.id).is_none() {
                        return Slices::NONE;
                    }
                }
            }
            Slices::GIT_OPERATIONS
        });
    }

    pub(crate) fn add_close(&self, entry: SessionLedgerEntry) {
        self.change(|facts| {
            let mut closes = (*facts.closes).clone();
            closes.seq += 1;
            closes.recent.push(entry);
            let over = closes.recent.len().saturating_sub(CLOSES_KEPT);
            closes.recent.drain(..over);
            facts.closes = Arc::new(closes);
            Slices::CLOSES
        });
    }

    /// A profile's desktops and its current desktop, as one arrangement. The daemon sends a
    /// connection only the arrangement of the profile it scoped the connection to, so the
    /// arrangement's profile becomes the selected one, as after a switch or after the daemon
    /// deleted the profile this window showed. The previous profile's asks, vents and fix list
    /// go with it.
    pub(crate) fn apply_arrangement(
        &self,
        profile: Profile,
        desktops: Vec<attn_protocol::Desktop>,
        moved: Vec<attn_protocol::LeafMoved>,
    ) {
        let desktops = arrived(desktops);
        let moved = moved.into_iter().map(|leaf| {
            let from = TileKey {
                desktop: leaf.from_desktop_id,
                tile: leaf.from_leaf_id,
            };
            let to = TileKey {
                desktop: leaf.to_desktop_id,
                tile: leaf.to_leaf_id,
            };
            (from, to)
        });
        let moved_tiles = Arc::new(moved.collect());
        self.change(|facts| {
            let mut changed = Slices::PROFILES | Slices::DESKTOPS;
            let mut profiles = (*facts.profiles).clone();
            if profiles.selected != profile.id.as_str() {
                profiles.selected = profile.id.to_string();
                facts.profile_settings_ready = false;
                if PROFILE_SETTINGS
                    .iter()
                    .any(|key| facts.settings.contains_key(*key))
                {
                    let mut settings = (*facts.settings).clone();
                    for key in PROFILE_SETTINGS {
                        settings.remove(*key);
                    }
                    facts.settings = Arc::new(settings);
                }
                facts.asks = Arc::default();
                facts.queue_order = Arc::default();
                facts.asks_read = Arc::default();
                facts.plots_read = Arc::default();
                facts.drafts = Arc::default();
                facts.held_terminals = Arc::default();
                facts.vents = Arc::default();
                facts.home_paths = Arc::default();
                facts.modules = Arc::default();
                facts.module_data = Arc::default();
                facts.module_programs = Arc::default();
                facts.module_problems = Arc::default();
                facts.bots = Arc::default();
                facts.bot_versions = Arc::default();
                facts.bot_exchanges = Arc::default();
                facts.bot_skills = Arc::default();
                facts.bot_memory = Arc::default();
                facts.automations = Arc::default();
                facts.automation_versions = Arc::default();
                changed |= Slices::SETTINGS
                    | Slices::ASKS
                    | Slices::QUEUE
                    | Slices::DRAFTS
                    | Slices::VENTS
                    | Slices::HOME_PATHS
                    | Slices::MODULES
                    | Slices::BOTS
                    | Slices::AUTOMATIONS;
                if facts
                    .tile_contents
                    .tiles
                    .keys()
                    .any(|k| k.desktop == ASKS_DESKTOP)
                {
                    let mut contents = (*facts.tile_contents).clone();
                    contents.tiles.retain(|k, _| k.desktop != ASKS_DESKTOP);
                    contents.revision += 1;
                    facts.tile_contents = Arc::new(contents);
                    changed |= Slices::TILE_CONTENTS;
                }
            }
            match profiles.all.iter_mut().find(|p| p.id == profile.id) {
                Some(known) => *known = profile,
                None => profiles.all.push(profile),
            }
            facts.profiles = Arc::new(profiles);
            if let Some(kept) = facts.tile_contents.held_by(&desktops) {
                facts.tile_contents = Arc::new(kept);
                changed |= Slices::TILE_CONTENTS;
            }
            facts.desktops = desktops;
            facts.moved_tiles = moved_tiles;
            changed
        });
    }

    pub(crate) fn set_tile_content(&self, content: DesktopTileContentMessage) {
        self.change(|facts| {
            let key = TileKey {
                desktop: content.desktop_id.clone(),
                tile: content.tile_id.clone(),
            };
            let mut contents = (*facts.tile_contents).clone();
            if key.desktop == ASKS_DESKTOP {
                contents.tiles.retain(|k, _| k.desktop != ASKS_DESKTOP);
            }
            contents.revision += 1;
            let revision = contents.revision;
            contents.tiles.insert(
                key,
                TileContent {
                    revision,
                    message: Arc::new(content),
                },
            );
            facts.tile_contents = Arc::new(contents);
            Slices::TILE_CONTENTS
        });
    }

    /// A session the daemon registered or changed takes its place, or joins at the end.
    pub(crate) fn upsert_session(&self, session: Session) {
        self.change(|facts| {
            let mut sessions = (*facts.sessions).clone();
            Arc::make_mut(&mut facts.session_revisions).bump(session.id.clone());
            match sessions.iter_mut().find(|s| s.id == session.id) {
                Some(known) => *known = session,
                None => sessions.push(session),
            }
            facts.sessions = Arc::new(sessions);
            Slices::SESSIONS
        });
    }

    pub(crate) fn remove_session(&self, id: &str) {
        self.change(|facts| {
            if !facts.sessions.iter().any(|s| s.id.as_str() == id) {
                return Slices::NONE;
            }
            facts.sessions = Arc::new(
                facts
                    .sessions
                    .iter()
                    .filter(|s| s.id.as_str() != id)
                    .cloned()
                    .collect(),
            );
            Arc::make_mut(&mut facts.session_revisions).of.remove(id);
            Arc::make_mut(&mut facts.drafts).forget(&DraftKind::Chat, id);
            Slices::SESSIONS | Slices::DRAFTS
        });
    }

    /// The daemon's whole list, each session once.
    pub(crate) fn set_sessions(&self, sessions: Vec<Session>) {
        self.change(|facts| {
            let mut seen = std::collections::HashSet::new();
            let sessions = sessions
                .into_iter()
                .filter(|s| seen.insert(s.id.clone()))
                .collect();
            facts.sessions = Arc::new(sessions);
            facts.session_revisions = Arc::new(SessionRevisions::all(
                &facts.sessions,
                facts.session_revisions.last,
            ));
            Slices::SESSIONS
        });
    }

    pub(crate) fn set_profiles(&self, all: Vec<Profile>) {
        self.change(|facts| {
            let selected = facts.profiles.selected.clone();
            facts.profiles = Arc::new(Profiles { all, selected });
            Slices::PROFILES
        });
    }

    /// Changes the chats as `f` does, and returns what `f` returns. `f` says whether it changed
    /// them.
    pub(crate) fn change_chats<R>(
        &self,
        f: impl FnOnce(&mut BTreeMap<String, Arc<Chat>>) -> (bool, R),
    ) -> R {
        let mut out = None;
        self.change(|facts| {
            let mut chats = (*facts.chats).clone();
            let (changed, r) = f(&mut chats);
            out = Some(r);
            if !changed {
                return Slices::NONE;
            }
            facts.chats = Arc::new(chats);
            Slices::CHATS
        });
        out.expect("change runs its closure")
    }

    fn change(&self, f: impl FnOnce(&mut Facts) -> Slices) {
        let mut inner = self.0.lock();
        let changed = f(&mut inner.facts);
        if changed.is_empty() {
            return;
        }
        for subscriber in inner
            .subscribers
            .iter()
            .filter(|s| s.reads.intersects(changed))
        {
            (subscriber.notify)(&inner.facts, changed);
        }
    }
}

/// Whether a desktop in `desktops` still holds the tile `key` names.
fn holds_tile(desktops: &[Desktop], key: &TileKey) -> bool {
    desktops
        .iter()
        .find(|d| d.id == key.desktop)
        .and_then(Desktop::tree)
        .is_some_and(|tree| tree.has_leaf(&key.tile))
}

fn held_in_place_of_panes(bindings: Vec<TerminalBinding>) -> Vec<TerminalBinding> {
    bindings
        .into_iter()
        .filter(|b| b.ask_id.is_some() || b.move_check.is_some() || b.chat_sign_in.is_some())
        .collect()
}

fn same_bot(a: &Bot, b: &Bot) -> bool {
    a.id == b.id
        && a.profile_id == b.profile_id
        && a.name == b.name
        && a.description == b.description
        && a.instructions == b.instructions
        && a.instructions_version == b.instructions_version
        && a.description_version == b.description_version
        && a.skills_version == b.skills_version
        && a.memory_version == b.memory_version
        && a.folder == b.folder
        && a.session_id == b.session_id
        && a.last_line == b.last_line
        && a.last_line_at == b.last_line_at
        && a.unread == b.unread
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial_state_keeps_home_machine_id_on_home_and_outpost_connections() {
        let home_store = Store::default();
        home_store.set_machine("m-home".into(), None);
        let mut home_state = InitialStateMessage::new();
        home_state.home_name = Some("macbook".into());
        home_state.home_machine_id = Some("m-home".into());
        home_store.apply_initial_state(home_state);
        let home_facts = home_store.facts();
        assert_eq!(home_facts.home_machine_id, "m-home");
        assert_eq!(home_facts.machine.id, "m-home");

        let outpost_store = Store::default();
        outpost_store.set_machine("m-studio".into(), Some("m-home".into()));
        let mut relayed_state = InitialStateMessage::new();
        relayed_state.home_name = Some("macbook".into());
        relayed_state.home_machine_id = Some("m-home".into());
        outpost_store.apply_initial_state(relayed_state);
        outpost_store.machine_greeted(
            "d-studio".into(),
            Vec::new(),
            Vec::new(),
            Default::default(),
            None,
        );
        let outpost_facts = outpost_store.facts();
        assert_eq!(outpost_facts.home_machine_id, "m-home");
        assert_eq!(outpost_facts.machine.id, "m-studio");
    }
}
