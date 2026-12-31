use std::sync::Arc;
use std::time::Duration;

use attn_asks::automation::ScheduleSpec;
use attn_protocol::{
    AutomationApplyMessage, AutomationApplyResultMessage, AutomationCleanupMessage,
    AutomationCleanupResultMessage, AutomationDefinitionGetMessage,
    AutomationDefinitionResultMessage, AutomationDefinitionsGetMessage,
    AutomationDefinitionsResultMessage, AutomationDeleteMessage, AutomationDeleteResultMessage,
    AutomationOutputGetMessage, AutomationOutputResultMessage, AutomationRunMessage,
    AutomationRunResultMessage, AutomationRunStopMessage, AutomationRunStopResultMessage,
    AutomationRunsGetMessage, AutomationRunsResultMessage, AutomationSchedulePreviewMessage,
    AutomationSchedulePreviewResultMessage, AutomationSetEnabledMessage,
    AutomationSetEnabledResultMessage, AutomationValidateMessage, AutomationValidateResultMessage,
    ProfileRef, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, Denied, From, Holds, Recovery, Rules, everyone, within_profile};
use attn_store::AutomationDefinition;

use crate::automations::RunAsked;
use crate::automations_actions::definition_yaml;
use crate::automations_definitions::{AutomationEdit, AutomationRefusal, LaunchDesktopWrite};
use crate::prelude::*;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const MUTATION_TIMEOUT: Duration = Duration::from_secs(25);

/// Answers a refused command with its own result.
macro_rules! refused_with {
    ($answer:ident) => {
        Rules {
            refuses: Some(|d: &Daemon, client, m, refusal| {
                let mut answer = $answer::new();
                answer.request_id = m.request_id.clone();
                answer.error = Some(refusal.reason().into());
                d.send_to_client(client, &answer);
            }),
            ..Rules::default()
        }
    };
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::automation_set_enabled_app,
        Beside,
        within_profile(|d: &Daemon, selected, m: &AutomationSetEnabledMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        refused_with!(AutomationSetEnabledResultMessage),
    );
    f.commands.app(
        Daemon::automation_apply_app,
        Beside,
        within_profile(|d: &Daemon, selected, m: &AutomationApplyMessage| {
            Box::pin(async move {
                let (profile, session) =
                    (profile_asked(&m.profile_id), m.source_session_id.as_ref());
                let id = m.expected_id.unwrap_or_default();
                d.require_automation_asked(selected, profile, session, id)
                    .await?;
                let setting = m.launch_desktop_setting.as_ref();
                let desktop = setting.and_then(|setting| setting.desktop_id.as_deref());
                d.require_desktop_in_profile(selected, desktop.unwrap_or_default())
                    .await
            })
        }),
        Recovery::Served,
        refused_with!(AutomationApplyResultMessage),
    );
    f.commands.app(
        Daemon::automation_validate_app,
        Beside,
        everyone("stateless automation YAML validation"),
        Recovery::Served,
        refused_with!(AutomationValidateResultMessage),
    );
    f.commands.app(
        Daemon::automation_delete_app,
        Beside,
        within_profile(|d: &Daemon, selected, m: &AutomationDeleteMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        refused_with!(AutomationDeleteResultMessage),
    );
    f.commands.app(
        Daemon::automation_cleanup_app,
        Beside,
        within_profile(|d: &Daemon, selected, m: &AutomationCleanupMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        refused_with!(AutomationCleanupResultMessage),
    );
    f.commands.app(
        Daemon::automation_run_app,
        Beside,
        within_profile(|d: &Daemon, selected, m: &AutomationRunMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d: &Daemon, client, m, refusal| {
                let mut answer = AutomationRunResultMessage::new();
                answer.request_id = Some(m.request_id.clone());
                answer.error = Some(refusal.reason().into());
                d.send_to_client(client, &answer);
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::automation_run_stop_app,
        Beside,
        within_profile(|d: &Daemon, selected, m: &AutomationRunStopMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        refused_with!(AutomationRunStopResultMessage),
    );
    f.commands.app(
        Daemon::automation_output_get,
        Beside,
        within_profile(|d: &Daemon, selected, m: &AutomationOutputGetMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        refused_with!(AutomationOutputResultMessage),
    );
    f.commands.app(
        Daemon::automation_definitions_get,
        Holds,
        within_profile(
            |d: &Daemon, selected, m: &AutomationDefinitionsGetMessage| {
                let (profile, session) =
                    (profile_asked(&m.profile_id), m.source_session_id.as_ref());
                Box::pin(d.require_automation_asked(selected, profile, session, 0))
            },
        ),
        Recovery::Served,
        refused_with!(AutomationDefinitionsResultMessage),
    );
    f.commands.app(
        Daemon::automation_definition_get,
        Holds,
        within_profile(|d: &Daemon, selected, m: &AutomationDefinitionGetMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        refused_with!(AutomationDefinitionResultMessage),
    );
    f.commands.app(
        Daemon::automation_runs_get,
        Holds,
        within_profile(|d: &Daemon, selected, m: &AutomationRunsGetMessage| {
            let (profile, session) = (profile_asked(&m.profile_id), m.source_session_id.as_ref());
            Box::pin(d.require_automation_asked(selected, profile, session, m.definition_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d: &Daemon, client, m, refusal| {
                let mut answer = AutomationRunsResultMessage::new();
                answer.request_id = m.request_id.clone();
                answer.definition_id = m.definition_id;
                answer.error = Some(refusal.reason().into());
                d.send_to_client(client, &answer);
            }),
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::automation_schedule_preview_app,
        Holds,
        everyone("stateless cron schedule preview"),
        Recovery::Served,
        refused_with!(AutomationSchedulePreviewResultMessage),
    );
}

#[methods]
impl Daemon {
    pub async fn require_automation_in_profile(
        &self,
        selected: &str,
        id: i64,
    ) -> Result<(), Denied> {
        let found = self
            .store
            .across_profiles("authorize automation id against selected profile")
            .automation_definition(id)
            .await;
        match found.ok().flatten() {
            Some(AutomationDefinition { profile_id, .. })
                if !profile_id.is_empty() && profile_id != selected =>
            {
                Err(Denied {
                    reason: format!("automation {id} not found"),
                    refusal: None,
                })
            }
            _ => Ok(()),
        }
    }

    /// Refuses a request that names another profile, a session of one, or an automation of one.
    pub(super) async fn require_automation_asked(
        &self,
        selected: &str,
        profile: &ProfileRef,
        session: Option<&SessionID>,
        id: i64,
    ) -> Result<(), Denied> {
        self.require_client_profile(selected, profile).await?;
        let session = session.map(SessionID::as_str).unwrap_or_default();
        self.require_session_in_profile(selected, session).await?;
        self.require_automation_in_profile(selected, id).await
    }

    async fn automation_definitions_get(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationDefinitionsGetMessage,
    ) {
        let mut answer = AutomationDefinitionsResultMessage::new();
        answer.request_id = m.request_id;
        let scope = from.profile;
        match self.automation_summaries(&scope).await {
            Ok(definitions) => {
                answer.success = true;
                answer.definitions = Some(definitions).filter(|all| !all.is_empty());
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_definition_get(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationDefinitionGetMessage,
    ) {
        let mut answer = AutomationDefinitionResultMessage::new();
        answer.request_id = m.request_id;
        let scope = from.profile;
        match self.automation_shown(&scope, m.definition_id).await {
            Ok(shown) => {
                answer.success = true;
                answer.definition = shown.summary;
                answer.spec_yaml = Some(shown.spec_yaml);
                answer.spec_json = Some(shown.spec_json);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_runs_get(self: Arc<Self>, from: From<Self>, m: AutomationRunsGetMessage) {
        let mut answer = AutomationRunsResultMessage::new();
        answer.request_id = m.request_id;
        answer.definition_id = m.definition_id;
        let scope = from.profile;
        match self.automation_run_summaries(&scope, m.definition_id).await {
            Ok((runs, truncated)) => {
                answer.success = true;
                answer.runs = Some(runs).filter(|all| !all.is_empty());
                answer.truncated = truncated.then_some(true);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_validate_app(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationValidateMessage,
    ) {
        let mut answer = AutomationValidateResultMessage::new();
        answer.request_id = m.request_id;
        let scope = from.profile;
        let valid = self.automation_validate(&m.definition_yaml, &scope).await;
        answer.success = valid.is_ok();
        answer.error = valid.err().map(|err| err.to_string());
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_schedule_preview_app(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationSchedulePreviewMessage,
    ) {
        let mut answer = AutomationSchedulePreviewResultMessage::new();
        answer.request_id = m.request_id;
        let schedule = ScheduleSpec {
            cron: m.cron,
            at: m.at.unwrap_or_default(),
            time_zone: m.time_zone,
        };
        match self.automation_schedule_preview(schedule).await {
            Ok(times) => {
                answer.success = true;
                answer.times = Some(times).filter(|all| !all.is_empty());
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_apply_app(self: Arc<Self>, from: From<Self>, m: AutomationApplyMessage) {
        let mut answer = AutomationApplyResultMessage::new();
        answer.request_id = m.request_id;
        let (ctx, _limit) = CancelCtx::background().with_timeout(MUTATION_TIMEOUT);
        let edit = AutomationEdit {
            yaml: &m.definition_yaml,
            profile: &from.profile,
            scope: &from.profile,
            expected_id: m.expected_id,
            expected_revision: m.expected_revision,
            launch: Some(LaunchDesktopWrite {
                reference: m.launch_desktop,
                name: m.launch_desktop_name,
                setting: m.launch_desktop_setting,
            }),
            ..AutomationEdit::default()
        };
        match self.automation_apply(&ctx, edit).await {
            Ok(definition) => {
                answer.success = true;
                answer.definition = Some(self.automation_summary(&definition, None).await);
                answer.spec_yaml = definition_yaml(&definition).ok();
            }
            Err(err) => {
                let refusal = err.downcast_ref::<AutomationRefusal>();
                answer.error_code = refusal.map(|refusal| refusal.code.into());
                answer.error = Some(err.to_string());
            }
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_set_enabled_app(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationSetEnabledMessage,
    ) {
        let mut answer = AutomationSetEnabledResultMessage::new();
        answer.request_id = m.request_id;
        let scope = from.profile;
        let (ctx, _limit) = CancelCtx::background().with_timeout(MUTATION_TIMEOUT);
        let set = self.automation_set_enabled(&ctx, &scope, m.definition_id, m.enabled);
        match set.await {
            Ok(definition) => {
                answer.success = true;
                answer.definition = Some(self.automation_summary(&definition, None).await);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_cleanup_app(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationCleanupMessage,
    ) {
        let mut answer = AutomationCleanupResultMessage::new();
        answer.request_id = m.request_id;
        let scope = from.profile;
        let (ctx, _limit) = CancelCtx::background().with_timeout(MUTATION_TIMEOUT);
        match self.clean_automation(&ctx, &scope, m.definition_id).await {
            Ok(done) => {
                let named = |ids: Vec<String>| Some(ids).filter(|ids| !ids.is_empty());
                answer.success = true;
                answer.cleaned = named(done.cleaned);
                answer.kept_dirty = named(done.kept_dirty);
                answer.kept_active = named(done.kept_active);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_run_app(self: Arc<Self>, from: From<Self>, m: AutomationRunMessage) {
        let mut answer = AutomationRunResultMessage::new();
        answer.request_id = Some(m.request_id.clone());
        let scope = from.profile;
        let asked = RunAsked {
            scope: &scope,
            id: m.definition_id,
            request: &m.request_id,
            wait: true,
        };
        let (ctx, input) = (CancelCtx::background(), m.input_json.unwrap_or_default());
        let url = m.pr_url.unwrap_or_default();
        let run = match url.trim() {
            "" => self.run_automation(&ctx, asked, &input).await,
            _ if !input.trim().is_empty() => {
                Err("pr_url and input_json are mutually exclusive".into())
            }
            url => self.run_automation_on_pull_request(&ctx, asked, url).await,
        };
        match run {
            Ok(run) => {
                answer.success = true;
                answer.run = Some(self.asked_run_summary(run).await);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_run_stop_app(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationRunStopMessage,
    ) {
        let mut answer = AutomationRunStopResultMessage::new();
        answer.request_id = m.request_id;
        match self.automation_stop(&from.profile, m.definition_id).await {
            Ok(run) => {
                answer.success = true;
                answer.run = Some(self.asked_run_summary(run).await);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_output_get(
        self: Arc<Self>,
        from: From<Self>,
        m: AutomationOutputGetMessage,
    ) {
        let mut answer = AutomationOutputResultMessage::new();
        answer.request_id = m.request_id;
        let read = self.automation_output(&from.profile, m.definition_id, &m.run_id);
        match read.await {
            Ok((run, output)) => {
                answer.success = true;
                answer.run = Some(self.asked_run_summary(run).await);
                answer.output = Some(output);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn automation_delete_app(self: Arc<Self>, from: From<Self>, m: AutomationDeleteMessage) {
        let mut answer = AutomationDeleteResultMessage::new();
        answer.request_id = m.request_id;
        let scope = from.profile;
        let (ctx, _limit) = CancelCtx::background().with_timeout(MUTATION_TIMEOUT);
        let deleted = self.automation_delete(&ctx, &scope, m.definition_id, SessionID::default());
        let deleted = deleted.await;
        answer.success = deleted.is_ok();
        answer.error = deleted.err().map(|err| err.to_string());
        self.send_to_client(&from.client, &answer);
    }
}
