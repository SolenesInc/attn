//! Modules: what adds screens, data and programs to attn, one profile at a time.

mod artifact_comments;
mod artifact_page;
mod artifacts;
mod module_commands;
mod module_copies;
mod module_data;
mod module_folders;
mod module_programs;
mod module_screen_reports;
mod module_source;
mod module_surfaces;
mod surface_commands;
mod surface_session;
mod surface_stream;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Weak};
use std::time::SystemTime;

use attn_foundation::setting::{
    BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, SURFACES_ENABLED, Setting,
};
use attn_modules::modules::{Error, Gate, PluginModule, Store};
use attn_rt::Clock;
use attn_rt::files::{self, Fs};

use crate::daemon::{Daemon, Features};
pub use artifacts::{
    ARTIFACT_ADDRESS_START, ARTIFACT_ID_PREFIX, POLICY as ARTIFACT_POLICY, artifact_file,
    artifact_host,
};
pub use module_commands::{ModuleCall, argument_object};
pub use module_data::raw;
pub use module_source::{is_shipped, module_tile_of, parse_module_screen, refused_module};
pub use surface_session::{SurfaceAction, parse_surface_tile_params};

pub struct Modules {
    store: Arc<Store>,
    /// Held from reading a module's data until the clients have been told of the change.
    data: Arc<tokio::sync::Mutex<module_data::Trees>>,
    folders: module_folders::ModuleFolders,
    screen_reports: module_screen_reports::ModuleScreenReports,
    programs: module_programs::Programs,
    surfaces: Arc<surface_session::SessionSurfaces>,
    /// A run that started before it has no daemon that watches it.
    opened_at: SystemTime,
}

impl Modules {
    pub fn new(d: &Weak<Daemon>, data_root: &Path, clock: Clock) -> Modules {
        let store = Store::new(&data_root.join("modules").to_string_lossy());
        let surfaces = needs(d, [&SURFACES_ENABLED]);
        let bots = needs(d, [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED]);
        store.set_built_in_gate("bots", bots);
        store.set_built_in_gate("about", surfaces.clone());
        store.set_built_in_gate("pull-requests", surfaces.clone());
        store.set_plugin_module_gate(surfaces);
        let switching = d.clone();
        store.set_switching(Arc::new(move |fs, profile, to, run| {
            match switching.upgrade() {
                Some(d) => d.switch_module_data(fs, profile, to, run),
                None => {
                    run();
                    Ok(())
                }
            }
        }));
        Modules {
            store: Arc::new(store),
            data: Arc::default(),
            folders: Default::default(),
            screen_reports: Default::default(),
            surfaces: Arc::default(),
            opened_at: clock.now(),
            programs: module_programs::Programs::new(d, clock),
        }
    }

    pub fn set_plugin_modules(&self, provided: BTreeMap<String, PluginModule>) {
        self.store.set_plugin_modules(provided);
    }

    async fn on_disk<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store, &Fs) -> T + Send + 'static,
    ) -> T {
        let store = self.store.clone();
        files::run(move |fs| work(&store, fs)).await
    }

    /// `on_disk` for work that has the module's scripts checked, and so waits for another program. It holds no thread that
    /// the rest of the daemon needs.
    async fn checking<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Store, &Fs) -> T + Send + 'static,
    ) -> T {
        let store = self.store.clone();
        files::outside(move |fs| work(&store, fs)).await
    }
}

/// Refuses with the first of the settings that is off.
fn needs<const N: usize>(d: &Weak<Daemon>, settings: [&'static Setting; N]) -> Gate {
    let d = d.clone();
    Arc::new(move || {
        let Some(d) = d.upgrade() else {
            return Ok(());
        };
        match settings.iter().find(|setting| !d.on(setting)) {
            Some(off) => Err(Error::Other(off.refusal())),
            None => Ok(()),
        }
    })
}

impl Daemon {
    /// Ends the programs of a profile that is gone, and removes its modules with their files.
    pub async fn remove_modules_of_profile(self: &Arc<Self>, profile: &str) {
        let of_profile = |key: &module_data::ModuleKey| key.profile == profile;
        self.modules.folders.forget(of_profile).await;
        self.stop_module_programs(|key| key.profile == profile)
            .await;
        self.drop_profile_module_data(profile).await;
        let of = profile.to_owned();
        let removed = self
            .modules
            .on_disk(move |store, fs| store.remove_profile(fs, &of));
        if let Err(err) = removed.await {
            self.logf(&format!(
                "delete profile {profile}: remove module folder: {err}"
            ));
        }
    }
}

pub fn register(f: &mut Features) {
    artifact_comments::register(f);
    artifacts::register(f);
    module_commands::register(f);
    module_copies::register(f);
    module_data::register(f);
    module_folders::register(f);
    module_programs::register(f);
    module_screen_reports::register(f);
    module_source::register(f);
    surface_commands::register(f);
    surface_session::register(f);
    surface_stream::register(f);
}
