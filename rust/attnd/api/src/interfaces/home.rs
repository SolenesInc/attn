use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::setting::Setting;
use attn_harness::harness::ModelCall;
use attn_links::bridge;
use attn_links::bridge::{Identity, MoveState, Refusal};
use attn_links::outpostbuild::{Binaries, Source};
use attn_machine::analytics::Build;
use attn_machine::jobs::Job;
use attn_protocol::{HomeMove, NotificationsUpdatedMessage, Response, UpdateStatusMessage};
use attn_rt::receive::PartError;
use attn_rt::{BoxFuture, CancelCtx};
use attn_session_monitor::Run;
use attn_store::TerminalBinding;
use brout::decision::Request as Question;
use brout::gateway::Config;
use brout::router::Decided;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use attnd_base::home::home_move::Answered;
use attnd_base::home::vents::VentLaunch;
use attnd_base::home::ws_tasks::JobOwners;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;

#[interface(home)]
pub trait HomeInterface {
    fn analytics_copy_source(&self) -> String;
    async fn analytics_secret(&self) -> Result<Vec<u8>, String>;
    fn analytics_captured_since(&self, at: Option<SystemTime>) -> bool;
    async fn configure_analytics(self: &Arc<Self>);
    async fn start_analytics(self: &Arc<Self>) -> Result<(), String>;
    async fn record_sample(&self, name: &str, session: &str, props: Value);
    async fn record_run_ended(self: &std::sync::Arc<Self>, session: &str, run: Run);
    async fn model_called(&self, session: &str, at: SystemTime, call: ModelCall);
    fn analytics_build(&self) -> Build;
    async fn queue_analytics_forward(&self);
    fn retry_failed_brout_load(self: &Arc<Self>) -> BoxFuture<()>;
    fn brout_unavailable_reason(&self) -> Option<String>;
    fn brout_decides(&self) -> bool;
    async fn brout_decide(&self, ctx: &CancellationToken, asked: &Question) -> Decided;
    fn brout_endpoint_state(&self) -> String;
    fn brout_endpoint_state_json(&self) -> String;
    async fn save_brout_document(&self, doc: Config) -> Result<String, String>;
    async fn bridge_move_state(&self) -> Option<MoveState>;
    async fn home_move_status(&self) -> Result<HomeMove, String>;
    async fn roll_back_home_move(self: &Arc<Self>, ctx: &CancelCtx) -> Answered;
    async fn home_move_admit(self: &Arc<Self>, home: &Identity) -> Option<Refusal>;
    async fn follow_rolled_back_move(self: &Arc<Self>, outpost: &str, err: Option<&bridge::Error>);
    async fn finish_move_on_bridge(&self, home: &str);
    async fn home_returned(self: &Arc<Self>, outpost: &str);
    fn move_holds_agents(&self) -> Option<&'static str>;
    async fn send_home_paths(&self, client: &Arc<WsClient>, profile: &str);
    async fn forget_shared_build_of_former_home(&self);
    async fn home_bridged(&self);
    fn home_still_starting(&self);
    async fn settle_machines_left_behind(&self);
    async fn home_refused_by_build(
        self: &Arc<Self>,
        destination: &str,
        home: &Identity,
    ) -> Option<Refusal>;
    async fn update_status_away_from_home(&self, asked: &UpdateStatusMessage) -> Option<Response>;
    async fn record_heard_fleet(&self, answer: &[u8]);
    async fn source_binaries(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        cache: &str,
        source: &Source,
        platform: &str,
        phase: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Binaries, Arc<dyn std::error::Error + Send + Sync>>;
    fn holds_no_home(&self) -> bool;
    async fn end_held_shell(
        self: &Arc<Self>,
        held: &TerminalBinding,
        reason: &str,
    ) -> Result<(), PartError>;
    fn kick_move_check_terminal_settling(self: &Arc<Self>);
    async fn unread_notifications(&self, profile: &str) -> NotificationsUpdatedMessage;
    async fn notify_task_terminal_failure(self: &Arc<Self>, job: &Job);
    async fn resolve_task_failure(&self, job: &Job);
    fn clear_home_update_notice(&self);
    fn home_update_notice_text(&self, home: &str) -> Option<String>;
    async fn run_release_check_loop(&self);
    fn update_settings(&self) -> [(&'static Setting, String); 7];
    async fn launch_vent_intent(&self, session: &str) -> VentLaunch;
    async fn vent_own_fault(&self, profile: &str, text: &str);
    async fn job_owners(&self, job: &Job) -> JobOwners;
}
