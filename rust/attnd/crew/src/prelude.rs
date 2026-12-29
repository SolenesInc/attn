//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _,
    conversations::ConversationsInterface as _, daemon::DaemonInterface as _,
    delegation::DelegationInterface as _, desktops_files::DesktopsFilesInterface as _,
    documents::DocumentsInterface as _, garden::GardenInterface as _, home::HomeInterface as _,
    monitor::MonitorInterface as _, repositories::RepositoriesInterface as _,
    sessions::SessionsInterface as _, terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::automation_provenance::DaemonMethods as _;
pub(crate) use crate::automation_retention::DaemonMethods as _;
pub(crate) use crate::automation_states::DaemonMethods as _;
pub(crate) use crate::automations::DaemonMethods as _;
pub(crate) use crate::automations_actions::DaemonMethods as _;
pub(crate) use crate::automations_command::DaemonMethods as _;
pub(crate) use crate::automations_definitions::DaemonMethods as _;
pub(crate) use crate::automations_deliver::DaemonMethods as _;
pub(crate) use crate::automations_github::DaemonMethods as _;
pub(crate) use crate::automations_location::DaemonMethods as _;
pub(crate) use crate::automations_member::DaemonMethods as _;
pub(crate) use crate::automations_recover::DaemonMethods as _;
pub(crate) use crate::automations_schedule::DaemonMethods as _;
pub(crate) use crate::automations_seed::DaemonMethods as _;
pub(crate) use crate::automations_session::DaemonMethods as _;
pub(crate) use crate::awaited::DaemonMethods as _;
pub(crate) use crate::background_launch::DaemonMethods as _;
pub(crate) use crate::bot_commands::DaemonMethods as _;
pub(crate) use crate::bot_memory::DaemonMethods as _;
pub(crate) use crate::bot_memory_commands::DaemonMethods as _;
pub(crate) use crate::bot_messages::DaemonMethods as _;
pub(crate) use crate::bot_skill_commands::DaemonMethods as _;
pub(crate) use crate::bot_skills::DaemonMethods as _;
pub(crate) use crate::bot_turns::DaemonMethods as _;
pub(crate) use crate::bots::DaemonMethods as _;
pub(crate) use crate::chief_member::DaemonMethods as _;
pub(crate) use crate::chief_of_staff::DaemonMethods as _;
pub(crate) use crate::crew_apply::DaemonMethods as _;
pub(crate) use crate::crew_close::DaemonMethods as _;
pub(crate) use crate::crew_create::DaemonMethods as _;
pub(crate) use crate::crew_home::DaemonMethods as _;
pub(crate) use crate::crew_jobs::DaemonMethods as _;
pub(crate) use crate::crew_paths::DaemonMethods as _;
pub(crate) use crate::crew_rename::DaemonMethods as _;
pub(crate) use crate::crew_resume::DaemonMethods as _;
pub(crate) use crate::crew_retire::DaemonMethods as _;
pub(crate) use crate::crew_set::DaemonMethods as _;
pub(crate) use crate::crew_start::DaemonMethods as _;
pub(crate) use crate::launch_desktops::DaemonMethods as _;
pub(crate) use crate::members::DaemonMethods as _;
pub(crate) use crate::repos::DaemonMethods as _;
pub(crate) use crate::routine_cards::DaemonMethods as _;
pub(crate) use crate::routine_changes::DaemonMethods as _;
pub(crate) use crate::routine_commands::DaemonMethods as _;
pub(crate) use crate::routine_runs::DaemonMethods as _;
pub(crate) use crate::routines::DaemonMethods as _;
pub(crate) use crate::worker_questions::DaemonMethods as _;
pub(crate) use crate::workers_line::DaemonMethods as _;
pub(crate) use crate::ws_automations::DaemonMethods as _;
