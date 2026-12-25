use attn_protocol::SessionLedgerEntry;
use attn_store::{NotificationAction, NotificationRecord, NotificationSeverity};

use crate::daemon::Daemon;
use crate::daemon::facts::{NOTIFICATION_CREATED, NOTIFICATION_READ};

const SUPERVISOR_CLOSED: &str = "supervisor_closed";
const RESUME_SESSION: &str = "resume_session";

fn notification_id(session: &str) -> String {
    format!("{SUPERVISOR_CLOSED}:{session}")
}

fn shown_name(entry: &SessionLedgerEntry) -> &str {
    let names = [entry.member_name.as_deref(), Some(&entry.label[..])];
    let named = names.into_iter().flatten().find(|name| !name.is_empty());
    named.unwrap_or("untitled session")
}

impl Daemon {
    /// Tells the user that attn closed an agent by itself, with a way to bring it back.
    #[expect(dead_code, reason = "attn closes no agent by itself yet")]
    pub async fn notify_supervisor_close(&self, session: &str, reason: &str) {
        let Some(entry) = self.store.session_ledger_entry(session).await else {
            return;
        };
        let record = NotificationRecord {
            id: notification_id(session),
            kind: SUPERVISOR_CLOSED.into(),
            severity: NotificationSeverity::Info,
            title: format!("attn closed {}", shown_name(&entry)),
            body: format!("It closed because {reason}. Nothing is lost: Resume brings it back."),
            actions: Some(vec![NotificationAction {
                kind: RESUME_SESSION.into(),
                label: "Resume".into(),
                target_id: session.into(),
            }]),
            source_kind: "session".into(),
            source_id: session.into(),
            profile_id: entry.profile_id,
            ..NotificationRecord::default()
        };
        let raised = self
            .store
            .raise_notification(record, self.clock.now(), NOTIFICATION_CREATED);
        match raised.await {
            Ok((_, true)) => self.announce_committed().await,
            Ok((_, false)) => {}
            Err(err) => self.logf(&format!(
                "notifications: add supervisor-close notification for {session}: {err}"
            )),
        }
    }

    #[expect(dead_code, reason = "reopening a session is not converted")]
    pub async fn resolve_supervisor_close(&self, session: &str) {
        let id = notification_id(session);
        let resolved = self
            .store
            .resolve_notification(&id, self.clock.now(), NOTIFICATION_READ);
        match resolved.await {
            Ok(true) => self.announce_committed().await,
            Ok(false) => {}
            Err(err) => self.logf(&format!(
                "notifications: resolve supervisor-close notification for {session}: {err}"
            )),
        }
    }
}
