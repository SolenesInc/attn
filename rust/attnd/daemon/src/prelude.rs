//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _,
    conversations::ConversationsInterface as _, crew::CrewInterface as _,
    delegation::DelegationInterface as _, desktops_files::DesktopsFilesInterface as _,
    documents::DocumentsInterface as _, garden::GardenInterface as _, home::HomeInterface as _,
    machines::MachinesInterface as _, modules::ModulesInterface as _,
    monitor::MonitorInterface as _, phones::PhonesInterface as _, plugins::PluginsInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::DaemonMethods as _;
pub(crate) use crate::awaited::DaemonMethods as _;
pub(crate) use crate::backup::DaemonMethods as _;
pub(crate) use crate::bus::DaemonMethods as _;
pub(crate) use crate::command_scope::DaemonMethods as _;
pub(crate) use crate::commands::DaemonMethods as _;
pub(crate) use crate::enrollment::DaemonMethods as _;
pub(crate) use crate::features::{FeaturesMethods as _, JobKindMethods as _};
pub(crate) use crate::home_role::DaemonMethods as _;
pub(crate) use crate::legacy_task_import::DaemonMethods as _;
pub(crate) use crate::login_env::DaemonMethods as _;
pub(crate) use crate::machine_names::DaemonMethods as _;
pub(crate) use crate::machine_path::DaemonMethods as _;
pub(crate) use crate::machine_setting_keys::DaemonMethods as _;
pub(crate) use crate::profile_action::DaemonMethods as _;
pub(crate) use crate::projections::DaemonMethods as _;
pub(crate) use crate::pty_exit::DaemonMethods as _;
pub(crate) use crate::pty_settings::DaemonMethods as _;
pub(crate) use crate::recovery::{DaemonMethods as _, RecoveryMethods as _};
pub(crate) use crate::route::DaemonMethods as _;
pub(crate) use crate::run_command::DaemonMethods as _;
pub(crate) use crate::settings_list::DaemonMethods as _;
pub(crate) use crate::settings_registry::DaemonMethods as _;
pub(crate) use crate::steps::DaemonMethods as _;
pub(crate) use crate::warnings::DaemonMethods as _;
pub(crate) use crate::websocket::{
    DaemonMethods as _, StagesMethods as _, WsClientMethods as _, WsHubMethods as _,
};
pub(crate) use crate::ws_hello::DaemonMethods as _;
pub(crate) use crate::ws_settings::DaemonMethods as _;
