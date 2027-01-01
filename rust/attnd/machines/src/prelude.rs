//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, daemon::DaemonInterface as _,
    delegation::DelegationInterface as _, desktops_files::DesktopsFilesInterface as _,
    documents::DocumentsInterface as _, garden::GardenInterface as _, home::HomeInterface as _,
    modules::ModulesInterface as _, monitor::MonitorInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::DaemonMethods as _;
pub(crate) use crate::agent_limits::DaemonMethods as _;
pub(crate) use crate::agent_memory_hits::DaemonMethods as _;
pub(crate) use crate::app_relay::DaemonMethods as _;
pub(crate) use crate::awaited::DaemonMethods as _;
pub(crate) use crate::bridge_session::BridgeSessionMethods as _;
pub(crate) use crate::bridge_socket::{
    DaemonMethods as _, HomeDialMethods as _, OutpostMethods as _,
};
pub(crate) use crate::forward::DaemonMethods as _;
pub(crate) use crate::machine_load::{DaemonMethods as _, LoadMethods as _};
pub(crate) use crate::machine_processes::DaemonMethods as _;
pub(crate) use crate::outpost_connect_terminal::DaemonMethods as _;
pub(crate) use crate::outpost_copy::DaemonMethods as _;
pub(crate) use crate::outpost_recovery::DaemonMethods as _;
pub(crate) use crate::outpost_update::DaemonMethods as _;
pub(crate) use crate::outpost_views::DaemonMethods as _;
pub(crate) use crate::outposts::dialing::DaemonMethods as _;
pub(crate) use crate::outposts::{
    ArrivalMethods as _, ArrivalsMethods as _, DialMethods as _, OutpostsMethods as _,
    PushMethods as _,
};
pub(crate) use crate::reverse_bridge::DaemonMethods as _;
pub(crate) use crate::session_memory_limit::DaemonMethods as _;
pub(crate) use crate::ws_outposts::DaemonMethods as _;
