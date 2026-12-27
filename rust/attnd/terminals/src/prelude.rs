//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, crew::CrewInterface as _, daemon::DaemonInterface as _,
    home::HomeInterface as _, machines::MachinesInterface as _, monitor::MonitorInterface as _,
    phones::PhonesInterface as _, repositories::RepositoriesInterface as _,
    sessions::SessionsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::awaited::DaemonMethods as _;
pub(crate) use crate::held_terminals::DaemonMethods as _;
pub(crate) use crate::live_terminals::DaemonMethods as _;
pub(crate) use crate::pty_size_owner::TerminalSizesMethods as _;
pub(crate) use crate::registry::TerminalsMethods as _;
pub(crate) use crate::support_snapshot::DaemonMethods as _;
pub(crate) use crate::terminal_build::DaemonMethods as _;
pub(crate) use crate::terminal_commands::{DaemonMethods as _, TypedCommandMethods as _};
pub(crate) use crate::terminal_end::DaemonMethods as _;
pub(crate) use crate::terminal_identity::DaemonMethods as _;
pub(crate) use crate::terminal_machine::DaemonMethods as _;
pub(crate) use crate::terminal_start::DaemonMethods as _;
pub(crate) use crate::terminal_stream::DaemonMethods as _;
pub(crate) use crate::terminal_titles::DaemonMethods as _;
pub(crate) use crate::ws_pty::DaemonMethods as _;
