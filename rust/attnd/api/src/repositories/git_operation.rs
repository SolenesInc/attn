use crate::prelude::*;
use attnd_base::repositories::git_operation::{GitOperationPayload, RunningGitOperation};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl RunningGitOperation {
    async fn publish(&self, d: &Daemon, fact: &str) {
        let payload = GitOperationPayload {
            operation: Some(self.operation.clone()),
            profiles: self.profiles.clone(),
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "a running git operation is kept in memory"
        )]
        d.publish_fact_with(fact, &self.operation.id, &payload)
            .await;
    }
}
