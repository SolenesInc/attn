use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_documents::files::{Address, Error as FileError, Files, Opened};
use attn_documents::fsdoc;
use attn_foundation::command::{Caller, HandlerError, Refusal};
use attn_garden::layouttree::Node;
use attn_garden::profiles::{Desktop, Profile};
use attn_links::bridge::Conn;
use attn_network::codenav::Definitions;
use attn_protocol::{
    CallerPath, CallerPaths, ReviewSentMessage, TileDocument, TileDocumentReadMessage,
    TileDocumentVersion, TileDocumentWriteMessage, TileDocumentWriteResultMessage,
    TileRequestMessage, TileResultMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use attn_store::{FileActivity, StoreError};

use crate::desktops_files::files::AddressedFiles;
use attnd_base::daemon::profile_action::ProfileActionResult;
use attnd_base::desktops_files::agent_tiles::{AgentLocation, AgentTile};
use attnd_base::desktops_files::caller_paths::CallerAsk;
use attnd_base::desktops_files::tile_commands::PlacedTile;
use attnd_macros::interface;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::desktops_files::desktop_tile_content::DocumentTile;
use attnd_state::machines::bridge_session::BridgeSession;

#[interface(desktops_files)]
pub trait DesktopsFilesInterface {
    async fn current_agent_in_profile(
        &self,
        caller: &str,
        profile: &str,
    ) -> Result<AgentLocation, StoreError>;
    async fn open_tile_beside_agent(
        &self,
        location: AgentLocation,
        tile: &AgentTile,
        focus: bool,
    ) -> Result<(Desktop, String), StoreError>;
    async fn caller_path(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        asked: CallerPath,
    ) -> Result<(String, Vec<String>), HandlerError>;
    async fn ask_callers_machine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        caller: &Caller,
        ask: CallerAsk,
    ) -> Result<CallerPaths, HandlerError>;
    fn code_nav_idle_stop(&self) -> Duration;
    async fn code_nav_definitions(&self, repository: &str) -> Definitions;
    fn nudge_desktop_tile_content(&self);
    fn document_tiles_on_current_desktop(
        &self,
        profile: &Profile,
        desktops: &[Desktop],
    ) -> Vec<DocumentTile>;
    async fn keep_tile_documents_watched(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        conn: Option<Conn>,
    );
    fn record_written_tile_document(
        self: &Arc<Self>,
        host: &str,
        path: &str,
        profile: &str,
        content: &str,
        hash: &str,
        version: i64,
    );
    async fn tile_document_error(&self, host: &str, err: &PartError) -> String;
    async fn tile_document_read_error(&self, host: &str, document: &TileDocument)
    -> Option<String>;
    async fn show_session(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        session: &str,
        beside: Option<attn_garden::profiles::Placement>,
    ) -> ProfileActionResult;
    async fn desktop_named(&self, profile: &Profile, named: &str) -> Result<Desktop, StoreError>;
    async fn file_cache_belongs_to(&self, home: &str);
    async fn bring_file_to_host(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        at: Address,
        host: &str,
    ) -> Result<String, FileError>;
    async fn forget_files_of_deleted_profiles(self: &Arc<Self>);
    fn start_forgetting_files_on(self: &Arc<Self>, host: &str, session: &Arc<BridgeSession>);
    async fn keep_missing_ask_files(self: &Arc<Self>, ctx: &CancelCtx, host: &str);
    async fn report_linked_files(self: &Arc<Self>, session: &str, message: &str);
    async fn file_openers_setting(&self, profile: &str) -> String;
    async fn send_file_openers(self: &Arc<Self>);
    async fn placed_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Result<(String, String), HandlerError>;
    async fn placed_folder(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Result<(String, String), HandlerError>;
    async fn addressed_files(self: &Arc<Self>) -> Files<AddressedFiles>;
    async fn find_held_file(self: &Arc<Self>, profile: &str, at: &Address) -> Opened;
    async fn open_file_on_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Opened;
    async fn open_path_here(&self, profile: &str, path: &str) -> Opened;
    fn fs_store(&self, root: &str) -> fsdoc::Store;
    async fn broadcast_fs_changed(self: &Arc<Self>, root: &str, origin: &str, paths: &[String]);
    async fn ensure_notebook_watcher(self: &Arc<Self>, root: &str);
    async fn prune_root_watchers(self: &Arc<Self>);
    async fn review_sent(self: &Arc<Self>, msg: ReviewSentMessage) -> Result<(), String>;
    async fn placed_tiles(&self, profile: &str) -> Result<Vec<PlacedTile>, StoreError>;
    async fn report_tile_documents(self: &Arc<Self>, changed: Vec<TileDocumentVersion>);
    async fn allowed_document_write(&self, profile: &str, path: &str) -> Result<(), String>;
    async fn sync_local_written_tile_document(
        self: &Arc<Self>,
        path: &str,
        content: &str,
        hash: &str,
    );
    async fn call_tile_document_read(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: TileDocumentReadMessage,
    ) -> Result<TileDocument, String>;
    async fn call_tile_document_write(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: TileDocumentWriteMessage,
    ) -> Result<TileDocumentWriteResultMessage, String>;
    async fn presser(&self, caller: &Caller) -> Option<String>;
    async fn ask_placed_tiles(
        &self,
        profile: &str,
        target: &str,
        tiles: &[PlacedTile],
        request: TileRequestMessage,
    ) -> Result<TileResultMessage, Refusal>;
    async fn save_shot(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        to: &str,
        png: String,
    ) -> Result<(i64, i64), HandlerError>;
    fn recheck_tile_waits(&self);
    fn module_event_said(
        &self,
        profile: &str,
        module: &str,
        event: &str,
        tile: &str,
        value: Option<&str>,
    );
    async fn move_file_tiles(&self, profile: &str, from: &str, to: &str) -> Result<(), StoreError>;
    fn wire_tree(&self, tree: Node) -> Node;
    fn open_sent_files_enabled(&self) -> bool;
    async fn receive_sent_file(
        self: &Arc<Self>,
        session: &str,
        path: &str,
        at: SystemTime,
        profile: &str,
    );
    async fn record_shown_file(&self, session: &str, host: &str, path: &str, at: SystemTime);
    async fn sent_file_activity(
        &self,
        session: &str,
        host: &str,
        path: &str,
        at: SystemTime,
        profile: &str,
    ) -> FileActivity;
}
