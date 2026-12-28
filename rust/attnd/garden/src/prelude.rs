//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _,
    conversations::ConversationsInterface as _, crew::CrewInterface as _,
    daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    desktops_files::DesktopsFilesInterface as _, documents::DocumentsInterface as _,
    machines::MachinesInterface as _, monitor::MonitorInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::app::DaemonMethods as _;
pub(crate) use crate::authorization::DaemonMethods as _;
pub(crate) use crate::bed_commands::DaemonMethods as _;
pub(crate) use crate::beds::DaemonMethods as _;
pub(crate) use crate::body::DaemonMethods as _;
pub(crate) use crate::check_moves::DaemonMethods as _;
pub(crate) use crate::checks::{DaemonMethods as _, GardenReadMethods as _};
pub(crate) use crate::chief::DaemonMethods as _;
pub(crate) use crate::commands::DaemonMethods as _;
pub(crate) use crate::continuations::DaemonMethods as _;
pub(crate) use crate::dispatches::DaemonMethods as _;
pub(crate) use crate::edit_commands::DaemonMethods as _;
pub(crate) use crate::error::ErrorMethods as _;
pub(crate) use crate::evidence::DaemonMethods as _;
pub(crate) use crate::executions::DaemonMethods as _;
pub(crate) use crate::file_transfers::{ReceiptMethods as _, TransferMethods as _};
pub(crate) use crate::harvest_when::DaemonMethods as _;
pub(crate) use crate::links::DaemonMethods as _;
pub(crate) use crate::listing::DaemonMethods as _;
pub(crate) use crate::log::DaemonMethods as _;
pub(crate) use crate::notes::DaemonMethods as _;
pub(crate) use crate::paging::{DaemonMethods as _, GardenReadMethods as _};
pub(crate) use crate::parties::{DaemonMethods as _, PartiesMethods as _};
pub(crate) use crate::places::{DaemonMethods as _, PlaceMethods as _};
pub(crate) use crate::planting::DaemonMethods as _;
pub(crate) use crate::push::DaemonMethods as _;
pub(crate) use crate::read::{DaemonMethods as _, GardenReadMethods as _};
pub(crate) use crate::results::DaemonMethods as _;
pub(crate) use crate::resume::DaemonMethods as _;
pub(crate) use crate::roles::DaemonMethods as _;
pub(crate) use crate::scope::DaemonMethods as _;
pub(crate) use crate::search::DaemonMethods as _;
pub(crate) use crate::seed_files::DaemonMethods as _;
pub(crate) use crate::seeds::{
    DaemonMethods as _, GardenBedsMethods as _, GardenSeedsMethods as _,
};
pub(crate) use crate::serving::DaemonMethods as _;
pub(crate) use crate::standing::DaemonMethods as _;
pub(crate) use crate::transitions::{DaemonMethods as _, SeedMovedMethods as _};
pub(crate) use crate::wait_moves::DaemonMethods as _;
pub(crate) use crate::waits::DaemonMethods as _;
pub(crate) use crate::watching::DaemonMethods as _;
pub(crate) use crate::who::DaemonMethods as _;
