use attn_foundation::setting::PROJECTS_DIRECTORY;
use attn_git::git::{Client, canonicalize_path, expand_path, repository_cache_key};
use attn_git::git_executor::{GitLane, GitTask, GitTaskKind};
use attn_git::{Error, disk};
use attn_rt::golang::filepath;
use attn_rt::keyed::KeyedGuard;
use attn_rt::{CancelCtx, files};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub(super) const AUTOMATION_GIT: GitTask = GitTask {
    kind: GitTaskKind::Automation,
    lane: GitLane::Deferred,
};

/// Where the clones of automations were before attn kept one store of a repository.
pub(super) fn pre_store_automation_cache(root: &str, identity: &str) -> String {
    let key = repository_cache_key(identity);
    filepath::join(&[root, "automation", "repos", &key, "repo"])
}

#[methods]
impl Daemon {
    /// Held while attn's own clone of a repository is made or fetched into.
    pub async fn lock_repository_store(&self, identity: &str) -> KeyedGuard<String> {
        self.crew.repository_stores.lock(identity.into()).await
    }

    fn repository_store_path(&self, identity: &str) -> String {
        let root = self.data_root.to_string_lossy();
        filepath::join(&[&root, "repos", &repository_cache_key(identity)])
    }

    pub fn git_https_authorization(&self, host: &str) -> String {
        let client = self.repositories.github.clients.get(host);
        client
            .map(|client| client.git_https_authorization_header())
            .unwrap_or_default()
    }

    /// attn's own clone of a repository, made when there is none. The caller holds the repository's store.
    pub async fn ensure_repository_store(
        &self,
        ctx: &CancelCtx,
        identity: &str,
        authorization: &str,
    ) -> Result<String, Error> {
        let target = &self.repository_store_path(identity);
        let ensured = self
            .repositories
            .git
            .run(ctx, AUTOMATION_GIT, |ctx, client| async move {
                let transport = self.repository_transport(&ctx, &client, identity).await;
                let cloned =
                    client.ensure_managed_clone(&ctx, &transport, target, identity, authorization);
                Ok(cloned.await?.0)
            });
        ensured.await
    }

    /// How git reaches the repository: as the user's own clone does, if there is one.
    pub async fn repository_transport(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        identity: &str,
    ) -> String {
        let personal = self.personal_clone(identity);
        let origin = client.local_clone_origin(ctx, &personal, identity).await;
        origin.unwrap_or_else(|_| format!("https://{identity}.git"))
    }

    pub fn personal_clone(&self, identity: &str) -> String {
        let projects = expand_path(self.setting(&PROJECTS_DIRECTORY).trim());
        filepath::join(&[&projects, filepath::base(identity)])
    }

    pub(super) async fn worktree_belongs_to(
        &self,
        ctx: &CancelCtx,
        worktree: &str,
        main_repo: &str,
    ) -> bool {
        let belongs = self
            .repositories
            .git
            .run(ctx, AUTOMATION_GIT, |ctx, client| async move {
                let looked = worktree.to_string();
                if files::outside(move |fs| disk::stat(fs, &looked))
                    .await
                    .is_err()
                {
                    return Ok(false);
                }
                let found = client.resolve_main_repo_path(&ctx, worktree).await;
                let wanted = main_repo.to_string();
                let same = move |fs: &files::Outside| {
                    canonicalize_path(fs, &found) == canonicalize_path(fs, &wanted)
                };
                Ok(files::outside(same).await)
            });
        belongs.await.unwrap_or(false)
    }
}
