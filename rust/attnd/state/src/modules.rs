pub mod module_commands;
pub mod module_data;
pub mod module_folders;
pub mod module_programs;
pub mod module_screen_reports;
pub mod surface_session;
pub mod surface_stream;

use std::sync::Arc;
use std::time::SystemTime;

use attn_modules::modules::Store;

pub struct Modules {
    pub store: Arc<Store>,
    /// Held from reading a module's data until the clients have been told of the change.
    pub data: Arc<tokio::sync::Mutex<module_data::Trees>>,
    pub folders: module_folders::ModuleFolders,
    pub screen_reports: module_screen_reports::ModuleScreenReports,
    pub programs: module_programs::Programs,
    pub surfaces: Arc<surface_session::SessionSurfaces>,
    /// A run that started before it has no daemon that watches it.
    pub opened_at: SystemTime,
}
