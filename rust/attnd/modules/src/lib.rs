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
mod prelude;
mod program_channel;
mod program_home;
mod program_outpost;
mod surface_commands;
mod surface_session;
mod surface_stream;

use std::path::Path;
use std::sync::{Arc, Weak};

use attn_foundation::setting::{
    BOARD_ENABLED, BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, Setting,
};
use attn_modules::modules::{ApiRange, Error, Gate, Store};
use attn_rt::files::Fs;
use attn_rt::{Clock, files};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::modules::Modules;

#[methods]
impl Modules {
    pub fn new(d: &Weak<Daemon>, data_root: &Path, clock: Clock) -> Modules {
        let supported_api = ApiRange::new(
            attn_protocol::MODULE_API_OLDEST,
            attn_protocol::MODULE_API_NEWEST,
        );
        let store =
            Store::with_supported_api(&data_root.join("modules").to_string_lossy(), supported_api);
        let bots = needs(d, [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED]);
        store.set_built_in_gate("bots", bots);
        store.set_built_in_gate("draw", needs(d, [&BOARD_ENABLED, &MODULES_ENABLED]));
        let home = d.clone();
        store.set_before_run(Arc::new(move |fs, profile, to| {
            let home = home.upgrade();
            home.map_or(Ok(()), |d| d.save_newly_saved_data(fs, profile, to))
        }));
        Modules {
            store: Arc::new(store),
            data: Arc::default(),
            folders: Default::default(),
            screen_reports: Default::default(),
            surfaces: Arc::default(),
            opened_at: clock.now(),
            programs: attnd_state::modules::module_programs::Programs::new(d, clock),
        }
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

#[methods]
impl Daemon {
    /// Ends the programs of a profile that is gone, and removes its modules with their files.
    pub async fn remove_modules_of_profile(self: &Arc<Self>, profile: &str) {
        let of_profile =
            |key: &attnd_state::modules::module_data::ModuleKey| key.profile == profile;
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
    program_outpost::register(f);
    surface_commands::register(f);
    surface_session::register(f);
    surface_stream::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::modules::ModulesInterfaceTable =
    attnd_api::provide_modules!();
