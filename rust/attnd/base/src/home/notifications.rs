use attn_machine::jobs::Job;
use attn_protocol::NotificationSeverity;
use attn_store::NotificationRecord;

pub const NOTIFICATIONS_UPDATED: &str = "notifications_updated";

pub const TASK_FAILED: &str = "task_failed";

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
