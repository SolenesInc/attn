use std::sync::Arc;

use attn_modules::modules;
use attn_modules::modules::{Manifest, Tree};
use attn_rt::files;
use attn_rt::files::Fs;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::modules::module_data::{ModuleKey, Trees};

#[methods]
impl Trees {
    pub fn tree(
        &mut self,
        d: &Daemon,
        fs: &Fs,
        profile: &str,
        manifest: &Manifest,
    ) -> Result<&mut Tree, modules::Error> {
        let key = ModuleKey::new(profile, &manifest.name);
        if !self.0.contains_key(&key) {
            let tree = d.modules.store.load_saved(fs, profile, manifest)?;
            self.0.insert(key.clone(), tree);
        }
        Ok(self.0.entry(key).or_default())
    }
}

#[methods]
impl Daemon {
    /// Runs to its end once it has the data, also when the caller leaves.
    pub async fn with_module_data<T: Send + 'static>(
        self: &Arc<Self>,
        work: impl FnOnce(&Arc<Daemon>, &Fs, &mut Trees) -> T + Send + 'static,
    ) -> T {
        let mut trees = self.modules.data.clone().lock_owned().await;
        let d = self.clone();
        files::run(move |fs| work(&d, fs, &mut trees)).await
    }
}
