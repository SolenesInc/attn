use attn_git::checkout::Ready;
use attn_harness::Error;
use attn_protocol::NotificationSeverity;
use attn_rt::CancelCtx;
use attn_store::NotificationRecord;
use attn_terminals::ptybackend;
use attn_terminals::ptybackend::{Kind, SharedArtifactRejection, SpawnOptions};

use crate::prelude::*;
use attnd_base::daemon::facts::NOTIFICATION_CREATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const PTY_HOST_REJECTED: &str = "pty_host_rejected";

#[methods]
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

    /// Starts the terminal in the folder, with a run of its own when it has none yet.
    pub async fn spawn_terminal(
        &self,
        ctx: &CancelCtx,
        dir: &Ready,
        mut options: SpawnOptions,
    ) -> Result<(), Error> {
        options.cwd = dir.path().into();
        if options.lifecycle_id.is_empty() {
            options.lifecycle_id = uuid::Uuid::new_v4().to_string();
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "this is the start that takes a Ready"
        )]
        let started = self.backend.spawn(ctx, options).await;
        self.machines.agent_limits.changed.notify_one();
        self.with_shared_host_remedy(started)
    }

    pub async fn require_launchable_host(&self, ctx: &CancelCtx) -> Result<(), Error> {
        self.with_shared_host_remedy(self.backend.require_launchable_host(ctx).await)
    }

    fn with_shared_host_remedy(&self, done: Result<(), ptybackend::Error>) -> Result<(), Error> {
        done.map_err(|err| match err.is(Kind::HostUnavailable) {
            true => format!("{err}. {}", self.shared_host_remedy()).into(),
            false => err.into(),
        })
    }

    pub fn shared_host_remedy(&self) -> &'static str {
        match self.enrollment_status().is_outpost() {
            true => "Update this outpost from its home, which installs attn-pty-host.",
            false => "Reinstall attn to restore attn-pty-host.",
        }
    }
}
