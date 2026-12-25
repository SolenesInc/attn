use std::sync::Arc;

use attn_documents::notebook::instance_root;
use attn_foundation::{config, setting};
use attn_protocol::SetSettingMessage;
use attn_rt::files::{self, Fs};
use attn_rt::golang::{filepath, quote};

use crate::daemon::Daemon;

pub fn expand_notebook_root(configured: &str) -> Result<String, String> {
    if configured.contains('\n') {
        return Err(format!(
            "{} has a line break, which a Notebook folder path cannot hold",
            quote(configured)
        ));
    }
    if let Some(rest) = configured.strip_prefix("~/") {
        let home = config::user_home_dir()
            .ok_or("resolve home directory: $HOME is not defined".to_string())?;
        return Ok(filepath::join(&[&home, rest]));
    }
    Ok(filepath::clean(configured))
}

fn home_notebook_root(fs: &Fs, configured: &str) -> Result<String, String> {
    if configured.is_empty() {
        return instance_root(fs);
    }
    let root = expand_notebook_root(configured)?;
    config::require_within_harness(fs, &setting::NOTEBOOK_ROOT.key, &root)?;
    Ok(root)
}

impl Daemon {
    /// The Notebook folder that the profile chose, or empty.
    pub async fn profile_notebook_root(&self, profile: &str) -> String {
        if profile.is_empty() || !self.enrollment_status().is_home() {
            return String::new();
        }
        let key = &setting::NOTEBOOK_ROOT.key;
        let chosen = self.store.profile_setting(profile, key).await;
        chosen.trim().into()
    }

    /// An outpost gets its folder from the home. None has come yet.
    pub async fn notebook_root(&self, profile: &str) -> Result<String, String> {
        let status = self.enrollment_status();
        if status.is_outpost() {
            let home = match status.home_name.as_str() {
                "" => status.copied_from(),
                name => name,
            };
            return Err(format!(
                "{home} has not sent the Notebook folder for profile {profile} yet"
            ));
        }
        let configured = self.profile_notebook_root(profile).await;
        files::outside(move |fs| home_notebook_root(fs, &configured)).await
    }

    /// The profile whose Notebook a session of an outpost uses.
    pub async fn session_notebook_profile(&self, session: &str) -> Result<String, String> {
        let owner = self.store.session_profile_id(session.trim()).await;
        owner.map_err(|err| err.to_string())
    }

    /// Refuses a Notebook folder that lies inside another profile's or around it. The folders are not compared yet, so it
    /// refuses each.
    pub async fn refuse_nested_notebook_setting(
        &self,
        asked: &SetSettingMessage,
    ) -> Result<(), String> {
        if asked.key != setting::NOTEBOOK_ROOT.key {
            return Ok(());
        }
        Err(format!(
            "{} is not converted: this daemon does not change it",
            asked.key
        ))
    }

    /// Follows the folders that the profiles chose. No folder is watched or sent to an outpost yet.
    pub async fn notebook_folders_changed(self: &Arc<Self>) {}

    /// The state of the copies between machines, and its error. Nothing copies yet.
    pub fn notebook_sync_settings(&self) -> (String, String) {
        ("off".into(), String::new())
    }
}
