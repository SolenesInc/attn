//! The methods that this crate and those below it give to types of other crates.

pub(crate) use crate::interfaces::{
    agents::AgentsInterface as _, conversations::ConversationsInterface as _,
    crew::CrewInterface as _, daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    desktops_files::DesktopsFilesInterface as _, documents::DocumentsInterface as _,
    garden::GardenInterface as _, home::HomeInterface as _, machines::MachinesInterface as _,
    monitor::MonitorInterface as _, phones::PhonesInterface as _, plugins::PluginsInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub use attnd_base::prelude::*;

pub use crate::agents::agent_skills::DaemonMethods as _;
pub use crate::agents::agent_tools::{
    AgentToolMethods as _, OfferedToolsMethods as _, ToolDefinitionMethods as _,
};
pub use crate::agents::attn_stack::DaemonMethods as _;
pub use crate::agents::chat_watch::DaemonMethods as _;
pub use crate::agents::external_mcp::OfferedToolsMethods as _;
pub use crate::agents::inbox_delivery::DaemonMethods as _;
pub use crate::conversations::conversation_keep::DaemonMethods as _;
pub use crate::conversations::home_reports::DaemonMethods as _;
pub use crate::crew::crew_resume::DaemonMethods as _;
pub use crate::daemon::DaemonMethods as _;
pub use crate::daemon::bus::DaemonMethods as _;
pub use crate::daemon::features::FeaturesMethods as _;
pub use crate::daemon::held_work::DaemonMethods as _;
pub use crate::daemon::home_role::DaemonMethods as _;
pub use crate::daemon::profile_action::DaemonMethods as _;
pub use crate::daemon::projections::DaemonMethods as _;
pub use crate::daemon::route::DaemonMethods as _;
pub use crate::daemon::websocket::DaemonMethods as _;
pub use crate::delegation::delegation_operation::DaemonMethods as _;
pub use crate::delegation::delegation_routing::DaemonMethods as _;
pub use crate::desktops_files::fs_watch::DaemonMethods as _;
pub use crate::documents::OpenDocumentsMethods as _;
pub use crate::documents::doc_backing::DocBackingMethods as _;
pub use crate::documents::doc_collab::ActorMethods as _;
pub use crate::documents::live_doc::{ActorMethods as _, EntryMethods as _, LiveDocMethods as _};
pub use crate::documents::live_docs::{
    DaemonMethods as _, LiveDocsMethods as _, RegistryMethods as _,
};
pub use crate::documents::notebook_sync::folder_list::DaemonMethods as _;
pub use crate::garden::notes::DaemonMethods as _;
pub use crate::garden::roles::DaemonMethods as _;
pub use crate::garden::wait_moves::DaemonMethods as _;
pub use crate::home::analytics_records::DaemonMethods as _;
pub use crate::home::home_move::DaemonMethods as _;
pub use crate::machines::DaemonMethods as _;
pub use crate::machines::bridge_socket::DaemonMethods as _;
pub use crate::machines::forward::DaemonMethods as _;
pub use crate::modules::module_copies::DaemonMethods as _;
pub use crate::modules::module_data::{DaemonMethods as _, TreesMethods as _};
pub use crate::phones::home_gateway_chat::DaemonMethods as _;
pub use crate::plugins::driver::DaemonMethods as _;
pub use crate::plugins::harness_models::DaemonMethods as _;
pub use crate::plugins::skill_dirs::DaemonMethods as _;
pub use crate::plugins::worktree::DaemonMethods as _;
pub use crate::repositories::git_operation::RunningGitOperationMethods as _;
pub use crate::repositories::git_source::DaemonMethods as _;
pub use crate::sessions::session_close::DaemonMethods as _;
pub use crate::sessions::session_lifecycle::DaemonMethods as _;
pub use crate::terminals::terminal_commands::DaemonMethods as _;
pub use crate::terminals::ws_pty::DaemonMethods as _;
