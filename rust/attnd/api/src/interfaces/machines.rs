use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{Caller, CommandError, HandlerError, Refusal, Then};
use attn_harness::Error;
use attn_links::bridge::{Build, Conn, Error as BridgeError, Identity};
use attn_links::messages::ForwardRequest;
use attn_links::outpostbuild::Binaries;
use attn_links::outpostssh::Client;
use attn_machine::machinevitals::Vitals;
use attn_network::answers::HttpBody;
use attn_network::enrollment::Home;
use attn_protocol::{CopyRow, MachineReading, OutpostsUpdatedMessage, SpawnSessionMessage};
use attn_rt::CancelCtx;
use attn_rt::receive::{PartError, SocketCaller};
use attn_rt::socket::Conn as SocketConn;
use attn_session_monitor::{Exit, View};
use attn_store::Machine;
use hyper::body::Incoming;
use hyper::{Request, Response};

use attnd_base::machines::Answering;
use attnd_base::machines::forward::Out;
use attnd_base::machines::outpost_update::InstallError;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::machines::bridge_session::BridgeSession;

#[interface(machines)]
pub trait MachinesInterface {
    fn answering_within(&self, ctx: &CancelCtx, timer: &str, limit: Duration) -> Answering;
    async fn answer_vitals(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        readings: &mut [MachineReading],
        at_once: bool,
    );
    fn relayed_from(&self, client: &WsClient) -> String;
    async fn relay_app_to_home(self: &Arc<Self>, request: Request<Incoming>) -> Response<HttpBody>;
    async fn outpost_of_session(&self, session: &str) -> Option<String>;
    async fn unreachable_session_host(&self, session: &str) -> Option<String>;
    fn enrollment_home(&self) -> Home;
    async fn known_machine(&self, id: &str) -> Result<Machine, PartError>;
    async fn machine_vitals(&self, ctx: &CancelCtx, folders: &[String]) -> Result<Vitals, String>;
    async fn home_conn(&self) -> Result<Conn, PartError>;
    fn home_unreachable(&self) -> Refusal;
    fn home_bridge(&self) -> Option<Conn>;
    fn asking_outpost(&self, from: &SocketCaller) -> Option<String>;
    async fn fleet_platforms(&self) -> Vec<String>;
    async fn missing_outpost_platforms(
        &self,
        ctx: &CancelCtx,
        build: &Build,
        without: &[String],
        app_machine: &str,
    ) -> Vec<String>;
    async fn outpost_conn(&self, host: &str) -> Result<Conn, PartError>;
    async fn outpost_session_for(&self, host: &str) -> Result<Arc<BridgeSession>, PartError>;
    async fn outpost_named(&self, id: &str) -> Result<String, String>;
    async fn outpost_name(&self, host: &str) -> String;
    async fn outpost_is_connected(&self, host: &str) -> bool;
    async fn remote_folder(
        self: &Arc<Self>,
        machine: &str,
        path: &str,
    ) -> Result<String, HandlerError>;
    fn outpost_settings(&self) -> (String, String, String);
    fn outpost_unreachable(&self, err: &Error) -> bool;
    fn bridge_answered(&self, err: &Error) -> bool;
    async fn require_session_host(&self, id: &str) -> Result<(), Error>;
    fn bridge_identity(&self) -> Identity;
    fn away_from_home(&self, session: &str) -> bool;
    async fn forward(
        &self,
        ctx: &CancelCtx,
        frame: &[u8],
        conn: &mut SocketConn,
        heard: Option<&mut Vec<u8>>,
    ) -> Result<(), PartError>;
    async fn forward_frame(
        &self,
        ctx: &CancelCtx,
        frame: &[u8],
        request: &ForwardRequest,
        out: Out<'_>,
    ) -> Result<(), PartError>;
    async fn forward_command(
        &self,
        ctx: &CancelCtx,
        caller: &Caller,
        name: &str,
        args: &str,
    ) -> Result<Then, Refusal>;
    async fn run_machine_load_loop(&self);
    async fn run_agent_limits_loop(self: &Arc<Self>);
    async fn set_session_memory_limit(
        self: &Arc<Self>,
        id: &str,
        limit: &str,
    ) -> Result<String, CommandError>;
    async fn retry_outpost_command(
        self: &Arc<Self>,
        message: SpawnSessionMessage,
        policy: SpawnPolicy,
    ) -> Result<(), Error>;
    async fn finish_command_terminal(&self, session: &str, exit: &Exit) -> bool;
    async fn recovered(&self) -> Result<(), String>;
    async fn apply_outpost_copy(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        home: &str,
        rows: Vec<CopyRow>,
        launching: &str,
    ) -> Result<(), String>;
    async fn apply_session_copy(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        rows: Vec<CopyRow>,
    ) -> Result<(), String>;
    async fn copied_session(&self, session: &str) -> bool;
    async fn running_session_terminals(
        &self,
        session: &str,
        removed: &[String],
    ) -> Vec<attn_protocol::TerminalID>;
    async fn reconnect_outpost_on_home_build(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &Machine,
    ) -> Result<(), BridgeError>;
    async fn outpost_binaries(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        build: &Build,
        platform: &str,
        phase: &mut (dyn FnMut(&str) + Send),
    ) -> Result<Binaries, InstallError>;
    async fn apply_home_view(
        self: &Arc<Self>,
        session: &str,
        view: View,
        bridge: Option<&BridgeSession>,
    ) -> bool;
    async fn recover_session_state(self: &Arc<Self>, id: &str);
    fn outpost_ssh(&self, row: &Machine) -> Client;
    async fn note_outpost_platform(&self, id: &str, platform: &str);
    fn dials_home(&self) -> bool;
    fn redial_home(&self);
    fn home_ssh(&self, destination: &str) -> Client;
    async fn outposts_message(&self) -> OutpostsUpdatedMessage;
}
