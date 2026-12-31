use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::{Caller, HandlerError};
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_garden::profiles;
use attn_garden::profiles::{Desktop, Profile as ProfilesProfile};
use attn_git::checkout::{LocalPath, Ready};
use attn_harness::Error;
use attn_harness::harness::RunEndReason;
use attn_links::bridge;
use attn_network::answers::HttpBody;
use attn_network::enrollment::Status;
use attn_protocol::{
    ClientHelloMessage, DaemonWarning, Desktop as ProtocolDesktop, LeafMoved, Profile, Session,
    SetSettingMessage, SettingEntry,
};
use attn_rt::bus::Event;
use attn_rt::receive::{Denied, PartError, Refusal, SocketCaller};
use attn_rt::{BoxFuture, CancelCtx, socket};
use attn_store::{Machine as MachineRow, StoreError};
use attn_terminals::ptybackend::{ExitInfo, SpawnOptions};
use hyper::body::Incoming;
use hyper::{Request, Response};
use serde_json::Value;
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_util::sync::WaitForCancellationFutureOwned;

use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::daemon::machine_path;
use attnd_base::daemon::machine_path::Machine as MachinePathMachine;
use attnd_base::daemon::profile_action::{Asked, ProfileActionOutcome, ProfileActionResult};
use attnd_base::daemon::recovery::{Missing, Settling};
use attnd_base::daemon::websocket::Reached;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::recovery::PreviousRun;
use attnd_state::daemon::steps::Step;
use attnd_state::daemon::websocket::{Outbound, WsClient};
use attnd_state::machines::app_relay::AppRelay;
use attnd_state::monitor::presence::ClientPresence;

#[interface(daemon)]
pub trait DaemonInterface {
    fn socket_limits() -> socket::Limits;
    async fn session_host(&self, session: &str) -> String;
    fn client_presences(&self) -> Vec<ClientPresence>;
    async fn publish_fact(&self, name: &str, subject: &str);
    async fn publish_facts(&self, facts: Vec<Event>);
    async fn publish_ephemeral(&self, fact: EphemeralFact);
    async fn publish_ephemerals(&self, facts: Vec<EphemeralFact>);
    async fn session_profile_owner(&self, id: &str) -> String;
    async fn require_session_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied>;
    async fn require_terminal_in_profile(
        &self,
        selected: &str,
        terminal: &str,
    ) -> Result<(), Denied>;
    async fn require_tile_in_profile(&self, selected: &str, tile: &str) -> Result<(), Denied>;
    async fn require_desktop_in_profile(&self, selected: &str, desktop: &str)
    -> Result<(), Denied>;
    async fn socket_caller_of(&self, ctx: &CancelCtx, frame: &[u8]) -> SocketCaller;
    fn install_enrollment(&self, status: Status);
    async fn adopt_home_id(&self, status: &Status) -> Result<(), String>;
    fn start_held(&self);
    fn start_yielded(&self);
    async fn hold_home(self: &Arc<Self>, move_id: &str) -> Result<(), String>;
    async fn resume_home(self: &Arc<Self>) -> Result<(), String>;
    async fn apply_enrollment(self: &Arc<Self>, unchanged: &[Step]) -> Result<(), String>;
    async fn launch_env(&self, ctx: &CancelCtx) -> Result<Vec<String>, String>;
    fn capturing_login_env(&self) -> bool;
    fn login_env_failed(&self) -> bool;
    async fn await_harness(&self, ctx: &CancelCtx, agent: &str);
    async fn machine_names(&self) -> Result<Vec<Machine>, HandlerError>;
    async fn name_of_this_machine(&self) -> String;
    async fn read_machine(&self, text: &str) -> Result<machine_path::Machine, HandlerError>;
    async fn read_machine_path(
        &self,
        text: &str,
    ) -> Result<Option<(machine_path::Machine, String)>, HandlerError>;
    async fn refuse_machine_name_taken(&self, name: &str) -> Result<(), HandlerError>;
    async fn machine_by_id(&self, id: &str) -> Result<Option<MachineRow>, HandlerError>;
    async fn session_place(&self, session: &str) -> MachinePathMachine;
    fn is_here(&self, host: &str) -> bool;
    async fn runs_here(&self, session: &Session) -> bool;
    async fn local_directory(&self, session: &Session) -> Option<LocalPath>;
    async fn answer_profile_action(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        asked: Asked,
        outcome: ProfileActionResult,
    ) -> Option<BoxFuture<()>>;
    fn fail_profile_action(&self, client: &Arc<WsClient>, asked: Asked, err: &StoreError);
    fn refuse_profile_action(
        &self,
        client: &Arc<WsClient>,
        action: &str,
        request_id: &str,
        refusal: &Refusal,
    );
    async fn publish_arrangement_changed(&self, profile_id: &str);
    async fn publish_arrangements_changed(&self, profiles: &[String]);
    async fn publish_arrangement(&self, profile_id: &str, moved: &[LeafMoved]);
    fn publishing_arrangement(
        self: &Arc<Self>,
        profile_id: &str,
        moved: Vec<LeafMoved>,
    ) -> Option<BoxFuture<()>>;
    fn desktop_changed(self: &Arc<Self>, desktop: Desktop) -> ProfileActionOutcome;
    async fn project_snapshot(self: &Arc<Self>, event: &'static str);
    async fn send_profile_snapshots(self: &Arc<Self>, client: &Arc<WsClient>);
    async fn live_protocol_profiles(&self) -> Result<Vec<Profile>, StoreError>;
    fn protocol_desktop(&self, desktop: profiles::Desktop) -> Result<ProtocolDesktop, String>;
    async fn send_arrangement(&self, client: &Arc<WsClient>, request_id: &str);
    async fn handle_pty_exit(self: &Arc<Self>, info: ExitInfo);
    async fn end_run(
        self: &Arc<Self>,
        id: &str,
        reason: RunEndReason,
        exit_code: Option<i32>,
        signal: &str,
    );
    async fn clear_exit_screen_before(&self, session_id: &str, before: SystemTime);
    async fn spawn_terminal(
        &self,
        ctx: &CancelCtx,
        dir: &Ready,
        options: SpawnOptions,
    ) -> Result<(), Error>;
    async fn require_launchable_host(&self, ctx: &CancelCtx) -> Result<(), Error>;
    fn is_recovering(&self) -> bool;
    fn terminals_found(&self) -> bool;
    fn terminals_ready(&self) -> bool;
    fn set_terminals_ready(&self);
    fn terminals_made_ready(&self) -> WaitForCancellationFutureOwned;
    fn recovery_began(&self) -> SystemTime;
    fn recovery_settled(&self) -> WaitForCancellationFutureOwned;
    async fn interrupted_closes_on(&self, outpost: &str) -> Vec<String>;
    async fn recover_missing_session(
        self: &Arc<Self>,
        previous: &PreviousRun,
        id: &str,
        missing: Missing<'_>,
    ) -> Settling;
    async fn stop_terminals_without_session(self: &Arc<Self>);
    async fn finish_interrupted_close(
        self: &Arc<Self>,
        session: &str,
        shown: bool,
        complete: bool,
        running: &[String],
    ) -> Settling;
    async fn bridge(&self, cmd: &str, message: &Value) -> Result<Option<bridge::Conn>, PartError>;
    async fn terminal_bridge(
        &self,
        cmd: &str,
        message: &Value,
    ) -> Result<Option<bridge::Conn>, PartError>;
    async fn call_frame(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        cmd: &str,
        message: &Value,
    ) -> Result<Value, PartError>;
    async fn known_session_profile(&self, id: &str) -> Option<String>;
    async fn sessions_for_caller(&self, caller: &Caller) -> Vec<Session>;
    async fn setting_value(
        &self,
        spec: &Setting,
        key: &str,
        computed: Option<&BTreeMap<String, String>>,
        profile: &str,
    ) -> String;
    async fn settings_profile(
        &self,
        session: Option<&str>,
        requested: &attn_protocol::ProfileRef,
    ) -> Result<ProfilesProfile, PartError>;
    fn setting_values(&self) -> BTreeMap<String, String>;
    fn stored_setting_values(&self) -> BTreeMap<String, String>;
    fn warnings(&self) -> Vec<DaemonWarning>;
    fn clear_warnings(&self);
    fn add_warning(&self, code: &str, message: &str);
    fn serve_connection(self: &Arc<Self>, conn: TcpStream, peer: SocketAddr);
    async fn serve_websocket(
        self: &Arc<Self>,
        request: Request<Incoming>,
        reached: Reached,
        machine_link: bool,
    ) -> Response<HttpBody>;
    fn hang_up(&self, client: &Arc<WsClient>, code: CloseCode, reason: &str);
    fn send_outbound(&self, client: &Arc<WsClient>, message: Outbound) -> bool;
    async fn send_stream(&self, client: &WsClient, message: Outbound) -> bool;
    fn send_command_error(&self, client: &Arc<WsClient>, cmd: &str, error: &str);
    fn publish_session_message(&self, profile_id: &str, session: &str, message: &Value);
    fn publish_to_profile(&self, profile_id: &str, message: &Value);
    fn publish_to_app(&self, profile_id: &str, message: &Value);
    fn answer_command(
        &self,
        client: &Arc<WsClient>,
        request_id: Option<&str>,
        outcome: Result<(), &str>,
    ) -> bool;
    fn hello_refusal(&self, relay: Option<&AppRelay>, m: &ClientHelloMessage) -> Option<Value>;
    async fn select_profile(self: &Arc<Self>, client: &Arc<WsClient>, selected: String);
    async fn set_setting(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: SetSettingMessage,
    ) -> Result<SettingEntry, PartError>;
    async fn secret(self: &Arc<Self>, ctx: &CancelCtx, of: &Setting) -> Result<String, PartError>;
    async fn apply_setting_change(self: &Arc<Self>, key: &str, value: &str, committed: bool);
    async fn refresh_changed_settings(
        self: &Arc<Self>,
        before: &BTreeMap<String, String>,
        restated: &[&str],
    );
    async fn project_settings_updated(self: &Arc<Self>, changed_key: &str);
    async fn settings_snapshot(&self, profile: &str) -> BTreeMap<String, String>;
    fn default_terminal_model(&self, agent: &str) -> String;
    fn default_terminal_effort(&self, agent: &str) -> String;
    async fn launch_context_window_cap(&self, session: &str, agent: &str) -> i64;
}
