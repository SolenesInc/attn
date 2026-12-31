use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_harness::Error;
use attn_harness::harness::{AssistantWindow, ConversationRef, OneShot, OneShotResult};
use attn_harness::headless::Task;
use attn_machine::jobs::Job;
use attn_machine::statetrace::Observation;
use attn_protocol::{
    ModelCall, ModelCallLogMessage, ModelCosts, ModelCostsMessage, MonitorCommandResult,
    SenderModelCallMessage, Session, SessionState,
};
use attn_rt::CancelCtx;
use attn_rt::socket::Conn;
use attn_session_monitor::{
    After, Attempt, Conversation, ConversationOutcome, CostSave, Delivery, Evidence, Launch,
    Monitor, Origin, Registry, View,
};
use attn_store::{AgentDriverReportCursor, StoreError};
use tokio::sync::OwnedSemaphorePermit;

use crate::monitor::headless::HeadlessCall;
use attnd_base::monitor::index;
use attnd_base::monitor::index::Committing;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::machines::bridge_session::BridgeSession;

#[interface(monitor)]
pub trait MonitorInterface {
    fn run_replaced(&self, session: &str, run: &str) -> bool;
    fn replacing_run(&self, session: &str, run: &str) -> Option<index::ReplacingRun<'_>>;
    fn reset_session_activity(&self, session: &str);
    async fn stored_runtime_view(&self, session: &str) -> Option<View>;
    async fn session_runtime_view(&self, session: &str) -> Option<View>;
    async fn runtime_view(self: &Arc<Self>, session: &str) -> View;
    fn recheck_workers_read_by(self: &Arc<Self>, session: &str);
    fn generates_activity(&self, session: &Session) -> bool;
    fn decorate_session_attention(&self, session: &mut Session);
    async fn settle_closes_finished(
        self: &Arc<Self>,
        session: &str,
    ) -> (bool, Result<(), attn_harness::Error>);
    async fn check_outpost_attention(
        self: &Arc<Self>,
        home: &CancelCtx,
        host: &str,
        link: &Arc<BridgeSession>,
    );
    async fn read_last_fact(self: &Arc<Self>);
    async fn answer_auto_settle_by_user(self: &Arc<Self>, session: &str) -> Result<bool, Error>;
    async fn live_state_with_reason(self: &Arc<Self>, session: &Session) -> (SessionState, String);
    fn committed_session_view(&self, session: &str) -> Option<View>;
    fn decorate_session_with_monitor_state(&self, session: &mut Session);
    async fn classify_plugin_stop(
        self: &Arc<Self>,
        session: Option<&Session>,
        text: &str,
    ) -> Result<String, Error>;
    async fn restore_transcript_watchers(&self);
    async fn arm_plugin_driver_silence_watch(&self, plugin: &str);
    async fn arm_plugin_driver_silence_watch_for_every_run(&self);
    fn note_plugin_driver_report(&self, session: &str);
    async fn write_terminal_pty(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        data: &[u8],
        source: &str,
    ) -> Result<(), Error>;
    async fn end_agent_driver_run(&self, session: &str) -> AgentDriverReportCursor;
    fn quiet_notifications(&self) -> bool;
    async fn touch_session(&self, session: &str);
    async fn sync_monitor_conversation(&self, session: &str);
    async fn resolve_monitor_conversation(
        self: &Arc<Self>,
        session: &str,
        proposed: &Conversation,
        source: Option<&Arc<Monitor>>,
    ) -> ConversationOutcome;
    async fn conversation_applied(
        self: &Arc<Self>,
        source: &Arc<Monitor>,
        outcome: ConversationOutcome,
    );
    async fn monitor_in_terminal(
        self: &Arc<Self>,
        terminal: &str,
        session: &str,
    ) -> Option<Arc<Monitor>>;
    async fn bind_monitor_terminals(self: &Arc<Self>);
    async fn bind_monitor_terminals_skipping(self: &Arc<Self>, skip: &str);
    async fn headless(
        self: &Arc<Self>,
        task: Task,
        harness: &str,
        session: &str,
    ) -> Result<HeadlessCall, Error>;
    async fn model_call(
        &self,
        task: Task,
        harness: &str,
        session: &str,
        at: SystemTime,
        took: Duration,
        model: &str,
        result: &OneShotResult,
        outcome: &str,
    ) -> ModelCall;
    fn one_shot(&self, harness: &str) -> Result<Arc<dyn OneShot>, Error>;
    async fn commit_runtime(
        self: &Arc<Self>,
        from: Committing<'_>,
        view: View,
        cost: Option<CostSave>,
    ) -> Result<After, Error>;
    fn session_monitor(&self, session: &str) -> Option<Arc<Monitor>>;
    async fn monitor_command(
        self: &Arc<Self>,
        session: &str,
        kind: &str,
        until: Option<SystemTime>,
        action: &str,
    ) -> Result<MonitorCommandResult, Error>;
    async fn place_delivery(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        delivery: &Delivery,
    ) -> Attempt;
    async fn assistant_window(&self, ctx: &CancelCtx, session: &Session)
    -> (AssistantWindow, bool);
    async fn keep_model_call(self: &Arc<Self>, profile: &str, call: ModelCall);
    async fn model_call_log(
        &self,
        profile: &str,
        m: &ModelCallLogMessage,
    ) -> Result<Vec<ModelCall>, StoreError>;
    async fn model_costs(
        &self,
        profile: &str,
        m: &ModelCostsMessage,
    ) -> Result<ModelCosts, StoreError>;
    fn admit_model_call(&self) -> Option<OwnedSemaphorePermit>;
    async fn model_call_harness(
        self: &Arc<Self>,
        profile: &str,
        named: &str,
        task: Task,
    ) -> Result<(String, HeadlessCall), Error>;
    async fn sender_model_call(self: Arc<Self>, m: SenderModelCallMessage, conn: Conn);
    async fn check_model_call_spare(self: &Arc<Self>);
    async fn replay_pending_conversations(self: &Arc<Self>);
    async fn conversation_here(&self, session: &str) -> Option<ConversationRef>;
    async fn push_monitor_policy(&self, session: &str);
    async fn push_monitor_policies(self: Arc<Self>);
    fn present_until(&self) -> Option<SystemTime>;
    fn presence_idle_limit(&self) -> Duration;
    fn monitor_registry(self: &Arc<Self>) -> &Arc<Registry>;
    async fn start_session_monitor(self: &Arc<Self>, session: &str) -> Option<Arc<Monitor>>;
    async fn start_session_monitor_with_record(
        self: &Arc<Self>,
        session: &str,
        launch: Launch,
    ) -> Option<Arc<Monitor>>;
    async fn start_session_monitor_seeded(
        self: &Arc<Self>,
        seed: &Session,
        fresh: Evidence,
    ) -> Option<Arc<Monitor>>;
    async fn monitor_launch(&self, session: &str) -> Launch;
    async fn forget_monitor(&self, session: &str);
    fn kick_monitor_terminals(self: &Arc<Self>);
    fn monitor_profile_owner(&self, job: &Job, subject: &str) -> Option<String>;
    fn record_state_observation(&self, session: &str, observed: Observation);
    fn trace_state_veto(&self, session: &str, origin: Origin, claim: &str, reason: &str);
    fn trace_state_evidence(&self, session: &str, origin: Origin, claim: &str);
    fn trace_permission_mode(&self, session: &str, mode: &str);
}
