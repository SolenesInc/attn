use std::path::PathBuf;
use std::sync::Arc;

use attn_foundation::command::{Caller, HandlerError};
use attn_foundation::who::Address;
use attn_garden::layouttree::TileLeaf;
use attn_garden::profiles::Desktop;
use attn_markdown::json::Value;
use attn_modules::modules::{Manifest, Source};
use attn_network::answers::HttpBody;
use attn_protocol::{LeafMoved, ModuleDataChangeResult, ModuleProgramsEvent};
use attn_rt::CancelCtx;
use attn_store::{Artifact, StoreError};
use hyper::body::Incoming;
use hyper::{Request, Response};

use attnd_base::modules::artifacts::ArtifactHost;
use attnd_base::modules::module_commands::ModuleCall;
use attnd_base::modules::surface_session::SurfaceAction;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::modules::module_commands::RunResult;
use attnd_state::modules::module_programs::ProgramKey;
use attnd_state::modules::surface_stream::CallOutcome;

#[interface(modules)]
pub trait ModulesInterface {
    async fn remove_modules_of_profile(self: &Arc<Self>, profile: &str);
    async fn artifact_receiver(&self, a: &Artifact) -> Option<Address>;
    async fn answer_artifact_host(
        self: &Arc<Self>,
        request: Request<Incoming>,
        named: ArtifactHost,
    ) -> Response<HttpBody>;
    async fn run_module_command(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        profile: &str,
        call: ModuleCall,
    ) -> Result<RunResult, HandlerError>;
    async fn reconcile_module_data(self: &Arc<Self>, profile: &str, manifest: &Manifest);
    async fn forget_module_data(&self, profile: &str, module: &str);
    async fn write_module_data(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
        path: Vec<String>,
        value: Option<Value>,
    ) -> Result<ModuleDataChangeResult, HandlerError>;
    async fn set_up_again(self: &Arc<Self>, names: &[String]);
    async fn set_up_modules_of(self: &Arc<Self>, profiles: &[String]);
    async fn named_module(
        self: &Arc<Self>,
        caller: &Caller,
        module: &str,
    ) -> Result<String, HandlerError>;
    async fn sync_module_programs_in_turn(self: &Arc<Self>, profile: &str, module: &str);
    fn programs_held_for_home(&self) -> Vec<String>;
    async fn end_programs_for_home(&self);
    fn stop_unwanted_programs(self: &Arc<Self>, machine: &str, held: &[String]);
    async fn end_programs_on_outpost(&self, machine: &str);
    fn module_program_processes(&self) -> Vec<(ProgramKey, i32)>;
    async fn runs_a_module_program(&self, profile: &str, source: &Source) -> bool;
    async fn module_programs_event(&self, profile: &str, source: &Source) -> ModuleProgramsEvent;
    fn module_files_folder(&self, profile: &str, name: &str) -> PathBuf;
    fn module_folder(&self, profile: &str, name: &str) -> String;
    async fn require_running_module(&self, profile: &str, name: &str) -> Result<(), HandlerError>;
    async fn running_modules(&self, profile: &str) -> Result<Vec<Source>, HandlerError>;
    async fn modules_profile_of(&self, profile: &str) -> Result<String, HandlerError>;
    async fn modules_profile(&self, caller: &Caller) -> Result<String, HandlerError>;
    async fn running_module(&self, profile: &str, name: &str) -> Result<Source, HandlerError>;
    async fn send_module_sources(self: &Arc<Self>, client: &Arc<WsClient>);
    async fn send_modules_of_plugins(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        removed: &[String],
        active: &[String],
    );
    fn wire_module_params(&self, params: &str) -> Option<String>;
    fn module_tile_params(&self, params: &str) -> Result<String, StoreError>;
    fn surface_tile_params(&self, profile: &str, params: &str) -> Result<String, StoreError>;
    fn shown_surface(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<(String, attn_markdown::json::Map), HandlerError>;
    fn surface_files(&self, profile: &str, id: &str)
    -> Result<(String, Vec<String>), HandlerError>;
    async fn surface_tile_closed(&self, desktop: &Desktop, tile: &str, shown: Option<TileLeaf>);
    fn surface_tiles_moved(&self, moved: &[LeafMoved]);
    async fn close_desktop_surfaces(&self, desktop: &Desktop);
    async fn close_profile_surfaces(&self, profile: &str);
    async fn close_session_surfaces(&self, session: &str);
    async fn run_surface_action(
        self: &Arc<Self>,
        a: SurfaceAction,
    ) -> Result<CallOutcome, HandlerError>;
}
