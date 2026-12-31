use std::sync::Arc;

use attn_git::checkout::LocalPath;
use attn_rt::CancelCtx;

use crate::registry::Monitor;

impl Monitor {
    pub async fn check_branch(self: &Arc<Self>) {
        let directory = self.lock().directory.clone();
        if directory.is_empty() {
            return;
        }
        let local =
            LocalPath::saved_here(&directory, "session monitor runs on the session's machine");
        let ctx = CancelCtx::background();
        let Ok(mut branch) = self.registry.host.read_branch(&ctx, local.as_str()).await else {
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
