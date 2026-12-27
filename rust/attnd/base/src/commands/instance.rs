pub mod app;

use attn_documents::notebook;
use attn_foundation::config;
use attn_network::desktopentry;

use crate::commands::disk;

/// Where everything of one instance is.
pub struct Instance {
    /// Empty for the default instance.
    pub name: String,
    pub label: String,
    pub data_dir: String,
    pub socket: String,
    pub ws_port: String,
    pub bundle_id: String,
    pub app_name: String,
    pub app_path: String,
    pub app_executable: String,
    pub app_local_data: String,
    pub app_lock: String,
    pub deep_link_scheme: String,
    /// Only Linux has one.
    pub desktop_entry: Option<String>,
    pub mock_github_port: String,
    /// The default instance's is the user's own, and nothing here may name it.
    pub notebook: Option<String>,
}

impl Instance {
    pub fn named(name: &str) -> Instance {
        let app_name = config::app_name_for_instance(name);
        let notebook_home = config::user_home_dir().filter(|_| !name.is_empty());
        Instance {
            name: name.into(),
            label: if name.is_empty() { "default" } else { name }.into(),
            data_dir: config::data_dir_for_instance(name),
            socket: config::socket_path_for_instance(name),
            ws_port: disk(|fs| config::ws_port_for_instance(fs, name)),
            bundle_id: config::bundle_identifier_for_instance(name),
            app_path: config::app_path_for_instance(name),
            app_executable: disk(|fs| config::app_executable_for_instance(fs, name)),
            app_local_data: config::app_local_data_dir_for_instance(name),
            app_lock: config::app_lock_path_for_instance(name),
            deep_link_scheme: config::deep_link_scheme_for_instance(name),
            desktop_entry: cfg!(target_os = "linux").then(|| desktopentry::path(&app_name)),
            mock_github_port: config::mock_github_port_for_instance(name),
            notebook: notebook_home.map(|home| notebook::default_root(&home, name)),
            app_name,
        }
    }
}

pub fn exists(path: &str) -> bool {
    disk(|fs| fs.metadata(path).is_ok())
}
