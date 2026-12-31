use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::delegationprefs::Resolved;
use attn_foundation::{config, delegationprefs};
use attn_harness::Error;
use attn_harness::harness::Kind as HarnessKind;
use attn_protocol::{
    DelegateMessage, DelegationPreferences, DelegationPreferencesGetMessage,
    DelegationPreferencesOrigin, DelegationPreferencesResultMessage,
    DelegationPreferencesRevision as WireRevision, DelegationPreferencesSaveMessage,
    DelegationRole, DelegationSelection, Harness, HarnessModel, SessionDelegationRole,
};
use attn_rt::bus::Event;
use attn_rt::golang::{quote, rfc3339};
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, files};
use attn_store::{DelegationPreferencesNote, DelegationPreferencesRevision, Kind, StoreError};
use attn_transcript::attnskill;
use attn_transcript::prompts::{
    delegation_role_templates, expand_delegation_preferences, expand_delegation_roles,
};
use serde_json::{Map, Value, json};

use crate::prelude::*;
use attnd_base::daemon::facts::DELEGATION_PREFERENCES_CHANGED;
use attnd_base::delegation::delegation_operation::accepted_profile;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const PREFERENCES_CHANGED: &str = "delegation_preferences_changed";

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

fn signed_out(model: &HarnessModel) -> bool {
    model.access == attn_protocol::ModelCapabilitySupport::Unsupported
}

/// Whether the delegation names a role, or the fallback, for its agent.
pub fn uses_preferences(msg: &DelegateMessage) -> bool {
    msg.role.is_some() || msg.choice.is_some() || msg.fallback.unwrap_or_default()
}

pub fn resolve_role(
    live: &DelegationPreferences,
    msg: &DelegateMessage,
) -> Result<Resolved, String> {
    let request = delegationprefs::Request {
        role: msg.role.clone().unwrap_or_default(),
        choice: msg.choice.clone().unwrap_or_default(),
        fallback: msg.fallback.unwrap_or_default(),
        revision: None,
        harness: msg.agent.clone(),
        kind: msg.kind.clone(),
        model: msg.model.clone(),
        effort: msg.effort.clone(),
    };
    delegationprefs::resolve(&expand_delegation_preferences(live), &request)
}

pub fn cli_note(message: &str) -> DelegationPreferencesNote {
    DelegationPreferencesNote {
        origin: DelegationPreferencesOrigin::Cli.as_str().into(),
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
        origin: given(revision.note.origin).map(DelegationPreferencesOrigin::from_wire),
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

/// What each choice of each role runs, by the ids of the two, and the fallback under none.
fn selections(table: &DelegationPreferences) -> HashMap<(&str, &str), &DelegationSelection> {
    let mut selections = HashMap::from([(("", ""), &table.fallback.selection)]);
    for role in &table.roles {
        for choice in &role.choices {
            selections.insert((&role.id, &choice.id), &choice.selection);
        }
    }
    selections
}

#[methods]
impl Daemon {
    /// The harnesses that take a delegated task, by their ids.
    pub async fn delegation_harnesses(&self) -> Vec<Harness> {
        let mut listed = Vec::new();
        for harness in self.harnesses().all() {
            let mut takes = false;
            for (_, adapter) in harness.adapters() {
                takes = takes
                    || adapter.facts().options.initial_prompt
                        && adapter.health(self.life.ctx()).await.offered;
            }
            if takes {
                listed.push(
                    attnd_api::plugins::harness_catalog::harness_record(self.life.ctx(), &harness)
                        .await,
                );
            }
        }
        listed.sort_by(|a, b| a.id.cmp(&b.id));
        listed
    }

    pub async fn session_delegation_role(&self, session: &str) -> Option<SessionDelegationRole> {
        let mut roles = self
            .store
            .session_delegation_roles()
            .await
            .unwrap_or_default();
        roles.remove(session)
    }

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
                origin: DelegationPreferencesOrigin::Settings.as_str().into(),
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
        self: &Arc<Self>,
        current: &DelegationPreferences,
        next: DelegationPreferences,
        note: DelegationPreferencesNote,
        install: bool,
    ) -> (
        Vec<String>,
        Result<DelegationPreferencesRevision, StoreError>,
    ) {
        if let Err(err) = self.accept_role_models(current, &next).await {
            return (Vec::new(), Err(StoreError::new(err.to_string())));
        }
        let (installed, done) = self.install_attn_roles(current, &next, install).await;
        if let Err(err) = done {
            return (installed, Err(err));
        }
        let facts = delegation_preferences_changed();
        let saved = match self
            .store
            .save_delegation_preferences(next, note, facts)
            .await
        {
            Ok(saved) => saved,
            Err(err) => return (installed, Err(err)),
        };
        if !install {
            self.ensure_enabled_workflow_skills().await;
        }
        self.announce_committed().await;
        (installed, Ok(saved))
    }

    async fn accept_role_models(
        self: &Arc<Self>,
        current: &DelegationPreferences,
        next: &DelegationPreferences,
    ) -> Result<(), Error> {
        let saved = selections(current);
        for (place, selection) in selections(next) {
            let runs =
                |of: &DelegationSelection| (of.harness.clone(), of.kind.clone(), of.model.clone());
            if saved
                .get(&place)
                .is_some_and(|saved| runs(saved) == runs(selection))
            {
                continue;
            }
            let kind = selection
                .kind
                .as_ref()
                .filter(|kind| !kind.is_empty())
                .unwrap_or(&attn_protocol::SessionKind::Terminal);
            let Some(kind) = HarnessKind::from_wire(kind) else {
                continue;
            };
            let target = LaunchTarget {
                host: String::new(),
                profile: String::new(),
                harness: selection.harness.clone(),
                kind,
            };
            self.accept_saved_model(&CancelCtx::background(), &target, &selection.model)
                .await?;
        }
        Ok(())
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

    /// Puts the workflow skill where the harness of a role reads it, before the agent starts.
    pub async fn ensure_delegation_workflow_skill(
        &self,
        harness: &str,
        required: bool,
        attn_stack: bool,
    ) -> Result<(), HandlerError> {
        let dirs = self.workflow_skills_dirs(vec![harness.into()]).await;
        let (synced, done) = files::outside(move |fs| {
            attnskill::ensure_workflow_skills_installed(fs, dirs, attn_stack)
        })
        .await;
        for uncleaned in &synced.uncleaned {
            let (dir, err) = (&uncleaned.dir, &uncleaned.err);
            self.logf(&format!(
                "could not remove the Attn Stack's skills from {dir}: {err}"
            ));
        }
        done.map_err(|err| format!("sync attn-workflow before delegated role launch: {err}"))?;
        if !synced.attempted {
            let instance = quote(&config::instance_label());
            self.logf(&format!(
                "skipping user-global attn-workflow skill sync for instance {instance}"
            ));
            return Ok(());
        }
        if synced.installed.is_empty() && required {
            let harness = quote(harness);
            return Err(format!(
                "harness {harness} has no supported attn-workflow skill directory"
            )
            .into());
        }
        Ok(())
    }

    /// The agent that the role of a delegation comes to, checked against what the machine offers. None without a role.
    pub async fn resolve_delegation_preferences(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: &DelegateMessage,
        host: &str,
    ) -> Result<Option<Resolved>, HandlerError> {
        if !uses_preferences(msg) {
            return Ok(None);
        }
        let live = self.store.delegation_preferences().await?;
        let resolved = resolve_role(&live, msg)?;
        let chosen = &resolved.selection;
        self.await_harness(ctx, &chosen.harness).await;
        let asked = chosen
            .kind
            .as_ref()
            .filter(|kind| !kind.is_empty())
            .map(attn_protocol::SessionKind::as_str)
            .unwrap_or(HarnessKind::Terminal.as_str());
        let (_, kind) = self
            .resolve_delegation_agent(&chosen.harness, asked)
            .await?;
        let (model, effort) = (&chosen.model, &chosen.effort);
        self.validate_harness_model_effort(&chosen.harness, kind, model, effort)?;
        if !model.is_empty() {
            let of = (&*chosen.harness, kind);
            self.check_chosen_model(msg, host, of, model, effort)
                .await?;
        }
        let latest = self.store.delegation_preferences().await?;
        if !latest.enabled || latest.revision != live.revision {
            return Err(delegationprefs::CONFLICT.into());
        }
        Ok(Some(resolved))
    }

    async fn check_chosen_model(
        self: &Arc<Self>,
        msg: &DelegateMessage,
        host: &str,
        of: (&str, HarnessKind),
        model: &str,
        effort: &str,
    ) -> Result<(), HandlerError> {
        let mut offered = None;
        for refresh in [false, true] {
            let profile = Some(accepted_profile(msg)).filter(|id| !id.is_empty());
            let models = self
                .delegation_models(host, profile, of, Some(refresh))
                .await;
            let Ok(models) = models else {
                return Ok(());
            };
            offered = models.into_iter().find(|offered| offered.id == model);
            if !offered.as_ref().is_some_and(signed_out) {
                break;
            }
        }
        let Some(offered) = offered else {
            return Ok(());
        };
        let model = quote(model);
        if signed_out(&offered) {
            return Err(format!("model {model} is unavailable: {}", offered.detail).into());
        }
        let levels = &offered.effort_levels;
        let takes_it = offered.effort_support != attn_protocol::ModelCapabilitySupport::Unsupported
            && (levels.is_empty() || levels.iter().any(|level| level == effort));
        if !effort.is_empty() && !takes_it {
            let effort = quote(effort);
            return Err(format!("model {model} does not support effort {effort}").into());
        }
        Ok(())
    }

    pub async fn live_delegation_preferences(
        &self,
    ) -> Result<DelegationPreferencesRevision, HandlerError> {
        let history = self.store.delegation_preferences_history(1).await?;
        Ok(history.into_iter().next().unwrap_or_default())
    }
}

pub fn delegation_preferences_changed() -> Vec<Event> {
    vec![Event::new(DELEGATION_PREFERENCES_CHANGED, "preferences")]
}
