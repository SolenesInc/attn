use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::{config, delegationprefs};
use attn_protocol::{
    DelegationPreferences, DelegationPreferencesGetMessage, DelegationPreferencesResultMessage,
    DelegationPreferencesRevision as WireRevision, DelegationPreferencesSaveMessage,
    DelegationRole,
};
use attn_rt::files;
use attn_rt::golang::{quote, rfc3339};
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone};
use attn_store::{DelegationPreferencesNote, DelegationPreferencesRevision, Kind, StoreError};
use attn_transcript::attnskill;
use attn_transcript::prompts::{delegation_role_templates, expand_delegation_roles};
use serde_json::{Map, Value, json};

use crate::daemon::facts::DELEGATION_PREFERENCES_CHANGED;
use crate::daemon::{Daemon, Features};

const PREFERENCES_CHANGED: &str = "delegation_preferences_changed";
const ORIGIN_SETTINGS: &str = "settings";
const ORIGIN_CLI: &str = "cli";

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.app(
        Daemon::answer_delegation_preferences_get,
        Holds,
        everyone("delegation preferences are home-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    c.app(
        Daemon::answer_delegation_preferences_save,
        Holds,
        everyone("delegation preferences are home-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.snapshot_for_all(PREFERENCES_CHANGED, revision_of);
    f.projections
        .on([DELEGATION_PREFERENCES_CHANGED], |d, _| async move {
            d.project_snapshot(PREFERENCES_CHANGED).await
        });
}

async fn revision_of(d: Arc<Daemon>) -> Result<Map<String, Value>, String> {
    let live = d.store.delegation_preferences().await;
    let live = live.map_err(|err| format!("delegation preferences snapshot: {err}"))?;
    Ok(Map::from_iter([("revision".into(), json!(live.revision))]))
}

pub fn cli_note(message: &str) -> DelegationPreferencesNote {
    DelegationPreferencesNote {
        origin: ORIGIN_CLI.into(),
        message: message.trim().into(),
    }
}

pub fn wire_revision(revision: DelegationPreferencesRevision) -> WireRevision {
    let given = |text: String| Some(text).filter(|text| !text.is_empty());
    WireRevision {
        changes: match &revision.previous {
            Some(previous) => delegationprefs::changes(previous, &revision.config),
            None => vec!["history starts here".into()],
        },
        preferences: revision.config,
        restores: revision.restores,
        origin: given(revision.note.origin),
        message: given(revision.note.message),
        created_at: revision.created_at.map(rfc3339),
    }
}

/// The roles as the app shows them: with attn's own words for each built-in one, and the templates to add.
fn show(result: &mut DelegationPreferencesResultMessage, live: DelegationPreferences) {
    let templates = delegation_role_templates();
    let mut expanded: Vec<DelegationRole> = expand_delegation_roles(&live.roles);
    expanded.extend(expand_delegation_roles(&templates));
    result.success = true;
    result.preferences = Some(live);
    result.expanded_roles = Some(expanded);
    result.templates = Some(templates);
}

impl Daemon {
    async fn answer_delegation_preferences_get(
        self: Arc<Self>,
        from: From<Self>,
        m: DelegationPreferencesGetMessage,
    ) {
        let mut result = DelegationPreferencesResultMessage::new();
        if m.request_id.trim().is_empty() {
            result.error = Some("missing request id".into());
        } else {
            match self.store.delegation_preferences().await {
                Ok(live) => show(&mut result, live),
                Err(err) => result.error = Some(err.to_string()),
            }
        }
        result.request_id = m.request_id;
        self.send_to_client(&from.client, &result);
    }

    async fn answer_delegation_preferences_save(
        self: Arc<Self>,
        from: From<Self>,
        m: DelegationPreferencesSaveMessage,
    ) {
        let mut result = DelegationPreferencesResultMessage::new();
        if m.request_id.trim().is_empty() {
            result.error = Some("missing request id".into());
        } else {
            let install = m.install_workflow_skill.unwrap_or_default();
            let note = DelegationPreferencesNote {
                origin: ORIGIN_SETTINGS.into(),
                message: String::new(),
            };
            let (installed, saved) = match self.store.delegation_preferences().await {
                Ok(current) => {
                    self.commit_delegation_preferences(&current, m.preferences, note, install)
                        .await
                }
                Err(err) => (Vec::new(), Err(err)),
            };
            result.workflow_skill_paths = Some(installed).filter(|paths| !paths.is_empty());
            match saved {
                Ok(saved) => show(&mut result, saved.config),
                Err(err) => result.error = Some(err.to_string()),
            }
        }
        result.request_id = m.request_id;
        self.send_to_client(&from.client, &result);
    }

    /// Saves the table, after installing the workflow skill when that is asked for. The first answer is where the skill was
    /// installed, also when the rest failed.
    pub async fn commit_delegation_preferences(
        &self,
        current: &DelegationPreferences,
        next: DelegationPreferences,
        note: DelegationPreferencesNote,
        install: bool,
    ) -> (
        Vec<String>,
        Result<DelegationPreferencesRevision, StoreError>,
    ) {
        let (installed, done) = self.install_attn_roles(current, &next, install).await;
        if let Err(err) = done {
            return (installed, Err(err));
        }
        let saved = match self.store.save_delegation_preferences(next, note).await {
            Ok(saved) => saved,
            Err(err) => return (installed, Err(err)),
        };
        if !install {
            self.ensure_enabled_workflow_skills().await;
        }
        self.publish_delegation_preferences_changed().await;
        (installed, Ok(saved))
    }

    pub async fn publish_delegation_preferences_changed(&self) {
        self.publish_fact(DELEGATION_PREFERENCES_CHANGED, "preferences")
            .await;
    }

    async fn install_attn_roles(
        &self,
        current: &DelegationPreferences,
        next: &DelegationPreferences,
        install: bool,
    ) -> (Vec<String>, Result<(), StoreError>) {
        let refused = |why: String| (Vec::new(), Err(StoreError::new(why)));
        if !install {
            if next.workflow_skill_enabled && !current.workflow_skill_enabled {
                return refused("enabling attn-workflow needs the explicit install: attn delegate roles install, or Add Attn roles in Settings > Delegation".into());
            }
            return (Vec::new(), Ok(()));
        }
        if !next.workflow_skill_enabled {
            return refused("the install action must save workflow_skill_enabled".into());
        }
        if next.revision != current.revision {
            let conflict = StoreError::of(
                Kind::DelegationPreferencesConflict,
                delegationprefs::CONFLICT,
            );
            return (Vec::new(), Err(conflict));
        }
        if let Err(err) = delegationprefs::validate(next) {
            return refused(err);
        }
        let harnesses = self.available_delegation_harnesses().await;
        let dirs = self.workflow_skills_dirs(harnesses).await;
        let (synced, done) =
            files::outside(move |fs| attnskill::install_workflow_skill(fs, dirs)).await;
        let done = match done {
            Err(err) => Err(err),
            Ok(()) if !synced.attempted => Err(format!(
                "attn-workflow installation is disabled for instance {}; saved preferences were not changed",
                quote(&config::instance_label())
            )),
            Ok(()) if synced.installed.is_empty() => {
                Err("no available harness has a supported attn-workflow skill directory".into())
            }
            Ok(()) => Ok(()),
        };
        (synced.installed, done.map_err(StoreError::new))
    }

    pub async fn live_delegation_preferences(
        &self,
    ) -> Result<DelegationPreferencesRevision, HandlerError> {
        let history = self.store.delegation_preferences_history(1).await?;
        Ok(history.into_iter().next().unwrap_or_default())
    }
}
