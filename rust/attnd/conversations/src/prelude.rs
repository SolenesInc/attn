//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _, crew::CrewInterface as _,
    daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    garden::GardenInterface as _, machines::MachinesInterface as _, monitor::MonitorInterface as _,
    phones::PhonesInterface as _, plugins::PluginsInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::agent_close::DaemonMethods as _;
pub(crate) use crate::agent_close_compact::DaemonMethods as _;
pub(crate) use crate::awaited::DaemonMethods as _;
pub(crate) use crate::commands_session::DaemonMethods as _;
pub(crate) use crate::commands_session_tree::DaemonMethods as _;
pub(crate) use crate::conversation_keep::{ConversationKeyMethods as _, DaemonMethods as _};
pub(crate) use crate::home_reports::DaemonMethods as _;
pub(crate) use crate::reporter::DaemonMethods as _;
pub(crate) use crate::session_ledger::DaemonMethods as _;
pub(crate) use crate::session_reopen::DaemonMethods as _;
pub(crate) use crate::session_reopen::runtime::DaemonMethods as _;
pub(crate) use crate::session_reopen_resolver::DaemonMethods as _;
pub(crate) use crate::session_transcript::DaemonMethods as _;
pub(crate) use crate::supervisor_close_notification::DaemonMethods as _;
