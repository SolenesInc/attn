use std::sync::Arc;

use attn_adapters::plugin::jsonrpc_peer::CallError;
use attn_adapters::plugin::rpc::Connection;
use attn_harness::chat_commands::ModelEfforts;
use attn_harness::harness::McpServer;
use attn_protocol::HarnessCatalogMessage;
use attn_rt::CancelCtx;
use attn_rt::socket::Conn;
use attn_store::{PluginSetup, SavedCheckout, Worktree};
use attn_transcript::attnskill::PluginSkill;

use attnd_base::plugins::worktree::{BeforeCreate, ProvidedWorktree, SetupBy};
use attnd_base::repositories::worktree_saved::Removal;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::plugins::harness_models::{ModelCatalog, ModelScope};
use attnd_state::plugins::registry::SurfaceHandler;

#[interface(plugins)]
pub trait PluginsInterface {
    fn connected_plugin(&self, name: &str) -> Result<Arc<Connection>, CallError>;
    async fn converse_with_plugin(self: Arc<Self>, frame: &[u8], conn: Conn) -> Option<Conn>;
    fn enabled_plugin_skills(&self) -> Vec<PluginSkill>;
    fn enabled_plugin_mcp_servers(&self) -> Vec<McpServer>;
    fn has_driver(&self, agent: &str) -> bool;
    async fn project_harness_catalog(self: &Arc<Self>);
    async fn send_harness_catalog(self: &Arc<Self>, client: &Arc<WsClient>);
    async fn harness_catalog_message(self: &Arc<Self>) -> HarnessCatalogMessage;
    async fn load_harness_models(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &ModelScope,
        refresh: bool,
    ) -> Result<(ModelCatalog, bool), String>;
    async fn harness_models_changed(
        self: &Arc<Self>,
        harness: &str,
        kind: Option<&str>,
        profile: &str,
    );
    fn known_model_name(&self, scope: &ModelScope, id: &str) -> String;
    fn known_model_efforts(&self, scope: &ModelScope, id: &str) -> ModelEfforts;
    async fn tell_models_changed(self: &Arc<Self>, harness: &str, kind: &str);
    async fn models_of_harness(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &ModelScope,
        refresh: bool,
    ) -> Result<ModelCatalog, String>;
    async fn resolve_tier_model(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        harness: &str,
        tier: &str,
        explicit: &str,
    ) -> Result<String, String>;
    async fn one_shot_model_refused(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        agent: &str,
        model: &str,
    ) -> Result<(), String>;
    async fn start_discovered_plugins(self: &Arc<Self>) -> usize;
    async fn plugin_command_env(&self, extra: &[String]) -> Vec<String>;
    async fn await_surface_handler(
        &self,
        ctx: &CancelCtx,
        plugin: &str,
        surface: &str,
    ) -> attn_git::Result<SurfaceHandler>;
    async fn dispatch_worktree_create_provider(
        &self,
        ctx: &CancelCtx,
        asked: &BeforeCreate,
        accepts_earlier_worktree: bool,
    ) -> attn_git::Result<Option<ProvidedWorktree>>;
    async fn dispatch_worktree_delete_provider(
        &self,
        main_repo: &str,
        path: &str,
        branch: &str,
    ) -> attn_git::Result<bool>;
    fn setup_of_new_worktree(&self, provider: &str) -> Vec<String>;
    fn surface_plugins(&self, surface: &str) -> Vec<String>;
    fn setup_plugins_of(&self, wt: &Worktree) -> SetupBy;
    async fn capture_worktree_setup(
        &self,
        ctx: &CancelCtx,
        wt: &Worktree,
        by: &SetupBy,
        tip: &str,
    ) -> Removal<Vec<PluginSetup>>;
    async fn restore_worktree_setup(
        &self,
        ctx: &CancelCtx,
        row: &SavedCheckout,
    ) -> attn_git::Result<()>;
}
