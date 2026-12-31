use std::sync::Arc;

use attn_asks::automation::DefinitionSpec;
use attn_documents::bot::first_line;
use attn_protocol::{
    AutomationState, AutomationStateRun, AutomationStatesGetMessage, AutomationStatesMessage,
    AutomationVersion, AutomationVersionsGetMessage, AutomationVersionsMessage, ProfileID,
    SessionID,
};
use attn_rt::golang::rfc3339;
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};
use attn_store::{AutomationDefinition, StoreError};

use crate::automations_actions::command_view;
use crate::prelude::*;
use crate::routine_runs::{RunLine, SKIPPED, skipped_words};
use crate::routines::{run_zone, spec_of};
use attnd_base::crew::filled;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const ROUTINE_RUNS_SHOWN: i64 = 10;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::automation_states_get,
        Beside,
        within_profile(|_: &Daemon, _, _: &AutomationStatesGetMessage| Box::pin(async { Ok(()) })),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::automation_versions_get,
        Beside,
        within_profile(|d: &Daemon, profile, m: &AutomationVersionsGetMessage| {
            Box::pin(d.require_automation_in_profile(profile, m.definition_id))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
}

pub(super) fn trigger_words(spec: &DefinitionSpec) -> String {
    let schedule = spec.trigger.schedule.as_ref();
    match schedule {
        _ if !spec.bot.is_empty() => spec.trigger.routine_words().unwrap_or_default(),
        Some(schedule) => schedule.words(),
        None if spec.trigger.kind == "github_review_requested" => {
            "When GitHub asks for a review".into()
        }
        None => "When started".into(),
    }
}

#[methods]
impl Daemon {
    async fn automation_states_get(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationStatesGetMessage,
    ) {
        let profile = from.profile;
        let asked = m.definition_ids.as_deref().unwrap_or_default();
        let definitions = match self.automations_asked(&profile, asked).await {
            Ok(definitions) => definitions,
            Err(err) => return self.logf(&format!("automations: read their states: {err}")),
        };
        let mut answer = AutomationStatesMessage::new();
        for definition in &definitions {
            match self.automation_state(definition).await {
                Ok(state) => answer.automations.push(state),
                Err(err) => {
                    let id = definition.id;
                    return self.logf(&format!("automations: read the state of {id}: {err}"));
                }
            }
        }
        answer.profile_id = ProfileID::new(profile);
        answer.definition_ids = m.definition_ids.filter(|ids| !ids.is_empty());
        self.send_to_client(&from.client, &answer);
    }

    pub async fn automations_asked(
        &self,
        profile: &str,
        ids: &[i64],
    ) -> Result<Vec<AutomationDefinition>, StoreError> {
        if ids.is_empty() {
            let store = &self.store;
            return store
                .profile_automation_definitions_including_deleted(profile)
                .await;
        }
        let automations = self.store.for_profile(profile);
        let mut definitions = Vec::new();
        for &id in ids {
            let found = automations.automation_definition_including_deleted(id);
            definitions.extend(found.await?);
        }
        Ok(definitions)
    }

    pub async fn automation_state(
        &self,
        definition: &AutomationDefinition,
    ) -> Result<AutomationState, StoreError> {
        let (id, profile) = (definition.id, &definition.profile_id);
        let spec = spec_of(&definition.spec_json);
        let mut state = AutomationState {
            id,
            name: definition.name.clone(),
            enabled: definition.enabled,
            removed: definition.deleted_at.is_some(),
            bot: filled(&spec.bot),
            when: trigger_words(&spec),
            prompt: spec.prompt.clone(),
            command: spec
                .command
                .as_ref()
                .map(|command| command_view(command, &spec.location)),
            revision: definition.revision,
            ..AutomationState::default()
        };
        if let Some(schedule) = &spec.trigger.schedule {
            state.cron = filled(&schedule.cron);
            state.at = filled(&schedule.at);
            state.time_zone = filled(&schedule.time_zone);
            let next = self.automation_next_run(definition, schedule, self.clock.now());
            let next = next.await.filter(|_| !state.removed);
            state.next_run_at = next.map(|next| next.text);
        }
        if !spec.bot.is_empty()
            && let Some(chat) = self.store.routine_chat_of(id).await?
        {
            state.session = self.open_session(profile, &chat.session).await;
        }
        let runs = match spec.bot.is_empty() {
            true => {
                let runs = self.store.routine_runs(id, ROUTINE_RUNS_SHOWN).await?;
                runs.into_iter().map(RunLine::Ran).collect()
            }
            false => self.routine_run_lines(id, ROUTINE_RUNS_SHOWN).await?,
        };
        let zone = run_zone(&spec).await;
        for run in runs {
            let run = match run {
                RunLine::Ran(run) => run,
                RunLine::Skipped(times) => {
                    state.runs.push(AutomationStateRun {
                        at: zone.rfc3339(self.routine_run_due(&times.newest).await),
                        line: Some(skipped_words(times.count)),
                        id: times.newest.id,
                        state: SKIPPED.into(),
                        ..AutomationStateRun::default()
                    });
                    continue;
                }
            };
            let line = match run.line.is_empty() {
                true => first_line(&run.last_error),
                false => run.line.clone(),
            };
            state.runs.push(AutomationStateRun {
                at: zone.rfc3339(self.routine_run_due(&run).await),
                session: self.open_session(profile, &run.session_id).await,
                outcome: filled(&run.outcome),
                line: filled(&line),
                id: run.id,
                state: run.state,
            });
        }
        Ok(state)
    }

    async fn open_session(&self, profile: &str, id: &SessionID) -> Option<SessionID> {
        if id.is_empty() {
            return None;
        }
        let open = self.store.for_profile(profile).session(id.as_str()).await;
        open.map(|_| id.clone())
    }

    async fn automation_versions_get(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationVersionsGetMessage,
    ) {
        let id = m.definition_id;
        let store = self.store.for_profile(&from.profile);
        let found = store.automation_definition_including_deleted(id).await;
        let found = match found {
            Ok(found) => found,
            Err(err) => return self.logf(&format!("automations: read {id}: {err}")),
        };
        let mut answer = AutomationVersionsMessage::new();
        answer.definition_id = id;
        if found.is_some() {
            answer.versions = match self.automation_version_views(id).await {
                Ok(versions) => versions,
                Err(err) => {
                    return self.logf(&format!("automations: read the versions of {id}: {err}"));
                }
            };
        }
        self.send_to_client(&from.client, &answer);
    }

    pub async fn automation_version_views(
        &self,
        id: i64,
    ) -> Result<Vec<AutomationVersion>, StoreError> {
        let versions = self.store.automation_versions(id).await?.into_iter();
        let views = versions.map(|version| {
            let spec = spec_of(&version.spec_json);
            AutomationVersion {
                revision: version.revision,
                when: trigger_words(&spec),
                name: spec.name,
                prompt: spec.prompt,
                removed: version.removed,
                saved_at: rfc3339(version.saved_at),
            }
        });
        Ok(views.collect())
    }
}
