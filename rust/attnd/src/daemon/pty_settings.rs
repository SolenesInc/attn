use std::sync::Arc;

use attn_rt::CancelCtx;
use attn_store::{NotificationRecord, NotificationSeverity};
use attn_terminals::ptybackend::{Error, Kind, SharedArtifactRejection, SpawnOptions};

use super::Daemon;
use super::facts::NOTIFICATION_CREATED;

const PTY_HOST_REJECTED: &str = "pty_host_rejected";

impl Daemon {
    pub async fn handle_shared_artifact_rejected(
        &self,
        rejection: SharedArtifactRejection,
    ) -> Result<(), String> {
        let impact = match rejection.fallback_id.is_empty() {
            true => format!(
                "New terminals cannot start until a working shared host is installed. {}",
                self.shared_host_remedy()
            ),
            false => "New terminals keep using the last shared host build that passed.".into(),
        };
        let notification = NotificationRecord {
            id: format!("{PTY_HOST_REJECTED}:{}", rejection.artifact_id),
            kind: PTY_HOST_REJECTED.into(),
            severity: NotificationSeverity::Warning,
            title: "Shared PTY host update failed its check".into(),
            body: impact.clone(),
            detail: rejection.source,
            trigger: "attn checked a newly installed shared PTY host with a throwaway terminal."
                .into(),
            impact,
            cause: rejection.reason,
            source_kind: "pty_host".into(),
            source_id: rejection.artifact_id,
            ..NotificationRecord::default()
        };
        let ensured = self
            .store
            .ensure_notification(notification, self.clock.wall(), NOTIFICATION_CREATED)
            .await;
        let (_, created) = ensured.map_err(|err| err.to_string())?;
        if created {
            self.announce_committed().await;
        }
        Ok(())
    }

    pub async fn spawn_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        options: SpawnOptions,
    ) -> Result<(), String> {
        let spawned = self.backend.spawn(ctx, options).await;
        spawned.map_err(|err| self.with_shared_host_remedy(&err))
    }

    fn with_shared_host_remedy(&self, err: &Error) -> String {
        match err.is(Kind::HostUnavailable) {
            true => format!("{err}. {}", self.shared_host_remedy()),
            false => err.to_string(),
        }
    }

    fn shared_host_remedy(&self) -> &'static str {
        match self.enrollment_status().is_outpost() {
            true => "Update this outpost from its home, which installs attn-pty-host.",
            false => "Reinstall attn to restore attn-pty-host.",
        }
    }
}
