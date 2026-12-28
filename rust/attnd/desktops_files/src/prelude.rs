//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _, crew::CrewInterface as _,
    daemon::DaemonInterface as _, delegation::DelegationInterface as _,
    documents::DocumentsInterface as _, garden::GardenInterface as _,
    machines::MachinesInterface as _, modules::ModulesInterface as _,
    monitor::MonitorInterface as _, phones::PhonesInterface as _,
    repositories::RepositoriesInterface as _, sessions::SessionsInterface as _,
    terminals::TerminalsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::agent_tiles::DaemonMethods as _;
pub(crate) use crate::browser::DaemonMethods as _;
pub(crate) use crate::caller_paths::DaemonMethods as _;
pub(crate) use crate::code_nav::{
    CodeNavigationMethods as _, DaemonMethods as _, OutsideFilesMethods as _,
};
pub(crate) use crate::desktop_tile_content::DaemonMethods as _;
pub(crate) use crate::desktop_tiles::DaemonMethods as _;
pub(crate) use crate::desktops::DaemonMethods as _;
pub(crate) use crate::file_bring::DaemonMethods as _;
pub(crate) use crate::file_copies::{DaemonMethods as _, LinkedFileMethods as _};
pub(crate) use crate::file_openers::DaemonMethods as _;
pub(crate) use crate::files::DaemonMethods as _;
pub(crate) use crate::fs::DaemonMethods as _;
pub(crate) use crate::fs_watch::DaemonMethods as _;
pub(crate) use crate::home_gateway_notebook::DaemonMethods as _;
pub(crate) use crate::home_gateway_session_files::DaemonMethods as _;
pub(crate) use crate::notebooks_of_others::DaemonMethods as _;
pub(crate) use crate::review::DaemonMethods as _;
pub(crate) use crate::tile_commands::{DaemonMethods as _, PlacedTileMethods as _};
pub(crate) use crate::tile_documents::{DaemonMethods as _, TileDocumentWatchMethods as _};
pub(crate) use crate::tile_kinds::DaemonMethods as _;
pub(crate) use crate::tile_requests::DaemonMethods as _;
pub(crate) use crate::tile_subjects::DaemonMethods as _;
pub(crate) use crate::tile_waits::DaemonMethods as _;
pub(crate) use crate::tilecontent::DaemonMethods as _;
