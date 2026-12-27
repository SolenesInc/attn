//! The methods that this crate and those below it give to types of other crates.

pub use crate::agents::agent_tools::{AgentToolMethods as _, ToolDefinitionMethods as _};
pub use crate::agents::chat_watch::ChatWatchesMethods as _;
pub use crate::agents::external_mcp::OfferedToolsMethods as _;
pub use crate::agents::returned_input::ReturnedInputsMethods as _;
pub use crate::agents::tender_resume::{LedgerMethods as _, TenderResumesMethods as _};
pub use crate::conversations::agent_close_compact::{CompactionsMethods as _, PendingMethods as _};
pub use crate::daemon::DaemonMethods as _;
pub use crate::daemon::bus::DaemonMethods as _;
pub use crate::daemon::command_scope::DaemonMethods as _;
pub use crate::daemon::home_role::HomeRoleMethods as _;
pub use crate::daemon::job_queue::JobQueueMethods as _;
pub use crate::daemon::login_env::{CaptureMethods as _, DaemonMethods as _, LoginEnvMethods as _};
pub use crate::daemon::machine_path::DaemonMethods as _;
pub use crate::daemon::settings_registry::DaemonMethods as _;
pub use crate::daemon::websocket::{WsClientMethods as _, WsHubMethods as _};
pub use crate::desktops_files::desktops::DaemonMethods as _;
pub use crate::desktops_files::fs_watch::WatchKeyMethods as _;
pub use crate::desktops_files::tile_documents::{
    TileDocumentWatchMethods as _, WatchedDocumentsMethods as _,
};
pub use crate::documents::block_docs::{
    BlockDocsMethods as _, BlockStateMethods as _, BlockThreadMethods as _, SidecarMethods as _,
};
pub use crate::documents::doc_backing::DocBackingMethods as _;
pub use crate::documents::live_doc::{
    EntryKindMethods as _, EntryMethods as _, ReconcileMethods as _,
};
pub use crate::documents::sync_engine::SyncEngineMethods as _;
pub use crate::garden::body::InlineEditsMethods as _;
pub use crate::garden::dispatches::DispatchesMethods as _;
pub use crate::garden::seeds::GardenSeedsMethods as _;
pub use crate::home::brout::BroutMethods as _;
pub use crate::machines::app_relay::AppRelayMethods as _;
pub use crate::machines::bridge_session::BridgeSessionMethods as _;
pub use crate::machines::bridge_socket::{BridgesMethods as _, OutpostMethods as _};
pub use crate::machines::outpost_terminal::DaemonMethods as _;
pub use crate::machines::outposts::{DialMethods as _, OutpostsMethods as _};
pub use crate::modules::ModulesMethods as _;
pub use crate::modules::module_data::ModuleKeyMethods as _;
pub use crate::monitor::MonitorsMethods as _;
pub use crate::monitor::attention::ledger::KeptMethods as _;
pub use crate::monitor::attention::outposts::OutpostsMethods as _;
pub use crate::monitor::index::{BoundMethods as _, IndexMethods as _};
pub use crate::monitor::presence::ClientPresenceMethods as _;
pub use crate::phones::home_gateway::{HomeGatewayConnsMethods as _, PhoneConnMethods as _};
pub use crate::phones::home_gateway_cards::PhoneCardsMethods as _;
pub use crate::phones::home_gateway_chat::PhoneQueueMethods as _;
pub use crate::phones::home_gateway_terminal::HeldMethods as _;
pub use crate::plugins::PluginsMethods as _;
pub use crate::plugins::registry::{ConnectedMethods as _, RegistryMethods as _};
pub use crate::repositories::github_hosts::GitHubMethods as _;
pub use crate::repositories::worktree_surface::WorktreeCreatorsMethods as _;
pub use crate::sessions::SessionsMethods as _;
pub use crate::sessions::app_server_host::HarnessCronMethods as _;
pub use crate::sessions::harnesses::{DaemonMethods as _, HarnessesMethods as _};
pub use crate::sessions::launch_watch::{LaunchWatchMethods as _, LaunchWatchesMethods as _};
pub use crate::terminals::awaited::DaemonMethods as _;
pub use crate::terminals::pty_size_owner::{SizeClaimsMethods as _, TerminalSizesMethods as _};
pub use crate::terminals::registry::{
    RegistryMethods as _, TerminalHolderMethods as _, TerminalsMethods as _,
};
pub use crate::terminals::support_snapshot::InputTracesMethods as _;
pub use crate::terminals::terminal_stream::TerminalStreamMethods as _;
