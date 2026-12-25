use std::sync::Arc;

use attn_machine::jobs::Job;
use attn_protocol::{
    Notification, NotificationListMessage, NotificationListResultMessage,
    NotificationMarkReadMessage, NotificationMarkReadResultMessage, NotificationsUpdatedMessage,
};
use attn_rt::golang;
use attn_rt::receive::{Beside, Denied, From, Recovery, Refusal, Rules, own_view, within_profile};
use attn_store::{NotificationRecord, NotificationSeverity, StoreError};
use serde_json::{Map, Value};

use super::ws_tasks::job_subject;
use crate::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ};
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features, fields_of};

pub const NOTIFICATIONS_UPDATED: &str = "notifications_updated";
const TASK_FAILED: &str = "task_failed";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::notification_list,
        Beside,
        own_view(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::notification_mark_read,
        Beside,
        within_profile(|d: &Daemon, profile, m: &NotificationMarkReadMessage| {
            Box::pin(d.require_notification_in_profile(
                profile,
                m.notification_id.as_deref().unwrap_or_default(),
            ))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(Daemon::refuse_notification_mark_read),
            ..Rules::default()
        },
    );
    f.snapshot_also_without_profile(NOTIFICATIONS_UPDATED, Daemon::notifications_updated);
    f.projections.on(["notification.*"], |d, _| async move {
        d.project_snapshot(NOTIFICATIONS_UPDATED).await
    });
}

fn shown(rec: NotificationRecord) -> Notification {
    let read = rec.read_at > NotificationRecord::default().read_at;
    let actions = rec.actions.unwrap_or_default().into_iter();
    let actions: Vec<_> = actions
        .map(|action| attn_protocol::NotificationAction {
            kind: action.kind,
            label: action.label,
            target_id: action.target_id,
        })
        .collect();
    Notification {
        id: rec.id,
        kind: rec.kind,
        severity: rec.severity.as_str().into(),
        title: rec.title,
        body: rec.body,
        detail: rec.detail,
        trigger: rec.trigger,
        impact: rec.impact,
        cause: rec.cause,
        diagnostic: rec.diagnostic,
        actions: Some(actions).filter(|actions| !actions.is_empty()),
        source_kind: rec.source_kind,
        source_id: rec.source_id,
        created_at: golang::rfc3339(rec.created_at),
        read_at: if read {
            golang::rfc3339(rec.read_at)
        } else {
            String::new()
        },
    }
}

fn task_failure_id(job: &Job) -> String {
    let subject = match job_subject(job) {
        subject if subject.is_empty() => job.id.clone(),
        subject => subject,
    };
    format!("{TASK_FAILED}:{}:{subject}", job.kind)
}

/// What every notification of a failed job says, with the words of its kind.
pub fn task_failure(job: &Job, title: String, trigger: &str, impact: &str) -> NotificationRecord {
    let mut detail = job.last_error.clone();
    let diagnostic = job.last_diagnostic.trim();
    if !diagnostic.is_empty() {
        if !detail.is_empty() {
            detail.push_str("\n\nDiagnostic output:\n");
        }
        detail.push_str(diagnostic);
    }
    NotificationRecord {
        kind: TASK_FAILED.into(),
        severity: NotificationSeverity::Warning,
        title,
        body: impact.into(),
        detail,
        trigger: trigger.into(),
        impact: impact.into(),
        cause: job.last_error.clone(),
        diagnostic: job.last_diagnostic.clone(),
        source_kind: "task".into(),
        source_id: job.id.clone(),
        ..NotificationRecord::default()
    }
}

fn unknown_task_failure(job: &Job) -> NotificationRecord {
    task_failure(
        job,
        format!("Background job {} failed", job.kind),
        "A background job reached its final automatic attempt.",
        "The job did not finish. Open Background Tasks to inspect it.",
    )
}

impl Daemon {
    async fn require_notification_in_profile(
        &self,
        selected: &str,
        id: &str,
    ) -> Result<(), Denied> {
        let id = id.trim();
        if id.is_empty() {
            return Ok(());
        }
        match self.store.notification(id).await {
            Ok(Some(found)) if !found.profile_id.is_empty() && found.profile_id != selected => {
                Err(Denied {
                    reason: format!("notification {id} not found"),
                    refusal: None,
                })
            }
            _ => Ok(()),
        }
    }

    fn refuse_notification_mark_read(
        &self,
        client: &Arc<WsClient>,
        m: &NotificationMarkReadMessage,
        refusal: &Refusal,
    ) {
        self.send_to_client(
            client,
            &NotificationMarkReadResultMessage {
                request_id: m.request_id.clone().unwrap_or_default(),
                error: Some(refusal.reason().into()),
                ..NotificationMarkReadResultMessage::new()
            },
        );
    }

    async fn notification_list(self: Arc<Self>, from: From<Self>, m: NotificationListMessage) {
        let store = self.store.for_profile(&from.client.selected_profile());
        let mut answer = NotificationListResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            ..NotificationListResultMessage::new()
        };
        let list = store.notifications().await;
        let unread = store.unread_notification_count().await;
        let critical = store.unread_critical_notifications().await;
        let failed = [
            list.as_ref().err(),
            unread.as_ref().err(),
            critical.as_ref().err(),
        ];
        answer.error = failed
            .into_iter()
            .flatten()
            .next()
            .map(|err| err.to_string());
        answer.success = answer.error.is_none();
        let list = list.unwrap_or_default().into_iter().map(shown);
        answer.notifications = Some(list.collect::<Vec<_>>()).filter(|list| !list.is_empty());
        answer.unread_count = unread.unwrap_or_default();
        let (critical, title) = critical.unwrap_or_default();
        answer.unread_critical_count = critical;
        answer.critical_title = Some(title).filter(|title| !title.is_empty());
        self.send_to_client(&from.client, &answer);
    }

    async fn notification_mark_read(
        self: Arc<Self>,
        from: From<Self>,
        m: NotificationMarkReadMessage,
    ) {
        let profile = from.client.selected_profile();
        let named = m.notification_id.unwrap_or_default();
        let marked = self.mark_notifications_read(&profile, &named).await;
        let mut answer = NotificationMarkReadResultMessage {
            request_id: m.request_id.unwrap_or_default(),
            ..NotificationMarkReadResultMessage::new()
        };
        match &marked {
            Ok((_, unread)) => (answer.success, answer.unread_count) = (true, *unread),
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
        if marked.is_ok_and(|(any, _)| any) {
            self.announce_committed().await;
        }
    }

    /// Marks one read, or all when none is named. Answers whether any was unread, and how many still are.
    async fn mark_notifications_read(
        &self,
        profile: &str,
        named: &str,
    ) -> Result<(bool, i64), StoreError> {
        let (store, now) = (self.store.for_profile(profile), self.clock.wall());
        let any = match named {
            "" => {
                let marked = store.mark_all_notifications_read(now, NOTIFICATION_READ);
                !marked.await?.is_empty()
            }
            id => {
                store
                    .mark_notification_read(id, now, NOTIFICATION_READ)
                    .await?
            }
        };
        Ok((any, store.unread_notification_count().await?))
    }

    pub async fn unread_notifications(&self, profile: &str) -> NotificationsUpdatedMessage {
        let mut message = NotificationsUpdatedMessage::new();
        if let Ok(unread) = self.store.unread_notification_count(profile).await {
            message.unread_count = unread;
        }
        if let Ok((critical, title)) = self.store.unread_critical_notifications(profile).await {
            message.unread_critical_count = critical;
            message.critical_title = Some(title).filter(|title| !title.is_empty());
        }
        message
    }

    async fn notifications_updated(
        self: Arc<Self>,
        profile: String,
    ) -> Result<Map<String, Value>, String> {
        fields_of(&self.unread_notifications(&profile).await)
    }

    pub async fn notify_task_terminal_failure(self: &Arc<Self>, job: &Job) {
        let words = self.features.job_failure_words(self, job).await;
        let mut record = words.unwrap_or_else(|| unknown_task_failure(job));
        record.id = task_failure_id(job);
        let raised = self
            .store
            .raise_notification(record, self.clock.wall(), NOTIFICATION_CREATED);
        match raised.await {
            Ok((_, true)) => self.announce_committed().await,
            Ok((_, false)) => {}
            Err(err) => self.logf(&format!(
                "notifications: add task-failure notification for {}: {err}",
                job.id
            )),
        }
    }

    pub async fn resolve_task_failure(&self, job: &Job) {
        let id = task_failure_id(job);
        let resolved = self
            .store
            .resolve_notification(&id, self.clock.wall(), NOTIFICATION_READ);
        match resolved.await {
            Ok(true) => self.announce_committed().await,
            Ok(false) => {}
            Err(err) => self.logf(&format!(
                "notifications: resolve task-failure notification for {}: {err}",
                job.id
            )),
        }
    }
}
