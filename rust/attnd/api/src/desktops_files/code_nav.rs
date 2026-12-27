use std::sync::Weak;
use std::time::Duration;

use attn_network::codenav;
use attn_network::codenav::{Definitions, Key, Worktree};
use attn_rt::clock::FuncTimer;
use attn_rt::{BoxFuture, CancelCtx, Clock, Lifetime};

use crate::prelude::*;
use attnd_base::desktops_files::code_nav::{CODE_NAV_IDLE_STOP_TIMER, STOPPED};
use attnd_base::desktops_files::review::REVIEW;
use attnd_state::daemon::Daemon;

pub struct Host {
    pub d: Weak<Daemon>,
    pub clock: Clock,
}

impl codenav::Host for Host {
    fn definitions(&self, repository: &str) -> BoxFuture<Definitions> {
        let (d, repository) = (self.d.upgrade(), repository.to_owned());
        Box::pin(async move {
            match d {
                Some(d) => d.code_nav_definitions(&repository).await,
                None => Definitions::default(),
            }
        })
    }

    fn inputs(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        globs: &[String],
    ) -> BoxFuture<Result<Vec<String>, String>> {
        let (d, ctx) = (self.d.upgrade(), ctx.clone());
        let (folder, globs) = (folder.to_owned(), globs.to_vec());
        Box::pin(async move {
            let d = d.ok_or(STOPPED)?;
            let listing = d
                .repositories
                .git
                .run(&ctx, REVIEW, |ctx, client| async move {
                    let globs: Vec<&str> = globs.iter().map(String::as_str).collect();
                    client.list_files_matching(&ctx, &folder, &globs).await
                });
            let files = listing.await.map_err(|err| err.to_string())?;
            Ok(files.iter().map(ToString::to_string).collect())
        })
    }

    fn worktree(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        since: &str,
    ) -> BoxFuture<Result<Worktree, String>> {
        let (d, ctx) = (self.d.upgrade(), ctx.clone());
        let (folder, since) = (folder.to_owned(), since.to_owned());
        Box::pin(async move {
            let d = d.ok_or(STOPPED)?;
            let looking = d
                .repositories
                .git
                .run(&ctx, REVIEW, |ctx, client| async move {
                    client.worktree_changes_since(&ctx, &folder, &since).await
                });
            let changes = looking.await.map_err(|err| err.to_string())?;
            let named = |paths: Vec<std::path::PathBuf>| {
                let paths = paths.iter().map(|path| path.to_string_lossy().into_owned());
                paths.collect()
            };
            Ok(Worktree {
                head: changes.head,
                dirty: named(changes.dirty),
                moved: named(changes.moved),
            })
        })
    }

    fn idle_stop(&self, work: Box<dyn FnOnce() -> BoxFuture<()> + Send>) -> FuncTimer {
        let (life, after) = match self.d.upgrade() {
            Some(d) => (d.life.clone(), d.code_nav_idle_stop()),
            None => (Lifetime::new(), Duration::ZERO),
        };
        life.after_func(&self.clock, CODE_NAV_IDLE_STOP_TIMER, after, work)
    }

    fn changed(&self, _: &Key, documents: Vec<String>) {
        let Some(d) = self.d.upgrade() else { return };
        d.clone().life.go("codeNavChanged", async move {
            let changed = d.desktops_files.tile_documents.bump(&documents).await;
            d.report_tile_documents(changed).await;
        });
    }

    fn logf(&self, line: &str) {
        if let Some(d) = self.d.upgrade() {
            d.logf(line);
        }
    }
}
