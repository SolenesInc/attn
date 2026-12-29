//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::home::HomeInterface as _;
pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, crew::CrewInterface as _, daemon::DaemonInterface as _,
    desktops_files::DesktopsFilesInterface as _, garden::GardenInterface as _,
    machines::MachinesInterface as _, monitor::MonitorInterface as _,
    plugins::PluginsInterface as _, sessions::SessionsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::attn_doc_commands::DaemonMethods as _;
pub(crate) use crate::attndoc_files::DaemonMethods as _;
pub(crate) use crate::attnsync::{AttnsyncMethods as _, SyncEngineMethods as _};
pub(crate) use crate::block_docs::{
    BlockDocsMethods as _, BlockStateMethods as _, DaemonMethods as _,
};
pub(crate) use crate::commands_doc::{AgentEditPolicyMethods as _, DaemonMethods as _};
pub(crate) use crate::commands_journal::DaemonMethods as _;
pub(crate) use crate::doc_backing::{DaemonMethods as _, DocBackingMethods as _};
pub(crate) use crate::doc_collab::DaemonMethods as _;
pub(crate) use crate::doc_conversion::DaemonMethods as _;
pub(crate) use crate::file_comments::DaemonMethods as _;
pub(crate) use crate::live_doc::{ActorMethods as _, LiveDocMethods as _};
pub(crate) use crate::live_doc_commands::DaemonMethods as _;
pub(crate) use crate::live_docs::{DaemonMethods as _, LiveDocsMethods as _};
pub(crate) use crate::notebook::DaemonMethods as _;
pub(crate) use crate::notebook_folders::DaemonMethods as _;
pub(crate) use crate::notebook_sync::changeover::DaemonMethods as _;
pub(crate) use crate::notebook_sync::conflicts::DaemonMethods as _;
pub(crate) use crate::notebook_sync::copies::DaemonMethods as _;
pub(crate) use crate::notebook_sync::folder_list::DaemonMethods as _;
pub(crate) use crate::notebook_sync::moves::DaemonMethods as _;
pub(crate) use crate::notebook_sync::progress::DaemonMethods as _;
pub(crate) use crate::notebook_sync::state::{
    DaemonMethods as _, FolderReportMethods as _, NotebookStateMethods as _,
};
pub(crate) use crate::notebook_sync::streams::DaemonMethods as _;
pub(crate) use crate::notebook_sync::{
    DaemonMethods as _, KnownMethods as _, NotebookSyncMethods as _, RunMethods as _,
};
pub(crate) use crate::refine::{ActorMethods as _, DaemonMethods as _};
pub(crate) use crate::sync_engine::{KnownMethods as _, SyncEngineMethods as _};
