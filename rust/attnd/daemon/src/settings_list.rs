//! What the settings are, for a caller that reads them.

use std::collections::BTreeMap;

use attn_foundation::command::{Refusal, as_refusal};
use attn_foundation::protocol::RefusedError;
use attn_foundation::setting;
use attn_foundation::setting::{Class, Kind, NOTEBOOK_ROOT_EFFECTIVE, Scope, Setting};
use attn_garden::profiles::Profile;
use attn_protocol::go_values::REFUSAL_WRONG_STATE;
use attn_protocol::{GetSettingsMessage, ProfileRef, SettingEntry, SettingsListResult};
use attn_rt::golang::quote;
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_base::daemon::settings_registry::lookup_setting;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// What the caller of the settings sees: the values, its profile, and why it has none.
pub struct Seen {
    values: BTreeMap<String, String>,
    profile: Profile,
    unresolved: Option<PartError>,
}

#[methods]
impl Daemon {
    pub fn setting_entry(&self, spec: &Setting, key: &str, value: String) -> SettingEntry {
        let family = key.contains('<');
        let away = || !self.enrollment_status().is_home();
        let scope = match spec.scope {
            Scope::PerProfile => attn_protocol::SettingScope::Profile,
            Scope::AllProfiles => attn_protocol::SettingScope::Daemon,
        };
        SettingEntry {
            key: key.into(),
            scope,
            description: spec.description.into(),
            value: (!family).then_some(value),
            family: family.then_some(true),
            read_only: (spec.read_only() || !spec.set_by.is_empty()).then_some(true),
            set_at_home: (!spec.read_only() && spec.class == Class::Home && away()).then_some(true),
            ..SettingEntry::default()
        }
    }

    /// `computed` holds what the read-only settings say.
    pub async fn setting_value(
        &self,
        spec: &Setting,
        key: &str,
        computed: Option<&BTreeMap<String, String>>,
        profile: &str,
    ) -> String {
        if spec.read_only() {
            let said = computed.and_then(|computed| computed.get(key));
            return said.cloned().unwrap_or_default();
        }
        if spec.scope == Scope::PerProfile {
            return self.store.for_profile(profile).setting(key).await;
        }
        let concrete = Setting {
            key: self.stored_setting_key(key).into(),
            ..spec.clone()
        };
        let value = self.setting(&concrete);
        if spec.kind == Kind::Bool && !value.trim().is_empty() {
            return setting::parse_bool(&value).to_string();
        }
        value
    }

    pub async fn settings_profile(
        &self,
        session: Option<&str>,
        requested: &ProfileRef,
    ) -> Result<Profile, PartError> {
        let session = session.unwrap_or_default();
        let resolved = self.resolve_garden_profile(session, requested, "").await;
        resolved.map_err(|err| {
            let err = PartError::from(err);
            if requested.as_str().trim().is_empty() {
                return err;
            }
            let refused = as_refusal(&*err);
            let message = format!(
                "settings --profile {}: {}",
                quote(requested.as_str()),
                refused.message
            );
            Refusal { message, ..refused }.into()
        })
    }

    fn saved_at_home(&self, spec: &Setting) -> bool {
        spec.scope == Scope::PerProfile
            && !spec.read_only()
            && self.enrollment_status().is_outpost()
    }

    async fn settings_seen(&self, asked: &GetSettingsMessage) -> Seen {
        let status = self.enrollment_status();
        let session = asked
            .source_session_id
            .as_ref()
            .map(attn_protocol::SessionID::as_str);
        let (mut profile, mut unresolved) = (Profile::default(), None);
        if status.is_home() {
            let requested = profile_asked(&asked.profile_id);
            match self.settings_profile(session, requested).await {
                Ok(resolved) => profile = resolved,
                Err(err) => unresolved = Some(err),
            }
        }
        let notebook_profile = match session {
            Some(session) if status.is_outpost() => {
                let owner = self.session_notebook_profile(session).await;
                owner.unwrap_or_default()
            }
            _ => profile.id.clone(),
        };
        Seen {
            values: self.settings_snapshot(notebook_profile.as_str()).await,
            profile,
            unresolved,
        }
    }

    pub async fn settings_entry(
        &self,
        asked: &GetSettingsMessage,
        key: &str,
    ) -> Result<SettingEntry, PartError> {
        let spec = lookup_setting(key).filter(|_| !key.contains('<'));
        let spec = spec.ok_or_else(|| format!("unknown setting: {key}"))?;
        let seen = self.settings_seen(asked).await;
        if let Some(unresolved) = seen.unresolved
            && spec.scope == Scope::PerProfile
        {
            return Err(unresolved);
        }
        if self.saved_at_home(spec) {
            return Err(RefusedError::new(REFUSAL_WRONG_STATE, format!("{key} is saved at the home for each profile; read it there with {{attn settings get {key}}}, or read {NOTEBOOK_ROOT_EFFECTIVE} for this machine's copy")).into());
        }
        let value = self
            .setting_value(spec, key, Some(&seen.values), seen.profile.id.as_str())
            .await;
        Ok(self.setting_entry(spec, key, value))
    }

    /// Those that nobody can set are left out unless all are asked for.
    pub async fn settings_list(
        &self,
        asked: &GetSettingsMessage,
        all: bool,
    ) -> Result<SettingsListResult, PartError> {
        let Seen {
            values,
            profile,
            unresolved,
        } = self.settings_seen(asked).await;
        let mut entries = Vec::new();
        for spec in setting::all() {
            let without_profile = spec.scope == Scope::PerProfile && unresolved.is_some();
            if spec.read_only() && !all || without_profile || self.saved_at_home(spec) {
                continue;
            }
            let of_family = values.keys().filter(|key| {
                spec.is_family()
                    && **key != spec.key
                    && lookup_setting(key).is_some_and(|named| named.key == spec.key)
            });
            for key in std::iter::once(&*spec.key).chain(of_family.map(String::as_str)) {
                let value = self
                    .setting_value(spec, key, Some(&values), profile.id.as_str())
                    .await;
                entries.push(self.setting_entry(spec, key, value));
            }
        }
        entries.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(SettingsListResult {
            entries,
            profile: (!profile.id.is_empty()).then_some(profile.name),
            profile_unresolved: unresolved.map(|err| err.to_string()),
        })
    }
}
