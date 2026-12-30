use crate::prelude::*;
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_base::repositories::git_operation::{GitOperationPayload, RunningGitOperation};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl RunningGitOperation {
    async fn publish_started(&self, d: &Daemon) {
        let payload = GitOperationPayload {
            operation: Some(self.operation.clone()),
            profiles: self.profiles.clone(),
        };
        d.publish_ephemeral(EphemeralFact::GitOperationStarted {
            id: self.operation.id.clone(),
            payload,
        })
        .await;
    }

    async fn publish_finished(&self, d: &Daemon) {
        let payload = GitOperationPayload {
            operation: Some(self.operation.clone()),
            profiles: self.profiles.clone(),
        };
        d.publish_ephemeral(EphemeralFact::GitOperationFinished {
            id: self.operation.id.clone(),
            payload,
        })
        .await;
    }
}
