use std::sync::Arc;

use attn_rt::CancelCtx;

use crate::registry::Monitor;

impl Monitor {
    pub async fn check_branch(self: &Arc<Self>) {
        let directory = self.lock().directory.clone();
        if directory.is_empty() {
            return;
        }
        let ctx = CancelCtx::background();
        let Ok(mut branch) = self
            .registry
            .host
            .read_branch(&ctx, directory.as_unverified_str())
            .await
        else {
            return;
        };
        let view = {
            let mut locked = self.lock();
            branch.origin.clone_from(&locked.branch.origin);
            if locked.branch == branch {
                return;
            }
            locked.branch = branch;
            locked.view()
        };
        self.publish(view).await;
    }
}
