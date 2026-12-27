//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, conversations::ConversationsInterface as _,
    crew::CrewInterface as _, daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    documents::DocumentsInterface as _, garden::GardenInterface as _,
    machines::MachinesInterface as _, monitor::MonitorInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::analytics::DaemonMethods as _;
pub(crate) use crate::analytics_bot_chat::DaemonMethods as _;
pub(crate) use crate::analytics_mirror::DaemonMethods as _;
pub(crate) use crate::analytics_records::DaemonMethods as _;
pub(crate) use crate::analytics_runs::DaemonMethods as _;
pub(crate) use crate::analytics_samples::DaemonMethods as _;
pub(crate) use crate::analytics_ship::{DaemonMethods as _, UploadMethods as _};
pub(crate) use crate::brout::{BroutMethods as _, DaemonMethods as _};
pub(crate) use crate::brout_manage::DaemonMethods as _;
pub(crate) use crate::command_usage::DaemonMethods as _;
pub(crate) use crate::home_fix::DaemonMethods as _;
pub(crate) use crate::home_move::archive::DaemonMethods as _;
pub(crate) use crate::home_move::checks::DaemonMethods as _;
pub(crate) use crate::home_move::start::DaemonMethods as _;
pub(crate) use crate::home_move::target::DaemonMethods as _;
pub(crate) use crate::home_move::{DaemonMethods as _, HomeMovesMethods as _};
pub(crate) use crate::home_move_unit::DaemonMethods as _;
pub(crate) use crate::home_move_wrap_up::DaemonMethods as _;
pub(crate) use crate::home_paths::DaemonMethods as _;
pub(crate) use crate::home_update::DaemonMethods as _;
pub(crate) use crate::move_check_terminals::DaemonMethods as _;
pub(crate) use crate::notice_runs::DaemonMethods as _;
pub(crate) use crate::notifications::DaemonMethods as _;
pub(crate) use crate::update_outposts::DaemonMethods as _;
pub(crate) use crate::update_run::DaemonMethods as _;
pub(crate) use crate::update_status::DaemonMethods as _;
pub(crate) use crate::vents::DaemonMethods as _;
pub(crate) use crate::ws_tasks::DaemonMethods as _;
