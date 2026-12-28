//! The methods that this crate and those below it give to types of other crates.

pub(crate) use attnd_api::interfaces::{
    agents::AgentsInterface as _, asks::AsksInterface as _, daemon::DaemonInterface as _,
    desktops_files::DesktopsFilesInterface as _, garden::GardenInterface as _,
    machines::MachinesInterface as _, phones::PhonesInterface as _, plugins::PluginsInterface as _,
    sessions::SessionsInterface as _,
};
pub(crate) use attnd_api::prelude::*;

pub(crate) use crate::ModulesMethods as _;
pub(crate) use crate::artifact_comments::DaemonMethods as _;
pub(crate) use crate::artifact_page::DaemonMethods as _;
pub(crate) use crate::artifacts::DaemonMethods as _;
pub(crate) use crate::module_commands::{CommandRunMethods as _, DaemonMethods as _};
pub(crate) use crate::module_copies::DaemonMethods as _;
pub(crate) use crate::module_data::DaemonMethods as _;
pub(crate) use crate::module_folders::{DaemonMethods as _, ModuleFoldersMethods as _};
pub(crate) use crate::module_programs::{
    DaemonMethods as _, LocalProcessMethods as _, ProgramKeyMethods as _,
    ProgramProcessMethods as _, ProgramsMethods as _,
};
pub(crate) use crate::module_screen_reports::{
    DaemonMethods as _, ModuleScreenReportsMethods as _,
};
pub(crate) use crate::module_source::DaemonMethods as _;
pub(crate) use crate::module_surfaces::DaemonMethods as _;
pub(crate) use crate::program_channel::KeptMethods as _;
pub(crate) use crate::program_home::{DaemonMethods as _, OutpostProcessMethods as _};
pub(crate) use crate::program_outpost::DaemonMethods as _;
pub(crate) use crate::surface_commands::DaemonMethods as _;
pub(crate) use crate::surface_session::{DaemonMethods as _, SessionSurfacesMethods as _};
pub(crate) use crate::surface_stream::{
    CallOutcomeMethods as _, DaemonMethods as _, SurfaceStreamMethods as _,
};
