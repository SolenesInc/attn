//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, conversations::ConversationsInterface as _,
    crew::CrewInterface as _, daemon::DaemonInterface as _, garden::GardenInterface as _,
    machines::MachinesInterface as _, monitor::MonitorInterface as _,
    plugins::PluginsInterface as _, repositories::RepositoriesInterface as _,
    sessions::SessionsInterface as _, terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::commands_delegate_roles::DaemonMethods as _;
pub(crate) use crate::delegate::DaemonMethods as _;
pub(crate) use crate::delegate_request::DaemonMethods as _;
pub(crate) use crate::delegate_seed::DaemonMethods as _;
pub(crate) use crate::delegated_launch::DaemonMethods as _;
pub(crate) use crate::delegation_chain::DaemonMethods as _;
pub(crate) use crate::delegation_operation::DaemonMethods as _;
pub(crate) use crate::delegation_preferences::DaemonMethods as _;
pub(crate) use crate::delegation_routing::DaemonMethods as _;
pub(crate) use crate::seed_handover::DaemonMethods as _;
