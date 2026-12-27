//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, conversations::ConversationsInterface as _,
    daemon::DaemonInterface as _, desktops_files::DesktopsFilesInterface as _,
    modules::ModulesInterface as _, monitor::MonitorInterface as _, phones::PhonesInterface as _,
    sessions::SessionsInterface as _, terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::connection::DaemonMethods as _;
pub(crate) use crate::declarative::DaemonMethods as _;
pub(crate) use crate::driver::DaemonMethods as _;
pub(crate) use crate::harness_catalog::DaemonMethods as _;
pub(crate) use crate::harness_models::DaemonMethods as _;
pub(crate) use crate::registry::RegistryMethods as _;
pub(crate) use crate::runtime::DaemonMethods as _;
pub(crate) use crate::worktree::DaemonMethods as _;
pub(crate) use crate::ws_plugins::DaemonMethods as _;
pub(crate) use crate::{DaemonMethods as _, PluginsMethods as _};
