use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::automation;
use attn_asks::automation::{DefinitionSpec, LaunchSpec, ScheduleSpec};
use attn_foundation::command::HandlerError;
use attn_foundation::crashpoint;
use attn_foundation::who::Actor;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_harness::harness::Kind as HarnessKind;
use attn_protocol::{LaunchDesktopSetting, ProfileErrorCode, SessionID};
use attn_rt::bus::Event;
use attn_rt::{CancelCtx, files};
use attn_store::{
    AUTOMATION_BINDING_RELEASED_CONTRACT_ROTATED, AUTOMATION_BINDING_RELEASED_DEFINITION_DELETED,
    AUTOMATION_CANCEL_REASON_DEFINITION_DELETED, AUTOMATION_CANCEL_REASON_DEFINITION_DISABLED,
    AutomationDefinition, Kind,
};

use crate::launch_desktops::store_launch_setting;
use crate::prelude::*;
use crate::routines::home_time_zone;
use attnd_base::daemon::facts::AUTOMATION_CHANGED;
use attnd_base::sessions::launch_model::LaunchTarget;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const DEFINITION_SAVED: &str = "automation-definition-saved";

pub(super) const REVISION_CONFLICT: &str = "revision_conflict";

const DELETED_ELSEWHERE: &str = "deleted_elsewhere";

const ID_MISMATCH: &str = "id_mismatch";

pub(super) const VALIDATION: &str = "validation";

pub(super) const NOTHING_TO_REVERT: &str = "nothing_to_revert";

/// An error that the app tells apart by its code.
#[derive(Debug)]
pub(super) struct AutomationRefusal {
    pub code: &'static str,
    pub cause: HandlerError,
}

impl fmt::Display for AutomationRefusal {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.cause.fmt(to)
    }
}

impl Error for AutomationRefusal {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.cause)
    }
}

pub(super) fn refused(code: &'static str, cause: impl Into<HandlerError>) -> HandlerError {
    let cause = cause.into();
    AutomationRefusal { code, cause }.into()
}

fn invalid(cause: impl Into<HandlerError>) -> HandlerError {
    refused(VALIDATION, cause)
}

fn not_found(id: i64) -> HandlerError {
    format!("automation {id} not found").into()
}

fn missing(id: i64) -> HandlerError {
    format!("automation {id} does not exist or was deleted; create a new automation without an id")
        .into()
}

/// The desktop that a save names for the automation: a reference with a name, or a setting of the app.
#[derive(Clone, Default)]
pub struct LaunchDesktopWrite {
    pub reference: Option<String>,
    pub name: Option<String>,
    pub setting: Option<LaunchDesktopSetting>,
}

impl LaunchDesktopWrite {
    pub(super) fn names_desktop(&self) -> bool {
        self.reference.is_some() || self.setting.is_some()
    }
}

/// Who changes an automation, and whether it goes back to an earlier version.
#[derive(Clone, Default)]
pub(super) struct AutomationChange {
    pub by: SessionID,
    pub reverted: bool,
}

/// A definition that somebody saves, as YAML.
#[derive(Default)]
pub struct AutomationEdit<'a> {
    pub yaml: &'a str,
    /// The profile of a new automation.
    pub profile: &'a str,
    /// The profile that the caller is in.
    pub scope: &'a str,
    pub expected_id: Option<i64>,
    /// The revision that was edited, or 0 for a new automation.
    pub expected_revision: Option<i64>,
    pub launch: Option<LaunchDesktopWrite>,
    pub by: SessionID,
}

/// A definition that was checked, and what is stored of it.
#[derive(Clone)]
pub struct CheckedSpec {
    pub spec: DefinitionSpec,
    pub canonical: String,
}

/// Refuses a change for what the automation is when the lock is held.
pub(super) type Guard<'a> =
    dyn Fn(Option<&AutomationDefinition>) -> Result<(), HandlerError> + Send + Sync + 'a;

pub(super) fn unguarded(_: Option<&AutomationDefinition>) -> Result<(), HandlerError> {
    Ok(())
}

fn still_wanted(ctx: &CancelCtx) -> Result<(), HandlerError> {
    let waiting = "deadline exceeded waiting for an in-flight automation delivery";
    match ctx.err() {
        Some(ended) => Err(attnd_base::crew::failed(waiting, ended.into())),
        None => Ok(()),
    }
}

pub(super) async fn refuse_passed_one_time(
    schedule: Option<&ScheduleSpec>,
    now: SystemTime,
) -> Result<(), HandlerError> {
    let Some(schedule) = schedule.cloned() else {
        return Ok(());
    };
    let refused = files::run(move |fs| {
        let schedule = schedule.on_home_clock(&home_time_zone(fs));
        schedule.refuse_passed_one_time(fs, now)
    });
    Ok(refused.await?)
}

fn set_automation_path(
    spec: &mut DefinitionSpec,
    field: &str,
    path: &str,
) -> Result<(), HandlerError> {
    let sources = &mut spec.location.repository_sources;
    let held = match field {
        "location.path" => Some(&mut spec.location.path),
        "repository_sources.default.path" => Some(&mut sources.default.path),
        "launch.executable" => Some(&mut spec.launch.executable),
        _ => {
            let repository = field.strip_prefix("repository_sources.overrides.");
            let repository = repository.and_then(|named| named.strip_suffix(".path"));
            let source = repository.and_then(|named| sources.overrides.get_mut(named));
            source.map(|source| &mut source.path)
        }
    };
    let held = held.ok_or_else(|| {
        format!("the automation has no path {field}; name location.path, repository_sources.default.path, repository_sources.overrides.<repository>.path or launch.executable")
    })?;
    *held = path.into();
    Ok(())
}

fn changes_contract(before: &AutomationDefinition, spec: &DefinitionSpec, revision: i64) -> bool {
    if before.revision == revision {
        return false;
    }
    let old = serde_json::from_str(&before.spec_json).ok();
    let old = old.and_then(|old: DefinitionSpec| automation::effective(&old, before.revision).ok());
    let new = automation::effective(spec, revision).ok();
    match (old, new) {
        (Some(old), Some(new)) => old.continuation_contract() != new.continuation_contract(),
        _ => true,
    }
}

#[methods]
impl Daemon {
    pub(super) async fn validate_automation_spec(
        self: &Arc<Self>,
        yaml: &str,
        scope: &str,
    ) -> Result<CheckedSpec, HandlerError> {
        let saved = Arc::new(self.saved_definitions(scope).await);
        let (yaml, known) = (yaml.to_string(), saved.clone());
        let parsed = files::outside(move |fs| {
            automation::parse_definition_edit(fs, &yaml, |id| known.get(&id).cloned())
        });
        let (spec, canonical) = parsed.await?;
        if !spec.starts_agent() {
            return Ok(CheckedSpec { spec, canonical });
        }
        self.accept_unattended_launch(&spec.launch).await?;
        self.accept_automation_models(&spec.launch, saved.get(&spec.id), scope)
            .await?;
        let overrides = |spec: &DefinitionSpec| spec.location.repository_sources.overrides.clone();
        let before = saved.get(&spec.id).map(overrides).unwrap_or_default();
        for (identity, source) in overrides(&spec) {
            if before
                .get(&identity)
                .is_some_and(|before| before.path == source.path)
            {
                continue;
            }
            let task = GitTask::interactive(GitTaskKind::Automation);
            let named = identity.clone();
            let ctx = CancelCtx::background();
            let checked = self
                .repositories
                .git
                .run(&ctx, task, |ctx, client| async move {
                    client
                        .validate_local_clone(&ctx, &source.path, &named)
                        .await
                });
            checked.await.map_err(|err| {
                attnd_base::crew::failed(&format!("repository override {identity}"), err.into())
            })?;
        }
        Ok(CheckedSpec { spec, canonical })
    }

    async fn accept_automation_models(
        self: &Arc<Self>,
        launch: &LaunchSpec,
        saved: Option<&DefinitionSpec>,
        scope: &str,
    ) -> Result<(), HandlerError> {
        let saved = saved.map(|saved| &saved.launch);
        let saved = saved.filter(|saved| saved.driver == launch.driver);
        let target = LaunchTarget {
            host: String::new(),
            profile: scope.into(),
            harness: launch.driver.clone(),
            kind: HarnessKind::Terminal,
        };
        for (model, before) in [
            (&launch.model, saved.map(|saved| &saved.model)),
            (&launch.advisor, saved.map(|saved| &saved.advisor)),
        ] {
            if before != Some(model) {
                self.accept_saved_model(&CancelCtx::background(), &target, model)
                    .await?;
            }
        }
        Ok(())
    }

    async fn saved_definitions(&self, scope: &str) -> HashMap<i64, DefinitionSpec> {
        let saved = self.store.for_profile(scope).automation_definitions().await;
        let saved = saved.unwrap_or_default().into_iter();
        saved
            .filter_map(|saved| Some((saved.id, serde_json::from_str(&saved.spec_json).ok()?)))
            .collect()
    }

    /// Saves the definition as a new automation or as the next revision of the one that it names.
    pub async fn automation_apply(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        edit: AutomationEdit<'_>,
    ) -> Result<AutomationDefinition, HandlerError> {
        let checked = self.validate_automation_spec(edit.yaml, edit.scope).await;
        let checked = checked.map_err(invalid)?;
        let id = checked.spec.id;
        if let Some(expected) = edit
            .expected_id
            .filter(|&expected| expected != 0 && expected != id)
        {
            return Err(refused(
                ID_MISMATCH,
                format!(
                    "definition id {id} in the YAML does not match the definition being edited ({expected}) — apply is keyed on the id inside the YAML, so creation must omit the id"
                ),
            ));
        }
        let guard = |existing: Option<&AutomationDefinition>| {
            let foreign = |existing: &AutomationDefinition| existing.profile_id != edit.scope;
            if !edit.scope.is_empty() && existing.is_some_and(foreign) {
                return Err(missing(id));
            }
            match edit.expected_revision {
                None => Ok(()),
                Some(0) if id == 0 => Ok(()),
                Some(0) => Err(invalid(
                    "create an automation without an id; numeric ids are assigned automatically",
                )),
                Some(expected) => match existing.filter(|existing| existing.deleted_at.is_none()) {
                    None => Err(refused(
                        DELETED_ELSEWHERE,
                        format!(
                            "automation {id} was deleted elsewhere while you were editing it — your changes were not saved; close this editor and create a new automation"
                        ),
                    )),
                    Some(existing) if existing.revision != expected => Err(refused(
                        REVISION_CONFLICT,
                        "automation definition changed elsewhere — reload before saving",
                    )),
                    Some(_) => Ok(()),
                },
            }
        };
        let mut profile = edit.profile.to_string();
        if id == 0 || profile.is_empty() {
            let asked = self.requested_or_recent_profile(&profile).await;
            profile = asked.map_err(invalid)?.id.into_inner();
        }
        let change = AutomationChange {
            by: edit.by.clone(),
            reverted: false,
        };
        self.save_automation(ctx, checked, &profile, &guard, edit.launch, false, change)
            .await
    }

    pub(super) async fn automation_revert(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &str,
        id: i64,
        by: SessionID,
    ) -> Result<AutomationDefinition, HandlerError> {
        let store = self.store.for_profile(scope);
        let found = store.automation_definition_including_deleted(id).await?;
        let definition = found.ok_or_else(|| not_found(id))?;
        let versions = self.store.automation_versions(id).await?;
        if versions.is_empty() {
            let why = format!("automation {id} has no kept version to go back to");
            return Err(refused(NOTHING_TO_REVERT, why));
        }
        let revision = definition.revision;
        let unmoved = move |existing: Option<&AutomationDefinition>| {
            if existing.is_some_and(|existing| existing.revision == revision) {
                return Ok(());
            }
            let why = format!("automation {id} changed elsewhere while it was being reverted");
            Err(refused(REVISION_CONFLICT, why))
        };
        let change = AutomationChange { by, reverted: true };
        let Some(earlier) = versions.get(1).filter(|earlier| !earlier.removed) else {
            self.automation_remove(ctx, scope, id, &unmoved, change)
                .await?;
            let removed = store.automation_definition_including_deleted(id).await?;
            return removed.ok_or_else(|| not_found(id));
        };
        let checked = self
            .validate_automation_spec(&earlier.spec_json, scope)
            .await;
        let checked = checked.map_err(invalid)?;
        let (profile, removed) = (&definition.profile_id, definition.deleted_at.is_some());
        self.save_automation(ctx, checked, profile, &unmoved, None, removed, change)
            .await
    }

    /// `restore` brings back an automation that was removed.
    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    pub(super) async fn save_automation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        checked: CheckedSpec,
        profile: &str,
        guard: &Guard<'_>,
        launch: Option<LaunchDesktopWrite>,
        restore: bool,
        change: AutomationChange,
    ) -> Result<AutomationDefinition, HandlerError> {
        let (existing, saved) = {
            let _automations = self.crew.automations.lock().await;
            still_wanted(ctx)?;
            let store = self.store.for_profile(profile);
            let id = checked.spec.id;
            let existing = store.automation_definition_including_deleted(id).await?;
            guard(existing.as_ref())?;
            let saved = self.write_automation(
                checked,
                profile,
                existing.as_ref(),
                launch,
                restore,
                &change.by,
            );
            let saved = saved.await?;
            (existing, saved)
        };
        self.place_routine_change(existing.as_ref(), &saved, &change)
            .await;
        Ok(saved)
    }

    /// The caller holds the automations.
    async fn write_automation(
        self: &Arc<Self>,
        mut checked: CheckedSpec,
        profile: &str,
        existing: Option<&AutomationDefinition>,
        launch: Option<LaunchDesktopWrite>,
        restore: bool,
        by: &SessionID,
    ) -> Result<AutomationDefinition, HandlerError> {
        let now = self.clock.now();
        let schedule = checked.spec.trigger.schedule.as_ref();
        refuse_passed_one_time(schedule, now)
            .await
            .map_err(invalid)?;
        let owner = existing.map_or(profile, |existing| &existing.profile_id);
        let names_desktop = launch
            .as_ref()
            .is_some_and(LaunchDesktopWrite::names_desktop);
        if checked.spec.command.is_some() && names_desktop {
            return Err(invalid(
                "an automation that runs a command opens no desktop; leave out the launch desktop",
            ));
        }
        if !checked.spec.member.is_empty() {
            if names_desktop {
                return Err(invalid(
                    "an automation that messages a member opens no desktop; leave out the launch desktop",
                ));
            }
            let addressed = self.address_automation_member(checked.spec, owner).await;
            checked = addressed.map_err(invalid)?;
        }
        let addressed = self.address_routine(checked, existing, owner, names_desktop);
        let CheckedSpec { spec, canonical } = addressed.await.map_err(invalid)?;
        let launch = launch.unwrap_or_default();
        let mut setting = store_launch_setting(launch.setting.as_ref());
        if let Some(reference) = &launch.reference {
            let name = launch.name.as_deref();
            let chosen = self.launch_desktop_from_ref(owner, &spec.name, reference, name);
            setting = Some(chosen.await?);
        }
        let shows = setting.is_some() || existing.is_none() || restore;
        let changed_by = match by.is_empty() {
            true => Actor::USER,
            false => self.party_of_session(by.as_str()).await.actor(),
        }
        .to_string();
        let store = self.store.for_profile(owner);
        let saved = store.upsert_automation_definition_with_launch(
            spec.id,
            &spec.name,
            &canonical,
            now,
            setting,
            restore,
            &changed_by,
            AUTOMATION_CHANGED,
        );
        let saved = saved.await.map_err(|err| {
            match err.is(Kind::Profile(ProfileErrorCode::CrossProfile)) {
                true => missing(spec.id),
                false => err.into(),
            }
        })?;
        crashpoint::at(DEFINITION_SAVED).await;
        if existing.is_some_and(|before| changes_contract(before, &spec, saved.revision)) {
            let why = AUTOMATION_BINDING_RELEASED_CONTRACT_ROTATED;
            self.store
                .release_automation_continuity_bindings(spec.id, why, self.clock.now())
                .await?;
        }
        if shows {
            self.publish_arrangement_changed(&saved.profile_id).await;
        }
        self.announce_committed().await;
        self.rename_routine_chat(&saved).await;
        self.redecorate_sessions_of(existing, &spec, &saved).await?;
        if !saved.enabled {
            let why = AUTOMATION_CANCEL_REASON_DEFINITION_DISABLED;
            self.cancel_pending_automation_runs(saved.id, why).await?;
        }
        Ok(saved)
    }

    async fn redecorate_sessions_of(
        &self,
        existing: Option<&AutomationDefinition>,
        spec: &DefinitionSpec,
        updated: &AutomationDefinition,
    ) -> Result<(), HandlerError> {
        let queued = |before: &AutomationDefinition| {
            let before: Option<DefinitionSpec> = serde_json::from_str(&before.spec_json).ok();
            before.map(|before| before.runs_in_automations_queue())
        };
        let moved =
            existing.is_some_and(|before| queued(before) != Some(spec.runs_in_automations_queue()));
        let sessions: Vec<SessionID> = if moved {
            let sessions = self
                .store
                .for_profile(&updated.profile_id)
                .sessions("")
                .await;
            sessions.into_iter().map(|session| session.id).collect()
        } else {
            let records = self.store.latest_automation_provenance_records().await?;
            let of_updated = records
                .into_iter()
                .filter(|run| run.definition_id == updated.id);
            of_updated.map(|run| run.session_id).collect()
        };
        let mut facts = Vec::new();
        for session in &sessions {
            facts.push(self.session_state_changed_event(session.as_str()).await);
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the payload is read from each session after the write"
        )]
        self.publish_facts(facts).await;
        Ok(())
    }

    /// Every run of the automation that waits is tried, also after one fails.
    async fn cancel_pending_automation_runs(
        self: &Arc<Self>,
        id: i64,
        reason: &str,
    ) -> Result<(), HandlerError> {
        let mut pending = self.store.pending_automation_runs().await?;
        pending.retain(|run| run.definition_id == id);
        let why = match reason {
            AUTOMATION_CANCEL_REASON_DEFINITION_DELETED => "deleted",
            _ => "disabled",
        };
        let message = format!("automation definition {why} before delivery");
        let mut failures = Vec::new();
        for run in &pending {
            if let Err(err) = self.cancel_automation_run(run, reason, &message).await {
                failures.push(err);
            }
        }
        super::joined(failures)
    }

    pub(super) async fn automation_set_enabled(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &str,
        id: i64,
        enabled: bool,
    ) -> Result<AutomationDefinition, HandlerError> {
        let _automations = self.crew.automations.lock().await;
        still_wanted(ctx)?;
        let facts = vec![Event::new(AUTOMATION_CHANGED, &id.to_string())];
        let store = self.store.for_profile(scope);
        let set = store
            .set_automation_enabled(id, enabled, self.clock.now(), facts)
            .await;
        let (definition, changed) =
            set.map_err(
                |err| match err.is(Kind::Profile(ProfileErrorCode::CrossProfile)) {
                    true => not_found(id),
                    false => err.into(),
                },
            )?;
        let definition = definition.ok_or_else(|| not_found(id))?;
        if !changed {
            return Ok(definition);
        }
        let mut cancelled = Ok(());
        if !enabled {
            let why = AUTOMATION_CANCEL_REASON_DEFINITION_DISABLED;
            cancelled = self.cancel_pending_automation_runs(id, why).await;
        }
        self.announce_committed().await;
        cancelled.map(|()| definition)
    }

    pub(super) async fn automation_delete(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &str,
        id: i64,
        by: SessionID,
    ) -> Result<(), HandlerError> {
        let change = AutomationChange {
            by,
            reverted: false,
        };
        self.automation_remove(ctx, scope, id, &unguarded, change)
            .await
    }

    /// Saves the automation with other paths on this machine, each named as {attn automation set} takes it.
    pub async fn set_automation_paths(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: i64,
        scope: &str,
        paths: &BTreeMap<&str, &str>,
        by: SessionID,
    ) -> Result<AutomationDefinition, HandlerError> {
        let found = self
            .store
            .for_profile(scope)
            .automation_definition(id)
            .await?;
        let definition = found.ok_or_else(|| format!("automation {id} does not exist"))?;
        let spec = serde_json::from_str(&definition.spec_json);
        let mut spec: DefinitionSpec = spec.map_err(|err| {
            attnd_base::crew::failed(&format!("parse stored definition {id}"), err.into())
        })?;
        for (field, path) in paths {
            set_automation_path(&mut spec, field, path)?;
        }
        spec.id = id;
        let edit = AutomationEdit {
            yaml: &automation::marshal_definition_yaml(&spec),
            profile: &definition.profile_id,
            scope,
            expected_id: Some(id),
            expected_revision: Some(definition.revision),
            launch: None,
            by,
        };
        self.automation_apply(ctx, edit).await
    }

    pub(super) async fn automation_remove(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &str,
        id: i64,
        guard: &Guard<'_>,
        change: AutomationChange,
    ) -> Result<(), HandlerError> {
        let existing = self.remove_automation(ctx, scope, id, guard).await?;
        let store = self.store.for_profile(scope);
        if let Some(removed) = store.automation_definition_including_deleted(id).await? {
            self.place_routine_change(Some(&existing), &removed, &change)
                .await;
        }
        Ok(())
    }

    /// The automation as it was before.
    pub(super) async fn remove_automation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &str,
        id: i64,
        guard: &Guard<'_>,
    ) -> Result<AutomationDefinition, HandlerError> {
        let _automations = self.crew.automations.lock().await;
        still_wanted(ctx)?;
        let found = self
            .store
            .for_profile(scope)
            .automation_definition(id)
            .await?;
        let definition = found.ok_or_else(|| not_found(id))?;
        guard(Some(&definition))?;
        self.remove_automation_held(id, self.clock.now()).await?;
        Ok(definition)
    }

    /// The caller holds the automations.
    pub(super) async fn remove_automation_held(
        self: &Arc<Self>,
        id: i64,
        now: SystemTime,
    ) -> Result<(), HandlerError> {
        self.cancel_pending_automation_runs(id, AUTOMATION_CANCEL_REASON_DEFINITION_DELETED)
            .await?;
        let store = &self.store;
        store
            .deactivate_automation_review_request_edges(id, now)
            .await?;
        let why = AUTOMATION_BINDING_RELEASED_DEFINITION_DELETED;
        store
            .release_automation_continuity_bindings(id, why, now)
            .await?;
        store.fence_automation_provider_cursors(id, now).await?;
        let facts = vec![Event::new(AUTOMATION_CHANGED, &id.to_string())];
        store.delete_automation_definition(id, now, facts).await?;
        self.announce_committed().await;
        Ok(())
    }
}
