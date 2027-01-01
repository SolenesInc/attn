use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::automation::LaunchSpec;
use attn_foundation::command::HandlerError;
use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::launchmodel::{LaunchModel, ModelChoice};
use attn_foundation::who::Actor;
use attn_garden::profiles::{Desktop, Placement, Profile};
use attn_git::checkout::Ready;
use attn_git::worktree_maintenance::ForegroundProtection;
use attn_harness::Error;
use attn_harness::harness::{
    Adapter, AdapterFacts, Conversation as HarnessConversation, ConversationRef, ConversationStore,
    Executable, Health, Kind, Lifetime, Move, Prompt, Reach, Receipt, RecoverPoint, Reporter,
    ResolvedCaller, RunEnd, SessionFacts, ShellTile, Signals, StartedConversation, TerminalEvent,
    ToolUse, TurnEvent,
};
use attn_protocol::{
    AgentCatalogMessage, AttachSessionMessage, ConversationReadinessResult, LaunchStep, ProfileID,
    QueryMessage, QueueOrder, Session, SessionLedgerEntry, SpawnSessionMessage, StopMessage,
    TerminalShellResult,
};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::receive::{PartError, SocketCaller};
use attn_session_monitor::agent_launch::AgentLaunch;
use attn_session_monitor::session_lifecycle::{LaunchRun, SessionLease, SessionPhase};
use attn_session_monitor::{
    Cause, Change, Conversation, ConversationObservation, Exit, Monitor, RuntimeCore,
};
use attn_store::{SessionClose, SessionLaunch, StoreError};
use attn_terminals::ptybackend::{SessionInfo, SpawnOptions};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::sessions::harness_events::HarnessEvents;
use attnd_base::sessions::adapter_terminals::AdapterTerminal;
use attnd_base::sessions::adopt_terminal::Adoption;
use attnd_base::sessions::agent_conversation::ConversationTransition;
use attnd_base::sessions::harness_executable::NoExecutable;
use attnd_base::sessions::launch_context::LaunchContext;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_base::sessions::launch_request::LaunchRequest;
use attnd_base::sessions::recovered_evidence::LiveTerminal;
use attnd_base::sessions::session_close::SessionTeardown;
use attnd_base::sessions::session_profile::{LaunchPlacement, Placed};
use attnd_base::sessions::session_resolve::{NotOneSession, SessionMatch};
use attnd_base::sessions::spawn_pipeline::{SpawnPolicy, SpawnRequest};
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::sessions::harnesses::Harnesses;
use attnd_state::sessions::launch_watch::LaunchOutcome;

#[interface(sessions)]
pub trait SessionsInterface {
    async fn adapter_terminal(&self, terminal: &str) -> bool;
    async fn adapter_terminal_owner(&self, terminal: &str) -> AdapterTerminal;
    async fn start_adapter_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        owner: &str,
        dir: &Ready,
        options: SpawnOptions,
    ) -> Result<(), Error>;
    async fn adopt_adapter_terminal(&self, owner: &str, terminal: &str);
    async fn forget_adapter_terminal(&self, terminal: &str);
    async fn sweep_adapter_terminals(&self);
    async fn queue_kept_chat_logs_prune(&self);
    async fn adopt_live_terminal(self: &Arc<Self>, id: &str, live: LiveTerminal) -> Adoption;
    async fn conversation_moved(
        self: &Arc<Self>,
        terminal: &str,
        moved: Move,
    ) -> Result<Option<Receipt>, Error>;
    async fn accept_monitor_conversation(
        self: &Arc<Self>,
        source: Option<&Arc<Monitor>>,
        proposed: &Conversation,
    ) -> bool;
    async fn apply_agent_conversation(
        self: &Arc<Self>,
        session: &str,
        observed: &ConversationObservation,
        transition: ConversationTransition,
    ) -> bool;
    async fn can_revive_session(self: &Arc<Self>, session: &Session) -> bool;
    async fn prepare_machine_agent(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        dir: &Ready,
        options: &mut SpawnOptions,
        launch: Option<&AgentLaunch>,
        reload: bool,
    ) -> Result<(), Error>;
    async fn seed_agent_monitor(
        self: &Arc<Self>,
        session: &Session,
        options: &SpawnOptions,
        launch: Option<&AgentLaunch>,
    );
    async fn agent_started(self: &Arc<Self>, session: &str, launch: Option<&AgentLaunch>);
    async fn abort_launch(self: &Arc<Self>, session: &str);
    async fn placed_conversation_readiness(
        self: &Arc<Self>,
        session: &str,
        host: &str,
        agent: &str,
        kind: Kind,
        profile: &str,
        conversation: &str,
        restore: bool,
    ) -> Result<ConversationReadinessResult, PartError>;
    fn renew_agent_models(self: &Arc<Self>, m: AgentCatalogMessage);
    async fn require_catalog_agent(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        agent: &str,
        kind: Kind,
        explicit: &str,
        starts_new: bool,
    ) -> Result<(), Error>;
    async fn intended_approval_route(&self, session: &str) -> Option<ApprovalRoute>;
    async fn harness_version(&self, session: &Session) -> String;
    async fn requested_or_recent_profile(&self, profile: &str) -> Result<Profile, HandlerError>;
    async fn accept_unattended_launch(&self, launch: &LaunchSpec) -> Result<(), HandlerError>;
    async fn placement_beside(&self, session: &str) -> Option<Placement>;
    async fn placement_beside_bot(&self, worker: &str) -> Option<Placement>;
    async fn decorate_ledger_entry_hidden(&self, entry: &mut SessionLedgerEntry);
    async fn harness_checking(&self, agent: &str) -> Option<bool>;
    async fn caller_profile(&self, session: &str) -> Result<ProfileID, String>;
    async fn may_act_on_session(&self, caller: &str, target: &Session) -> bool;
    async fn require_act_on_session(
        &self,
        caller: &str,
        target: &Session,
        action: &str,
    ) -> Result<(), HandlerError>;
    async fn unreachable_session_reason(&self, session: &str) -> Option<String>;
    async fn link_renamed(self: &Arc<Self>, session: &str, label: &str);
    async fn tell_adapters_setting_changed(&self, key: &str);
    fn harness_events(self: &Arc<Self>) -> HarnessEvents;
    async fn harness_reported(self: &Arc<Self>, session: &str);
    async fn compacting_reported(self: &Arc<Self>, from: &Reporter, active: bool, trigger: &str);
    async fn turn_reported(self: &Arc<Self>, from: &Reporter, at: SystemTime, event: TurnEvent);
    async fn prompt_reported(self: &Arc<Self>, from: &Reporter, at: SystemTime, prompt: Prompt);
    async fn tool_reported(self: &Arc<Self>, session: &str, used: ToolUse) -> Result<(), Error>;
    async fn resume_id_reported(
        self: &Arc<Self>,
        session: &str,
        conversation: &str,
    ) -> Result<Option<Receipt>, Error>;
    async fn machine_executable(&self, name: &str) -> Result<String, NoExecutable>;
    async fn machine_agent_executable(
        &self,
        id: &str,
        configured: &str,
    ) -> Result<String, NoExecutable>;
    async fn machine_executable_of(
        &self,
        id: &str,
        kind: Kind,
        executable: &Executable,
        configured: &str,
    ) -> Result<String, NoExecutable>;
    fn harnesses(&self) -> &Harnesses;
    fn knows_harness(&self, id: &str) -> bool;
    fn facts_or_none(&self, id: &str, kind: Kind) -> AdapterFacts;
    fn validate_harness_model_effort(
        &self,
        agent: &str,
        kind: Kind,
        model: &str,
        effort: &str,
    ) -> Result<(), Error>;
    async fn offered(&self, id: &str, kind: Kind) -> bool;
    async fn harness_choices(&self) -> String;
    fn signals_of(&self, agent: &str, kind: Kind) -> Signals;
    async fn conversations_of(&self, of: &ConversationRef) -> Arc<dyn ConversationStore>;
    async fn session_adapter(&self, session: &str) -> Arc<dyn Adapter>;
    async fn conversation(&self, session: &str) -> Box<dyn HarnessConversation>;
    async fn channel_reach(self: &Arc<Self>, session: &str) -> Reach;
    fn harness_has_channel(&self, agent: &str, kind: &attn_protocol::SessionKind) -> bool;
    async fn recover_harnesses(&self, ctx: &CancelCtx, point: RecoverPoint);
    async fn terminal_event(&self, terminal: &str, event: TerminalEvent);
    async fn resolve_caller(&self, caller: &str) -> Option<ResolvedCaller>;
    fn credential_owner(&self, subject: &str) -> Option<(Kind, Arc<dyn Adapter>)>;
    async fn run_ended(&self, adapter: &dyn Adapter, end: RunEnd);
    fn run_route(&self, facts: &SessionFacts) -> Option<String>;
    async fn harness_owns_state(&self, session: &str) -> bool;
    async fn executable_health(
        &self,
        id: &str,
        kind: Kind,
        executable: &Executable,
        offered: bool,
    ) -> Health;
    async fn run_env(&self, lifecycle: &str) -> Vec<String>;
    async fn resolve_launch_cwd(
        self: &Arc<Self>,
        req: &mut SpawnRequest,
        path: String,
    ) -> Result<(), Error>;
    async fn store_launch_step(&self, id: &str, index: usize, step: LaunchStep);
    async fn finish_started_launch(&self, id: &str);
    async fn try_resume_launch(&self, id: &str) -> Option<LaunchRun>;
    async fn revive_session_for_attach(
        self: &Arc<Self>,
        m: &AttachSessionMessage,
    ) -> Result<(), Error>;
    async fn spawn_for_item(
        self: &Arc<Self>,
        msg: SpawnSessionMessage,
        kind: &str,
        item: &str,
    ) -> Result<(), Error>;
    async fn trust_folder(
        &self,
        agent: &str,
        kind: &attn_protocol::SessionKind,
        folder: &str,
    ) -> Result<(), Error>;
    async fn revive_session(self: &Arc<Self>, id: &str, cols: i64, rows: i64) -> Result<(), Error>;
    async fn prepare_launch_context(
        &self,
        session: &str,
        self_report_pull_requests: bool,
        agent_tools: bool,
    ) -> Result<LaunchContext, Error>;
    async fn instructions_version(&self, session: &str) -> i64;
    async fn stored_launch_request(
        &self,
        id: &str,
    ) -> Result<(SessionLaunch, LaunchRequest), String>;
    fn note_launch_started(&self, session: &str);
    async fn note_launch_exited(&self, session: &str, exit: &Exit);
    async fn launch_exit(&self, session: &str, exit: &Exit) -> LaunchOutcome;
    fn note_relaunch_failed(&self, session: &str, cause: &str);
    fn launch_unconfirmed(&self, session: &str, reason: &str);
    async fn sessions_shown_in(&self, profile: &str, machine_wide: bool) -> Vec<Session>;
    async fn session_for_broadcast(&self, session: Session) -> Session;
    async fn sessions_for_broadcast(&self, sessions: Vec<Session>) -> Vec<Session>;
    fn show_shell_title(&self, session: &mut Session);
    fn session_terminal_title(&self, session: &str) -> Option<String>;
    async fn broadcast_session(&self, event: &str, id: &str);
    async fn resume_monitor(self: &Arc<Self>, session: &Session, live: LiveTerminal) -> bool;
    async fn seed_candidate_recovered_evidence(
        self: &Arc<Self>,
        monitor: &Arc<Monitor>,
        state: &attn_protocol::SessionState,
        since: Option<SystemTime>,
        info: &SessionInfo,
    ) -> bool;
    async fn reload_session(self: &Arc<Self>, id: &str, cols: i64, rows: i64) -> Result<(), Error>;
    async fn rename_session(
        self: &Arc<Self>,
        session: &str,
        label: &str,
        by: &str,
    ) -> Result<(), HandlerError>;
    async fn revive_recoverable_agents(self: &Arc<Self>, home: &CancelCtx, host: &str);
    async fn session_state_changed_event(&self, session: &str) -> Event;
    async fn broadcast_session_state_changed(&self, session: &str);
    fn carried_core(&self, event: &Event) -> Option<RuntimeCore>;
    async fn start_server_conversation(
        self: &Arc<Self>,
        started: StartedConversation,
    ) -> Option<Receipt>;
    fn retry_pending_starts(self: &Arc<Self>);
    async fn show_hidden(
        self: &Arc<Self>,
        session: &str,
        beside: Option<Placement>,
    ) -> Result<(), StoreError>;
    async fn finish_session_close(
        self: &Arc<Self>,
        teardown: Option<SessionTeardown>,
    ) -> Option<CancellationToken>;
    async fn begin_session_close_as_user(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, PartError>;
    async fn begin_session_close(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, PartError>;
    async fn begin_session_close_or_abandon(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
    ) -> Result<Option<SessionTeardown>, PartError>;
    async fn commit_session_close(
        self: &Arc<Self>,
        teardown: SessionTeardown,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<SessionTeardown, PartError>;
    async fn cancel_session_teardown(self: &Arc<Self>, teardown: SessionTeardown);
    async fn prepare_session_teardown(
        self: &Arc<Self>,
        id: &str,
    ) -> Result<SessionTeardown, PartError>;
    async fn resume_session_teardown(self: &Arc<Self>, id: &str) -> Option<SessionTeardown>;
    async fn finish_resumed_teardown(self: &Arc<Self>, teardown: SessionTeardown) -> bool;
    async fn terminate_session_async(
        self: &Arc<Self>,
        teardown: SessionTeardown,
        signal: i32,
    ) -> CancellationToken;
    async fn close_session_of_deleted_worktree(
        self: &Arc<Self>,
        id: &str,
        by: Actor,
    ) -> Result<(), PartError>;
    async fn terminate_session(self: &Arc<Self>, id: &str, signal: i32);
    async fn remove_reaped_session(self: &Arc<Self>, id: &str);
    async fn session_close_error(&self, session: &str) -> Result<(), PartError>;
    async fn chat_works(&self, session: &str) -> bool;
    async fn publish_session_cost_changed(self: &Arc<Self>, session: &str);
    async fn decorate_ledger_entries_with_usage(&self, entries: &mut [SessionLedgerEntry]);
    async fn decorate_ledger_entry_with_usage(&self, entry: &mut SessionLedgerEntry);
    async fn react_session_exit(self: &Arc<Self>, session: &str, exit: Exit);
    async fn announce_run_exit(self: &Arc<Self>, session: &str, exit: &Exit) -> bool;
    async fn mark_session_recoverable(&self, id: &str);
    async fn session_lifecycle_phase(&self, id: &str) -> SessionPhase;
    async fn is_session_launching(&self, id: &str) -> bool;
    async fn settle_launch_phase_after_run(&self, id: &str);
    async fn lock_session_lifecycle(&self, id: &str) -> SessionLease;
    async fn lock_session_to_reopen(&self, id: &str) -> SessionLease;
    async fn sync_session_monitor_liveness(&self, id: &str, recoverable: bool);
    fn session_close_under_way(&self, id: &str) -> bool;
    async fn outlast_session_close(&self, id: &str) -> bool;
    async fn wait_for_session_teardown(&self, id: &str);
    fn session_teardown_in_flight(&self, id: &str) -> bool;
    async fn lifetime(&self, id: &str) -> Lifetime;
    fn effective_lifetime(&self, agent: &str, kind: &str, lifetime: Lifetime) -> Lifetime;
    async fn server_owns(&self, id: &str) -> bool;
    async fn monitor_anchor(&self, id: &str) -> Option<attn_protocol::TerminalID>;
    async fn harness_released(&self, agent: &str, profile: &str);
    fn harnesses_forget_profiles(&self, profiles: &[String]);
    async fn server_conversation(&self, id: &str) -> String;
    async fn hidden(&self, id: &str) -> bool;
    async fn starter_open(&self, id: &str) -> Option<attn_protocol::SessionID>;
    async fn runs_without_tile(&self, id: &str) -> bool;
    async fn works_without_tile(&self, id: &str) -> bool;
    async fn mirror_label(self: &Arc<Self>, id: &str);
    async fn session_live(&self, id: &str) -> bool;
    async fn terminal_live(&self, terminal: &str) -> bool;
    async fn session_phase(&self, id: &str) -> SessionPhase;
    async fn live_launch_profile(&self, profile: &str) -> Result<Profile, Error>;
    async fn place_announcing(
        self: &Arc<Self>,
        session: &Session,
        placement: Option<&LaunchPlacement>,
        requester: Option<&Arc<WsClient>>,
        announced: Option<&'static str>,
    ) -> Result<Placed, Error>;
    async fn resolve_desktop_ref(
        &self,
        profile: &Profile,
        named: &str,
    ) -> Result<Desktop, StoreError>;
    async fn resolve_desktop_target(
        &self,
        profile: &Profile,
        named: &str,
    ) -> Result<String, StoreError>;
    async fn resolve_target_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession>;
    async fn resolve_live_target_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession>;
    async fn live_session_named(
        &self,
        name: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession>;
    async fn resolve_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession>;
    async fn resolve_live_session(
        &self,
        named: &str,
        profile: &str,
    ) -> Result<SessionMatch, NotOneSession>;
    async fn apply_state(self: &Arc<Self>, session: &str, change: Change) -> bool;
    async fn lose_runtime(self: &Arc<Self>, session: &str, cause: Cause);
    fn session_display_name(&self, session: &Session) -> String;
    fn adapter(&self, agent: &str, kind: Kind) -> Result<Arc<dyn Adapter>, Error>;
    fn adapter_of(&self, agent: &str, kind: Kind) -> Arc<dyn Adapter>;
    async fn agent_of(&self, session: &str) -> String;
    fn tier_effort(&self, agent: &str, tier: &str) -> String;
    async fn session_shows_tool_images(&self, session: &str) -> bool;
    fn queue_holds_asks(&self) -> bool;
    fn joins_queue(&self, session: &Session) -> bool;
    async fn queue_order(&self, profile: &str) -> Option<QueueOrder>;
    async fn queue_folds(&self, profile: &str) -> bool;
    fn snoozing(&self, until: Option<SystemTime>) -> bool;
    async fn view_of_caller(&self, caller: &str) -> Option<String>;
    async fn open_shell_tile(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        tile: ShellTile<'_>,
    ) -> Result<String, Error>;
    async fn run_in_opened_tile(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        label: &str,
        command: &str,
    ) -> Result<(), Error>;
    async fn authorize_snooze(
        &self,
        caller: &str,
        session: &str,
        action: &str,
    ) -> Result<(), HandlerError>;
    async fn snooze_turn(self: &Arc<Self>, session: &str, until: &str) -> Result<(), HandlerError>;
    async fn wake_turn(self: &Arc<Self>, session: &str) -> Result<(), HandlerError>;
    fn session_closed(&self, doing: &str) -> Error;
    async fn terminal_shell(self: &Arc<Self>, host: &str)
    -> Result<TerminalShellResult, PartError>;
    async fn run_spawn_pipeline(
        self: &Arc<Self>,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
        run: Option<LaunchRun>,
    ) -> Result<Placed, Error>;
    async fn finish_launch(self: &Arc<Self>, placed: &Placed);
    async fn run_spawn_pipeline_protected(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
        run: Option<LaunchRun>,
    ) -> Result<Placed, Error>;
    async fn check_spawn_locked(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
    ) -> Result<(), Error>;
    async fn run_spawn_pipeline_locked(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        msg: SpawnSessionMessage,
        policy: SpawnPolicy,
        run: Option<LaunchRun>,
    ) -> Result<Placed, Error>;
    async fn launch_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        choice: ModelChoice,
    ) -> Result<LaunchModel, Error>;
    async fn chosen_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        choice: ModelChoice,
    ) -> Result<LaunchModel, Error>;
    async fn accept_saved_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        target: &LaunchTarget,
        model: &str,
    ) -> Result<(), Error>;
    async fn stop_hook_reported(self: &Arc<Self>, stop: StopMessage);
    async fn hand_back_turn(self: &Arc<Self>, session: &str);
    async fn turn_stays(&self, session: &str) -> bool;
    async fn settle_turn_of(self: &Arc<Self>, session: &str) -> Result<(), HandlerError>;
    async fn set_session_priority(&self, session: &str, priority: bool)
    -> Result<(), HandlerError>;
    async fn query(self: Arc<Self>, from: SocketCaller, m: QueryMessage) -> Value;
}
