//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, crew::CrewInterface as _, daemon::DaemonInterface as _,
    delegation::DelegationInterface as _, desktops_files::DesktopsFilesInterface as _,
    garden::GardenInterface as _, machines::MachinesInterface as _, modules::ModulesInterface as _,
    monitor::MonitorInterface as _, phones::PhonesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::answering::DaemonMethods as _;
pub(crate) use crate::ask_command_files::DaemonMethods as _;
pub(crate) use crate::ask_command_runs::DaemonMethods as _;
pub(crate) use crate::ask_images::DaemonMethods as _;
pub(crate) use crate::ask_mentions::DaemonMethods as _;
pub(crate) use crate::ask_references::DaemonMethods as _;
pub(crate) use crate::asking::DaemonMethods as _;
pub(crate) use crate::attachments::DaemonMethods as _;
pub(crate) use crate::drafts::DaemonMethods as _;
pub(crate) use crate::projections::DaemonMethods as _;
pub(crate) use crate::quick_captures::DaemonMethods as _;
pub(crate) use crate::reach::DaemonMethods as _;
pub(crate) use crate::reading::DaemonMethods as _;
pub(crate) use crate::seed_asks::DaemonMethods as _;
