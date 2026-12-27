//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _,
    conversations::ConversationsInterface as _, crew::CrewInterface as _,
    daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    desktops_files::DesktopsFilesInterface as _, documents::DocumentsInterface as _,
    garden::GardenInterface as _, home::HomeInterface as _, machines::MachinesInterface as _,
    phones::PhonesInterface as _, plugins::PluginsInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::activity::{ActivityRunsMethods as _, DaemonMethods as _};
pub(crate) use crate::activity_settings::ActivityIntervalsMethods as _;
pub(crate) use crate::attention::DaemonMethods as _;
pub(crate) use crate::attention::actions::DaemonMethods as _;
pub(crate) use crate::attention::checkpoints::DaemonMethods as _;
pub(crate) use crate::attention::decider::DaemonMethods as _;
pub(crate) use crate::attention::facts::DaemonMethods as _;
pub(crate) use crate::attention::finished::DaemonMethods as _;
pub(crate) use crate::attention::ledger::{JudgedMethods as _, KeptMethods as _};
pub(crate) use crate::attention::outposts::DaemonMethods as _;
pub(crate) use crate::calls::DaemonMethods as _;
pub(crate) use crate::catch_up::DaemonMethods as _;
pub(crate) use crate::conversation::DaemonMethods as _;
pub(crate) use crate::headless::{DaemonMethods as _, HeadlessCallMethods as _};
pub(crate) use crate::home::DaemonMethods as _;
pub(crate) use crate::index::{BoundMethods as _, DaemonMethods as _, IndexMethods as _};
pub(crate) use crate::leaves::DaemonMethods as _;
pub(crate) use crate::model_calls::DaemonMethods as _;
pub(crate) use crate::model_calls::sender::DaemonMethods as _;
pub(crate) use crate::model_calls::spare::{DaemonMethods as _, ReadySpareMethods as _};
pub(crate) use crate::pending_replay::DaemonMethods as _;
pub(crate) use crate::policy::DaemonMethods as _;
pub(crate) use crate::presence::DaemonMethods as _;
pub(crate) use crate::reactions::DaemonMethods as _;
pub(crate) use crate::saver::DaemonMethods as _;
pub(crate) use crate::starts::DaemonMethods as _;
pub(crate) use crate::title::DaemonMethods as _;
pub(crate) use crate::trace::DaemonMethods as _;
pub(crate) use crate::{DaemonMethods as _, MonitorsMethods as _};
