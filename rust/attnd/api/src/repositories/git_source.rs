use std::ffi::OsString;
use std::sync::Arc;

use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_modules::git_source::{CloneGit, Cloned};
use attn_rt::CancelCtx;

use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub fn git_source_cloner(self: &Arc<Self>) -> CloneGit {
        let d = self.clone();
        Arc::new(move |ctx, source, target, git_ref, env| {
            let d = d.clone();
            let env = env
                .unwrap_or_default()
                .iter()
                .filter_map(|entry| entry.split_once('='))
                .map(|(name, value)| (OsString::from(name), OsString::from(value)))
                .collect();
            Box::pin(async move {
                d.clone_git_repository(&ctx, &source, &target, git_ref.as_deref(), env)
                    .await
            })
        })
    }

    async fn clone_git_repository(
        &self,
        ctx: &CancelCtx,
        source: &str,
        target: &str,
        git_ref: Option<&str>,
        env: Vec<(OsString, OsString)>,
    ) -> Cloned {
        let task = GitTask::interactive(GitTaskKind::PluginInstall);
        let mut printed = Vec::new();
        let output = &mut printed;
        let git = &self.repositories.git;
        let cloned = git.run(ctx, task, |ctx, client| async move {
            match client
                .clone_depth_one(&ctx, source, target, git_ref, env)
                .await
            {
                Ok(all) => *output = all,
                Err(failed) => {
                    *output = failed.output;
                    return Err(failed.error);
                }
            }
            Ok(())
        });
        let cloned = cloned.await.map_err(|err| err.to_string());
        (printed, cloned)
    }
}
