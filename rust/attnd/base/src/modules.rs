pub mod artifact_comments;
pub mod artifacts;
pub mod module_commands;
pub mod module_copies;
pub mod module_data;
pub mod module_source;
pub mod surface_session;

use std::collections::BTreeMap;

use attn_modules::modules::PluginModule;

use attnd_macros::methods;
use attnd_state::modules::Modules;

#[methods]
impl Modules {
    pub fn set_plugin_modules(&self, provided: BTreeMap<String, PluginModule>) {
        self.store.set_plugin_modules(provided);
    }
}
