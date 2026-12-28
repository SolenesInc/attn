use std::sync::Arc;

use attn_machine::jobs::Job;
use attn_protocol::{
    Task, TaskListMessage, TaskListResultMessage, TaskRetryMessage, TaskRetryResultMessage,
    TasksChangedMessage,
};
use attn_rt::bus::Event;
use attn_rt::golang;
use attn_rt::receive::{Beside, Denied, From, Recovery, Refusal, Rules, own_view, within_profile};
use serde_json::{Map, json};

use crate::prelude::*;
use attnd_base::conversations::conversation_keep::CONVERSATION_KEEP_KIND;
use attnd_base::crew::crew_jobs::{self, is_crew_job};
use attnd_base::daemon::facts::TASK_CHANGED;
use attnd_base::delegation::delegation_failed::{self, KIND as DELEGATION_FAILED_KIND};
use attnd_base::documents::doc_conversion::{self, KIND as DOCUMENT_CONVERSION_KIND};
use attnd_base::home::ws_tasks::{JobOwners, job_subject};
use attnd_base::monitor::activity::KIND as SESSION_ACTIVITY_KIND;
use attnd_base::monitor::title::KIND as SESSION_TITLE_KIND;
use attnd_base::repositories::launch_worktree::{self, DROPPED_KIND as LAUNCH_DROPPED_KIND};
use attnd_base::repositories::session_pull_request_refresh::SETTLE_KIND as SESSION_PULL_REQUEST_SETTLE_KIND;
use attnd_base::repositories::worktree_removed::{self, KIND as WORKTREE_REMOVED_KIND};
use attnd_base::sessions::session_exit::KIND as SESSION_EXITED_KIND;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const TASKS_CHANGED: &str = "tasks_changed";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::task_list,
        Beside,
        own_view(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::task_retry,
        Beside,
        within_profile(|d: &Daemon, profile, m: &TaskRetryMessage| {
            Box::pin(d.require_task_in_profile(profile, &m.task_id))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_task_retry),
            ..Rules::default()
        },
    );
    f.snapshot(TASKS_CHANGED, |_, _| async { Ok(Map::new()) });
    f.projections.on([TASK_CHANGED], |d, event| async move {
        d.project_tasks_changed(&event).await
    });
}

fn is_profile_owned(job: &Job) -> bool {
    match job.kind.as_str() {
        SESSION_ACTIVITY_KIND
        | SESSION_TITLE_KIND
        | SESSION_PULL_REQUEST_SETTLE_KIND
        | DOCUMENT_CONVERSION_KIND
        | SESSION_EXITED_KIND
        | LAUNCH_DROPPED_KIND => true,
        CONVERSATION_KEEP_KIND => !matches!(job.unique_key.as_str(), "" | "all"),
        WORKTREE_REMOVED_KIND => !worktree_removed::profiles_of(job).is_empty(),
        DELEGATION_FAILED_KIND => true,
        kind => is_crew_job(kind),
    }
}

fn shown(job: &Job) -> Task {
    let said = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
    Task {
        id: job.id.clone(),
        kind: job.kind.clone(),
        subject: job_subject(job),
        state: job.state.as_str().into(),
        attempts: job.attempts,
        next_attempt_at: golang::rfc3339(job.scheduled_at),
        created_at: golang::rfc3339(job.created_at),
        updated_at: golang::rfc3339(job.updated_at),
        last_error: said(&job.last_error),
        last_diagnostic: said(&job.last_diagnostic),
    }
}

#[methods]
impl Daemon {
    pub async fn job_owners(&self, job: &Job) -> JobOwners {
        JobOwners {
            profiles: self.job_target_profiles(job).await,
            profile_owned: is_profile_owned(job),
        }
    }

    async fn job_target_profiles(&self, job: &Job) -> Vec<String> {
        match job.kind.as_str() {
            SESSION_ACTIVITY_KIND | SESSION_TITLE_KIND | SESSION_EXITED_KIND => {
                let subject = job_subject(job);
                let subject = subject.trim();
                match self.session_profile_owner(subject).await {
                    owner if owner.is_empty() => self
                        .monitor_profile_owner(job, subject)
                        .into_iter()
                        .collect(),
                    owner => vec![owner],
                }
            }
            SESSION_PULL_REQUEST_SETTLE_KIND => {
                self.pull_request_watch_profiles(&job.unique_key).await
            }
            CONVERSATION_KEEP_KIND if is_profile_owned(job) => vec![job.unique_key.clone()],
            WORKTREE_REMOVED_KIND => worktree_removed::profiles_of(job),
            DOCUMENT_CONVERSION_KIND => vec![doc_conversion::profile_of(job)],
            LAUNCH_DROPPED_KIND => launch_worktree::profiles_of_dropped(job),
            kind if is_crew_job(kind) => crew_jobs::profiles_of(job),
            DELEGATION_FAILED_KIND => vec![delegation_failed::profile_of(job)],
            _ => Vec::new(),
        }
    }

    async fn job_visible_to_profile(&self, job: &Job, profile: &str) -> bool {
        if profile.is_empty() {
            return true;
        }
        let owners = self.job_owners(job).await;
        if owners.profiles.is_empty() {
            return !owners.profile_owned;
        }
        owners.profiles.iter().any(|owner| owner == profile)
    }

    async fn require_task_in_profile(&self, selected: &str, id: &str) -> Result<(), Denied> {
        let id = id.trim();
        let Some(runner) = self.jobs.runner() else {
            return Ok(());
        };
        match runner.get(id).await {
            Ok(Some(job)) if !self.job_visible_to_profile(&job, selected).await => Err(Denied {
                reason: format!("task {id} belongs to another profile"),
                refusal: None,
            }),
            _ => Ok(()),
        }
    }

    fn refuse_task_retry(&self, client: &Arc<WsClient>, m: &TaskRetryMessage, refusal: &Refusal) {
        self.send_to_client(
            client,
            &TaskRetryResultMessage {
                request_id: m.request_id.clone().unwrap_or_default(),
                error: Some(refusal.reason().into()),
                ..TaskRetryResultMessage::new()
            },
        );
    }

    async fn task_list(self: Arc<Self>, from: From<Self>, m: TaskListMessage) {
        let mut answer = TaskListResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            success: true,
            ..TaskListResultMessage::new()
        };
        if let Some(runner) = self.jobs.runner() {
            match runner.list().await {
                Ok(jobs) => {
                    let whole_machine =
                        from.client.machine_link || self.enrollment_status().is_outpost();
                    let selected = match whole_machine {
                        true => String::new(),
                        false => from.profile,
                    };
                    let mut tasks = Vec::new();
                    for job in &jobs {
                        if self.job_visible_to_profile(job, &selected).await {
                            tasks.push(shown(job));
                        }
                    }
                    answer.tasks = Some(tasks).filter(|tasks| !tasks.is_empty());
                }
                Err(err) => {
                    (answer.success, answer.error) = (false, Some(err));
                }
            }
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn task_retry(self: Arc<Self>, from: From<Self>, m: TaskRetryMessage) {
        let mut answer = TaskRetryResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            ..TaskRetryResultMessage::new()
        };
        match self.jobs.runner() {
            None => answer.error = Some("task runner unavailable".into()),
            Some(runner) => match runner.retry(&m.task_id).await {
                Ok(job) => (answer.success, answer.task) = (true, job.as_ref().map(shown)),
                Err(err) => answer.error = Some(err.to_string()),
            },
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn project_tasks_changed(self: &Arc<Self>, event: &Event) {
        if self.enrollment_status().is_outpost() {
            return self.project_snapshot(TASKS_CHANGED).await;
        }
        let mut owners: JobOwners = event.decode().unwrap_or_default();
        if owners.profiles.is_empty()
            && !event.subject.is_empty()
            && let Some(runner) = self.jobs.runner()
            && let Ok(Some(job)) = runner.get(&event.subject).await
        {
            let now = self.job_owners(&job).await;
            owners.profiles = now.profiles;
            owners.profile_owned |= now.profile_owned;
        }
        for profile in &owners.profiles {
            let (d, profile) = (Arc::downgrade(self), profile.clone());
            let key = format!("{TASKS_CHANGED}:{profile}");
            let send = move || async move {
                if let Some(d) = d.upgrade() {
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "it is a projection: the fact came first"
                    )]
                    d.publish_to_profile(&profile, &json!(TasksChangedMessage::new()));
                }
            };
            self.snapshots.send(&key, send).await;
        }
        if owners.profiles.is_empty() && !owners.profile_owned {
            self.project_snapshot(TASKS_CHANGED).await;
        }
    }
}
