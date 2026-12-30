use attn_rt::bus::Event;
use attn_rt::golang::quote;
use rusqlite::OptionalExtension;

use crate::bus;
use crate::error::{Doing, Result};
use crate::files::Files;
use crate::profiles::load_live_profile;
use crate::sql::Sql;
use crate::store::Store;

/// An empty value takes the setting away.
#[derive(Debug, Clone, Default)]
pub struct ProfileSettingChange {
    pub key: String,
    pub value: String,
}

impl Store {
    /// Empty when it is not set.
    pub(crate) async fn profile_setting(&self, profile_id: &str, key: &str) -> String {
        let params = [profile_id.to_string(), key.to_string()];
        let read = move |files: &Files| {
            let query = "SELECT value FROM profile_settings WHERE profile_id = ? AND key = ?";
            let value: Option<String> = files.home().value(query, params).optional()?;
            Ok(value.unwrap_or_default())
        };
        let doing = format!("read profile setting {} of {profile_id}", quote(key));
        self.0.or_log(doing, self.0.read(read).await)
    }

    pub(crate) async fn set_profile_setting(
        &self,
        profile_id: &str,
        key: &str,
        value: &str,
        facts: Vec<Event>,
    ) -> Result<()> {
        let change = ProfileSettingChange {
            key: key.into(),
            value: value.into(),
        };
        self.set_profile_settings(profile_id, vec![change], facts)
            .await
    }

    /// All of the changes and the facts, or none.
    pub(crate) async fn set_profile_settings(
        &self,
        profile_id: &str,
        changes: Vec<ProfileSettingChange>,
        facts: Vec<Event>,
    ) -> Result<()> {
        let id = profile_id.to_string();
        let set = move |files: &mut Files| {
            let tx = files.begin()?;
            load_live_profile(&tx, &id)?;
            for ProfileSettingChange { key, value } in &changes {
                let set = match value.is_empty() {
                    true => tx.exec(
                        "DELETE FROM profile_settings WHERE profile_id = ? AND key = ?",
                        [&id, key],
                    ),
                    false => tx.exec(
                        "INSERT INTO profile_settings (profile_id, key, value) VALUES (?, ?, ?) ON CONFLICT(profile_id, key) DO UPDATE SET value = excluded.value",
                        [&id, key, value],
                    ),
                };
                set.doing(|| format!("set profile setting {}", quote(key)))?;
            }
            bus::append(&tx, &facts, files.store.clock.wall()).doing(|| "set profile settings")?;
            tx.commit()?;
            Ok(())
        };
        self.0.locked(set).await
    }
}
