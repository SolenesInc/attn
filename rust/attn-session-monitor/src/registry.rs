use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use attn_git::git::BranchInfo;
use attn_harness::Error;
use attn_harness::harness::{
    Adapter, Conversation as HarnessConversation, ConversationRef,
    Lifetime as ConversationLifetime, SessionFacts, TerminalID,
};
use attn_harness::sessionstate::{
    ConversationEvidence, Resolution, TerminalEvidence, clear_program_status,
};
use attn_machine::statetrace::Ring;
use attn_protocol::{SessionID, SessionState};
use attn_rt::clock::FuncTimer;
use attn_rt::{CancelCtx, Clock, Lifetime};
use attn_terminals::ptybackend::ExitInfo;
use attn_transcript::sessioncost::SourceTotals;
use futures_util::future::BoxFuture;
use parking_lot::{Mutex, MutexGuard};
use tokio_util::sync::CancellationToken;

use crate::autosettle::{AutoSettleTimer, Dismissal};
use crate::conversation::PendingConversation;
use crate::cost::{CostOwner, Costs, SavedCost};
use crate::evidence::DeadlineTimer;
use crate::home::{ConversationOutcome, Home, Launch, Policy, TerminalViews};
use crate::lane::Lane;
use crate::runs::{Run, RunRecorder};
use crate::saver::{ConversationApply, SavedView, Saver, run_after};
use crate::titles::TitleError;
use crate::transcript::TranscriptWatcher;
use crate::usage::UsageTracker;
use crate::view::{Conversation, Key, StateView, View};
use attn_harness::runtime::{
    BackgroundTask, ConversationObservation, Exit, FileReport, PullRequest, RunRecord, TurnStamps,
};

/// What the monitors ask of the daemon. A method that is no future answers from memory, and is called under a monitor's
/// lock, so it asks no monitor anything.
pub trait Host: Send + Sync {
    fn life(&self) -> &Lifetime;

    fn clock(&self) -> &Clock;

    fn log(&self, line: String);

    fn debug(&self) -> bool;

    fn home_for(&self, monitor: Weak<Monitor>) -> Arc<dyn Home>;

    fn classify<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        request: ClassifyRequest,
    ) -> BoxFuture<'a, Result<String, Error>>;

    fn read_branch<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        directory: &'a str,
    ) -> BoxFuture<'a, Result<BranchInfo, Error>>;

    fn read_screen<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>>;

    fn live_terminals<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>>;

    fn view_owner(&self, terminal: &str) -> String;

    fn input<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        data: &'a [u8],
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn place_input<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        data: &'a [u8],
        within: Duration,
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// The facts name no kind, and the host sets it from what it keeps of the session.
    fn conversation(&self, facts: &SessionFacts) -> Box<dyn HarnessConversation>;

    /// Empty when the harness keeps no transcript of the conversation.
    fn locate_transcript(&self, conversation: ConversationRef) -> BoxFuture<'_, String>;

    fn adapter(&self, session: &str, agent: &str) -> Arc<dyn Adapter>;

    /// `at` is of `Clock::monotonic`, and so is the answer of `last_key`.
    fn note_key(&self, terminal: &str, at: Duration);

    fn last_key(&self, terminal: &str) -> Option<Duration>;

    fn enqueue_title<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        conversation: &'a str,
        source: &'a str,
    ) -> BoxFuture<'a, Result<(), TitleError>>;

    fn conversation_applied<'a>(
        &'a self,
        monitor: &'a Arc<Monitor>,
        outcome: ConversationOutcome,
    ) -> BoxFuture<'a, ()>;

    fn run_ended<'a>(&'a self, monitor: &'a Arc<Monitor>, run: Run) -> BoxFuture<'a, ()>;
}

#[derive(Clone, Debug)]
pub struct ClassifyRequest {
    pub session: SessionID,
    pub profile: String,
    pub agent: String,
    pub directory: String,
    pub text: String,
    pub timeout: Duration,
}

/// What a terminal shows, which every monitor of the terminal shares.
pub(crate) struct TerminalWatch {
    pub terminal_id: TerminalID,
    pub linked: bool,
    pub terminal: Mutex<TerminalEvidence>,
}

impl TerminalWatch {
    pub(crate) fn new(terminal_id: TerminalID, linked: bool) -> Arc<TerminalWatch> {
        Arc::new(TerminalWatch {
            terminal_id,
            linked,
            terminal: Mutex::default(),
        })
    }
}

pub struct Monitor {
    pub(crate) id: u64,
    pub(crate) registry: Arc<Registry>,
    pub(crate) home: Arc<dyn Home>,
    pub(crate) epoch: String,
    pub(crate) views: Mutex<TerminalViews>,
    /// It orders the commits and what they announce, so it is held across the saver and the home.
    pub(crate) commit_gate: tokio::sync::Mutex<()>,
    /// A reader of the trace waits for the save in flight.
    pub(crate) saving: tokio::sync::Mutex<()>,
    state: Mutex<State>,
}

pub(crate) struct State {
    pub session: SessionID,
    pub stopped: bool,
    pub saved: SavedView,
    pub applied_revision: u64,
    pub judged_through: Option<SystemTime>,
    pub watched_since: Option<SystemTime>,
    pub applied_state: u64,
    pub label: String,
    pub initialized: bool,
    pub policy: Policy,
    pub agent: String,
    pub profile: String,
    pub started_at: Option<SystemTime>,
    pub revision: u64,
    pub state: StateView,
    pub run_record: RunRecord,
    pub turn: TurnStamps,
    pub last_model_request_at: Option<SystemTime>,
    pub last_step_at: Option<SystemTime>,
    pub first_report_at: Option<SystemTime>,
    pub awaiting_harness: bool,
    pub folder_trust_read: Option<FuncTimer>,
    pub wake_timer: Option<FuncTimer>,
    pub watch: Arc<TerminalWatch>,
    pub conversation_input: Conversation,
    pub succeeds: Key,
    pub conversation: String,
    pub local_conversation: String,
    pub directory: String,
    pub branch: BranchInfo,
    pub pull_requests: Arc<BTreeMap<String, PullRequest>>,
    pub sent_files: Arc<BTreeMap<String, FileReport>>,
    pub edited_files: Arc<BTreeMap<String, FileReport>>,
    pub background_tasks: Arc<Vec<BackgroundTask>>,
    pub background_reported: bool,
    pub launches: HashMap<String, SystemTime>,
    pub harness_title: String,
    pub terminal_title: String,
    pub exit: Option<Arc<Exit>>,
    pub cost_initialized: bool,
    pub cost: Costs,
    pub cost_totals: Arc<BTreeMap<String, SourceTotals>>,
    pub cost_owners: HashMap<String, CostOwner>,
    pub evidence: ConversationEvidence,
    pub fast_run_pending: Option<Resolution>,
    pub fast_run_flushing: bool,
    pub recompute_pending: bool,
    pub dwell: Option<(&'static str, SystemTime)>,
    pub deadline_timer: Option<DeadlineTimer>,
    pub reason: String,
    pub compacted_from: SessionState,
    pub link_rests: bool,
    pub trace: Option<Ring>,
    pub classified_turn: String,
    pub classifying_turn: String,
    pub forced_stop: Option<SystemTime>,
    pub silence: Option<FuncTimer>,
    pub input: Lane,
    /// Counts the lanes, for their ids.
    pub lanes: u64,
    /// Counts the auto-settle and save-retry timers, for their ids.
    pub timers: u64,
    /// Lanes that a reset replaced while a placement was still on them, until it ends.
    pub replaced_inputs: Vec<Lane>,
    pub runs: RunRecorder,
    pub auto_settle: Option<AutoSettleTimer>,
    pub dismissal: Dismissal,
    pub activity_at: Option<Duration>,
    pub transcript_watch: Option<Arc<TranscriptWatcher>>,
    /// Reconciled once the watchers have stopped, because the stop of the daemon ended them first.
    pub final_usage: Vec<UsageTracker>,
    pub last_watcher_done: Option<CancellationToken>,
    pub usage_runs: tokio::sync::watch::Sender<usize>,
    pub usage_drains: usize,
    pub usage_closed: bool,
    pub queued_conversation: Option<ConversationObservation>,
    pub pending_conversations: Vec<PendingConversation>,
    pub pending_session: SessionID,
    pub conversation_applying: Option<Arc<ConversationApply>>,
    pub pending_dirty: bool,
    pub title_attempted: bool,
    pub title_initial_prompt: Option<[u8; 32]>,
    pub owed_initial_prompt: String,
    pub launch_gate: Option<LaunchGate>,
    pub touched_at: Option<SystemTime>,
    pub lifetime: Option<ConversationLifetime>,
    pub window_revision: u64,
}

impl State {
    fn new(watch: Arc<TerminalWatch>) -> State {
        State {
            session: SessionID::new(),
            stopped: false,
            saved: SavedView::default(),
            applied_revision: 0,
            judged_through: None,
            watched_since: None,
            applied_state: 0,
            label: String::new(),
            initialized: false,
            policy: Policy::default(),
            agent: String::new(),
            profile: String::new(),
            started_at: None,
            revision: 0,
            state: StateView::default(),
            run_record: RunRecord::default(),
            turn: TurnStamps::default(),
            last_model_request_at: None,
            last_step_at: None,
            first_report_at: None,
            awaiting_harness: false,
            folder_trust_read: None,
            wake_timer: None,
            watch,
            conversation_input: Conversation::default(),
            succeeds: Key::default(),
            conversation: String::new(),
            local_conversation: String::new(),
            directory: String::new(),
            branch: BranchInfo::default(),
            pull_requests: Arc::default(),
            sent_files: Arc::default(),
            edited_files: Arc::default(),
            background_tasks: Arc::default(),
            background_reported: false,
            launches: HashMap::new(),
            harness_title: String::new(),
            terminal_title: String::new(),
            exit: None,
            cost_initialized: false,
            cost: Costs::default(),
            cost_totals: Arc::default(),
            cost_owners: HashMap::new(),
            evidence: ConversationEvidence::default(),
            fast_run_pending: None,
            fast_run_flushing: false,
            recompute_pending: false,
            dwell: None,
            deadline_timer: None,
            reason: String::new(),
            compacted_from: SessionState::new(),
            link_rests: false,
            trace: None,
            classified_turn: String::new(),
            classifying_turn: String::new(),
            forced_stop: None,
            silence: None,
            input: Lane::default(),
            lanes: 0,
            timers: 0,
            replaced_inputs: Vec::new(),
            runs: RunRecorder::default(),
            auto_settle: None,
            dismissal: Dismissal::Off,
            activity_at: None,
            transcript_watch: None,
            final_usage: Vec::new(),
            last_watcher_done: None,
            usage_runs: tokio::sync::watch::Sender::new(0),
            usage_drains: 0,
            usage_closed: false,
            queued_conversation: None,
            pending_conversations: Vec::new(),
            pending_session: SessionID::new(),
            conversation_applying: None,
            pending_dirty: false,
            title_attempted: false,
            title_initial_prompt: None,
            owed_initial_prompt: String::new(),
            launch_gate: None,
            touched_at: None,
            lifetime: None,
            window_revision: 0,
        }
    }
}

/// A monitor's state under its lock. Go's methods whose names end in Locked are methods of it.
pub(crate) struct Locked<'a> {
    pub monitor: &'a Arc<Monitor>,
    held: MutexGuard<'a, State>,
}

impl Deref for Locked<'_> {
    type Target = State;

    fn deref(&self) -> &State {
        &self.held
    }
}

impl DerefMut for Locked<'_> {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.held
    }
}

impl Locked<'_> {
    pub(crate) fn host(&self) -> &dyn Host {
        &*self.monitor.registry.host
    }

    pub(crate) fn now(&self) -> SystemTime {
        self.host().clock().now()
    }

    pub(crate) fn wall(&self) -> SystemTime {
        self.host().clock().wall()
    }
}

/// What a session's terminal showed, and what its harness and the classifier said of its conversation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    pub terminal: TerminalEvidence,
    pub conversation: ConversationEvidence,
}

impl Evidence {
    pub fn clear_program_status(&mut self) {
        clear_program_status(&mut self.terminal, &mut self.conversation);
    }
}

pub struct Registry {
    pub(crate) host: Arc<dyn Host>,
    pub(crate) saver: Option<Arc<dyn Saver>>,
    pub(crate) known: Mutex<Known>,
    /// Held from a read of the pending conversations to the end of their save, and by all that changes them. Go holds the
    /// registry's lock and the monitor's there.
    pub(crate) pending_order: tokio::sync::Mutex<()>,
    pub(crate) recompute_held: AtomicBool,
    pub(crate) closed: AtomicBool,
}

#[derive(Default)]
pub(crate) struct Known {
    watches: HashMap<TerminalID, Watched>,
    pub monitors: BTreeMap<u64, Arc<Monitor>>,
    /// The monitor that takes a terminal's input.
    pub inputs: HashMap<TerminalID, Arc<Monitor>>,
    /// The monitor whose pending conversations a terminal's moves join.
    pub owners: HashMap<TerminalID, Arc<Monitor>>,
    next_local: u64,
    next_id: u64,
}

struct Watched {
    watch: Arc<TerminalWatch>,
    monitors: BTreeSet<u64>,
}

type OnStart = Box<dyn FnOnce(&Arc<Monitor>, View) + Send>;

pub struct Start {
    pub session: SessionID,
    pub terminal: TerminalID,
    pub conversation: String,
    pub linked: bool,
    pub candidate: Option<Arc<Monitor>>,
    pub saved: Option<View>,
    pub fresh_cost: bool,
    /// Awaited only for a monitor that has not read its launch.
    pub launch: attn_rt::BoxFuture<Launch>,
    pub policy: Policy,
    /// Runs before the registry lists the monitor, under the registry's lock, so it asks no monitor anything.
    pub on_start: Option<OnStart>,
}

impl Registry {
    pub fn new(host: Arc<dyn Host>, saver: Option<Arc<dyn Saver>>) -> Arc<Registry> {
        Arc::new(Registry {
            host,
            saver,
            known: Mutex::default(),
            pending_order: tokio::sync::Mutex::default(),
            recompute_held: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        })
    }

    pub fn hold_recompute(&self) {
        self.recompute_held.store(true, Ordering::SeqCst);
    }

    pub(crate) fn recompute_held(&self) -> bool {
        self.recompute_held.load(Ordering::SeqCst)
    }

    pub async fn release_recompute(&self) {
        self.recompute_held.store(false, Ordering::SeqCst);
        for monitor in self.each() {
            let recomputed = {
                let mut locked = monitor.lock();
                if locked.stopped || !std::mem::take(&mut locked.recompute_pending) {
                    None
                } else {
                    let now = locked.wall();
                    Some(locked.recompute(now, false))
                }
            };
            if let Some(recomputed) = recomputed {
                monitor.finish_recompute(recomputed).await;
            }
        }
    }

    pub(crate) fn new_monitor(
        self: &Arc<Self>,
        id: u64,
        watch: Arc<TerminalWatch>,
        fill: impl FnOnce(&mut State),
    ) -> Arc<Monitor> {
        let mut state = State::new(watch);
        fill(&mut state);
        Arc::new_cyclic(|monitor| Monitor {
            id,
            registry: self.clone(),
            home: self.host.home_for(monitor.clone()),
            epoch: attn_rt::random::hex(16),
            views: Mutex::default(),
            commit_gate: tokio::sync::Mutex::default(),
            saving: tokio::sync::Mutex::default(),
            state: Mutex::new(state),
        })
    }

    pub(crate) fn next_id(&self) -> u64 {
        let mut known = self.known.lock();
        known.next_id += 1;
        known.next_id
    }

    /// Whether the session's monitor goes on under the start, which it then took.
    pub async fn reuse(&self, previous: Option<&Arc<Monitor>>, start: Start) -> bool {
        let Some(previous) = previous else {
            return false;
        };
        let other = |candidate: &Arc<Monitor>| !Arc::ptr_eq(candidate, previous);
        if start.candidate.as_ref().is_some_and(other) {
            return false;
        }
        let _order = self.pending_order.lock().await;
        let initialized = {
            let mut locked = previous.lock();
            if locked.watch.terminal_id != start.terminal {
                return false;
            }
            let same = (start.conversation.is_empty() && !start.linked)
                || locked.conversation == start.conversation;
            if !same {
                if !locked.conversation.is_empty() || start.conversation.is_empty() {
                    return false;
                }
                locked.conversation = start.conversation;
            }
            locked.policy = start.policy;
            locked.initialized
        };
        if !initialized {
            let launch = start.launch.await;
            previous.lock().initialize(launch);
        }
        true
    }

    pub async fn start(
        self: &Arc<Self>,
        previous: Option<&Arc<Monitor>>,
        start: Start,
    ) -> Arc<Monitor> {
        let _order = self.pending_order.lock().await;
        let launch = start.launch.await;
        let mut known = self.known.lock();
        if let Some(previous) = previous {
            known.forget(previous);
        }
        let shared = known.watches.get(&start.terminal).filter(|_| !start.linked);
        let watch = match (shared, &start.candidate) {
            (Some(watched), _) => watched.watch.clone(),
            (None, Some(candidate)) => candidate.lock().watch.clone(),
            (None, None) => TerminalWatch::new(start.terminal.clone(), start.linked),
        };
        known.next_local += 1;
        let local_conversation = format!("local:{}", known.next_local);
        let monitor = start.candidate.clone().unwrap_or_else(|| {
            known.next_id += 1;
            self.new_monitor(known.next_id, watch.clone(), |_| {})
        });
        let terminals = monitor.terminal_views().terminals;
        let mut locked = monitor.lock();
        locked.succeeds = Key::default();
        locked.watch = watch.clone();
        locked.conversation = start.conversation;
        locked.local_conversation = local_conversation;
        locked.session = start.session.clone();
        locked.label = start.session.clone();
        *monitor.views.lock() = TerminalViews {
            owner: start.session.clone(),
            terminals,
        };
        if locked.pending_session.is_empty() {
            locked.pending_session = start.session;
        }
        locked.policy = start.policy;
        if start.candidate.is_none() {
            let notification_stop = launch.record.core.notification_stop;
            locked.initialize(launch);
            locked.input = locked.fresh_lane();
            locked.input.stopped_after_notification = notification_stop;
            locked.saved.cost = locked.saved_cost();
        } else {
            locked.lifetime = launch.lifetime;
            if locked.turn == TurnStamps::default()
                || launch.record.core.turn.snoozed_until.is_some()
            {
                locked.turn = launch.record.core.turn;
                if locked.snoozed() {
                    let now = locked.wall();
                    locked.open_turn(now, false);
                }
            }
            locked.load_cost(launch.cost);
            locked.saved.cost = locked.saved_cost();
            locked.cost_initialized |= start.fresh_cost;
            if !locked.policy.titles_allowed {
                locked.harness_title = launch.record.core.harness_title;
            }
        }
        let initial = locked.snapshot();
        locked.saved.view = start.saved.unwrap_or_else(|| initial.clone());
        locked.saved.force = start.candidate.is_some();
        if start.candidate.is_some() {
            locked.applied_revision = 0;
        }
        if let Some(on_start) = start.on_start {
            on_start(&monitor, initial);
        }
        if !start.linked {
            known.watches.entry(start.terminal).or_insert(Watched {
                watch: watch.clone(),
                monitors: BTreeSet::new(),
            });
        }
        if let Some(watched) = known.watched(&watch) {
            watched.monitors.insert(monitor.id);
        }
        known.monitors.insert(monitor.id, monitor.clone());
        drop(locked);
        monitor
    }

    pub(crate) fn each(&self) -> Vec<Arc<Monitor>> {
        self.known.lock().monitors.values().cloned().collect()
    }

    pub async fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let monitors = self.each();
        for monitor in &monitors {
            let mut locked = monitor.lock();
            locked.silence = None;
            locked.deadline_timer = None;
        }
        for monitor in &monitors {
            monitor.await_submit(false).await.input.stopped = true;
        }
        for monitor in &monitors {
            monitor.release_every_save().await;
        }
    }
}

impl Known {
    fn watched(&mut self, watch: &Arc<TerminalWatch>) -> Option<&mut Watched> {
        let watched = self.watches.get_mut(&watch.terminal_id);
        watched.filter(|watched| Arc::ptr_eq(&watched.watch, watch))
    }

    pub(crate) fn forget(&mut self, monitor: &Arc<Monitor>) {
        self.monitors.remove(&monitor.id);
        let watch = monitor.lock().watch.clone();
        let Some(watched) = self.watched(&watch) else {
            return;
        };
        watched.monitors.remove(&monitor.id);
        if watched.monitors.is_empty() {
            self.watches.remove(&watch.terminal_id);
        }
    }
}

impl Monitor {
    pub(crate) fn lock(self: &Arc<Self>) -> Locked<'_> {
        Locked {
            monitor: self,
            held: self.state.lock(),
        }
    }

    pub async fn arm(self: &Arc<Self>) {
        let (key, passed) = {
            let mut locked = self.lock();
            let deadline = locked.turn.snoozed_until;
            let now = locked.now();
            let Some(passed) = deadline.filter(|deadline| *deadline <= now) else {
                locked.arm_wake();
                return;
            };
            locked.wake_timer = None;
            (locked.key(), passed)
        };
        self.wake_at_deadline(key, passed).await;
    }

    pub fn home(&self) -> &Arc<dyn Home> {
        &self.home
    }

    pub fn snapshot(self: &Arc<Self>) -> View {
        self.lock().snapshot()
    }

    pub fn live_view(self: &Arc<Self>, session: &str) -> (View, bool) {
        let locked = self.lock();
        let live = locked.session == session && !locked.stopped;
        (locked.snapshot(), live)
    }

    pub fn take_user_submit(self: &Arc<Self>, previous: &Arc<Monitor>) {
        let typed = std::mem::take(&mut previous.lock().input.user_submit);
        if typed {
            self.lock().input.user_submit = true;
        }
    }

    pub async fn forget(self: &Arc<Self>) {
        self.stop().await;
        self.registry.known.lock().forget(self);
    }

    pub async fn stop(self: &Arc<Self>) {
        self.refuse_usage();
        self.finish_usage().await;
        let gate = self.commit_gate.lock().await;
        {
            let mut locked = self.await_submit(false).await;
            locked.input.stopped = true;
            locked.auto_settle = None;
            locked.silence = None;
            locked.dwell = None;
            locked.deadline_timer = None;
            locked.fast_run_pending = None;
            locked.fast_run_flushing = false;
            locked.recompute_pending = false;
            locked.wake_timer = None;
            locked.folder_trust_read = None;
            locked.end_overtime();
            locked.stopped = true;
            locked.stop_save_retry();
        }
        let after = self.release_save(&self.every_revision());
        drop(gate);
        run_after(after).await;
    }

    async fn release_every_save(self: &Arc<Self>) {
        let gate = self.commit_gate.lock().await;
        let after = self.release_save(&self.every_revision());
        drop(gate);
        run_after(after).await;
    }

    fn every_revision(&self) -> View {
        let mut view = View::default();
        view.record.core.epoch = self.epoch.clone();
        view.record.core.revision = u64::MAX;
        view
    }
}

impl Locked<'_> {
    fn initialize(&mut self, launch: Launch) {
        if self.initialized {
            return;
        }
        let run_record = launch.record.run_record();
        let record = launch.record;
        let core = record.core;
        self.agent = launch.agent;
        self.profile = launch.profile;
        self.lifetime = launch.lifetime;
        self.started_at = launch.started_at;
        self.directory = launch.directory;
        self.branch = core.branch;
        self.harness_title = core.harness_title;
        self.state = StateView {
            state: core.state,
            since: core.state_since,
            updated: core.state_updated,
            failure: core.failure,
            pick_failure: core.pick_failure,
            ..StateView::default()
        };
        self.follow_state_for_overtime();
        self.last_model_request_at = core.last_model_request_at;
        self.turn = core.turn;
        self.run_record = run_record;
        self.load_cost(launch.cost);
        self.exit = record.exit;
        self.conversation_input = Conversation {
            observation: record.conversation,
            ..Conversation::default()
        };
        self.touched_at = core.last_seen;
        let pending = launch.pending_conversations.into_iter();
        self.pending_conversations
            .extend(pending.map(PendingConversation::stored));
        let now = self.wall();
        self.judged_through = record.judged_through;
        self.watched_since = Some(now);
        self.evidence.standing_verdict = record.standing_verdict;
        self.evidence.link_parked_at = None;
        self.pull_requests = record.pull_requests;
        self.sent_files = record.sent_files;
        self.edited_files = record.edited_files;
        self.background_reported = record.background.reported;
        self.background_tasks = record.background.tasks;
        self.restore_background_stop();
        self.initialized = launch.known;
    }

    fn saved_cost(&self) -> SavedCost {
        SavedCost {
            initialized: self.cost_initialized,
            sources: self.cost.clone(),
        }
    }
}

pub(crate) struct LaunchGate {
    pub owner: String,
    pub run: String,
    pub route: String,
    pub replays: Vec<attn_rt::BoxFuture<()>>,
    pub exit: Option<ExitInfo>,
}
