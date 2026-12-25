use std::sync::Arc;

use attn_foundation::setting::PROJECTS_DIRECTORY;
use attn_git::git::{
    ScanRoot, expand_path, forge_sign_in, last_line, parse_remote, read_origin_url,
};
use attn_git::{Error, Result, disk};
use attn_protocol::{
    RepositoryCheckout, RepositoryCloneMessage, RepositoryCloneResult, RepositoryScan,
    RepositoryScanMessage,
};
use attn_rt::files::{self, Fs};
use attn_rt::{CancelCtx, pausepoint};

use super::git_executor::{GitTask, GitTaskKind};
use crate::daemon::{Daemon, Features};
use crate::pausepoints;

/// Go's own number. The deepest clone on the Mac and on ai-sandbox sits 4 levels under ~/projects, and depth 4 reads 320
/// and 894 folders there (plot s-99kvcf F4); depth 2 misses 7 of the Mac's 73 clones.
const PROJECTS_SCAN_DEPTH: usize = 4;

pub const DELEGATION: GitTask = GitTask::interactive(GitTaskKind::Delegation);

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.machine(
        true,
        |d: Arc<Daemon>, _, m: RepositoryScanMessage| async move {
            Ok(d.scan_repositories_here(m).await)
        },
    );
    c.machine(
        false,
        |d: Arc<Daemon>, ctx, m: RepositoryCloneMessage| async move {
            Ok(d.clone_repository_here(&ctx, m).await?)
        },
    );
}

impl Daemon {
    pub async fn scan_repositories_here(&self, asked: RepositoryScanMessage) -> RepositoryScan {
        let projects_directory = expand_path(&self.setting(&PROJECTS_DIRECTORY));
        let projects = ScanRoot {
            path: projects_directory.clone(),
            depth: PROJECTS_SCAN_DEPTH,
        };
        let named = asked.paths.unwrap_or_default().into_iter();
        let named = named.map(|path| ScanRoot {
            path: expand_path(&path),
            depth: 0,
        });
        let roots = std::iter::once(projects).chain(named).collect();
        let found = self.repositories.clones.scan(roots).await;
        let checkouts = found.into_iter().map(|checkout| RepositoryCheckout {
            path: checkout.path,
            main_repo: Some(checkout.main_repo).filter(|path| !path.is_empty()),
            origin: checkout.origin,
            other_remotes: Some(checkout.other_remotes).filter(|remotes| !remotes.is_empty()),
            branch: checkout.branch,
        });
        RepositoryScan {
            checkouts: checkouts.collect(),
            projects_directory,
        }
    }

    pub async fn clone_repository_here(
        &self,
        ctx: &CancelCtx,
        asked: RepositoryCloneMessage,
    ) -> Result<RepositoryCloneResult> {
        let path = &expand_path(&asked.path)[..];
        let (url, identity) = (&asked.url[..], &asked.identity[..]);
        let git = &self.repositories.git;
        if !holds_clone_of(path, identity).await {
            let landing = path.to_string();
            files::outside(move |fs| free_landing_folder(fs, &landing)).await?;
            pausepoint::at(pausepoints::REPOSITORY_CLONE_STARTING).await;
            let cloned = git.run(ctx, DELEGATION, |ctx, client| async move {
                client.clone_personal(&ctx, url, path, identity).await
            });
            if let Err(err) = cloned.await
                && !holds_clone_of(path, identity).await
            {
                let failure = clone_failure(&err.to_string()).to_string();
                let sign_in = forge_sign_in(ctx, url).await;
                return Err(Error::new(format!("{failure}; {sign_in}")));
            }
        }
        let validated = git.run(ctx, DELEGATION, |ctx, client| async move {
            client.validate_local_clone(&ctx, path, identity).await
        });
        Ok(RepositoryCloneResult {
            path: validated.await?,
        })
    }
}

async fn holds_clone_of(path: &str, identity: &str) -> bool {
    let path = path.to_string();
    let origin = files::outside(move |fs| read_origin_url(fs, &path)).await;
    parse_remote(&origin).is_some_and(|held| held.to_string() == identity)
}

/// Removes an empty folder that is in the way, and refuses one that holds something.
fn free_landing_folder(fs: &Fs, path: &str) -> Result<()> {
    let taken = |why: String| {
        let refusal = format!("{path} is taken: {why}; nothing was cloned");
        Err(Error::new(refusal))
    };
    let entries = match disk::read_dir(fs, path) {
        Ok(entries) => entries,
        Err(err) if err.not_found() => return Ok(()),
        Err(err) => return taken(err.to_string()),
    };
    if entries.is_empty() {
        return disk::remove(fs, path);
    }
    let origin = read_origin_url(fs, path);
    if !origin.is_empty() {
        return taken(format!("it holds a clone of {origin}"));
    }
    let names = entries.iter().take(3);
    let names: Vec<_> = names
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    if let [name] = &names[..] {
        return taken(format!("it holds {name}"));
    }
    let (count, names) = (entries.len(), names.join(", "));
    taken(format!("it holds {count} entries, such as {names}"))
}

fn clone_failure(output: &str) -> &str {
    let mut lines = output.split('\n');
    let cause = lines.find_map(|line| line.trim().strip_prefix("fatal: "));
    cause.unwrap_or_else(|| last_line(output))
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_clone_lands_only_where_nothing_is() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name).to_string_lossy().into_owned();
        let free = |path: String| files::run(move |fs| free_landing_folder(fs, &path));
        let refused = |why: Result<()>| why.unwrap_err().to_string();

        free(at("missing")).await.unwrap();
        std::fs::create_dir(at("empty")).unwrap();
        free(at("empty")).await.unwrap();
        assert!(!std::fs::exists(at("empty")).unwrap());

        std::fs::create_dir(at("elsewhere")).unwrap();
        std::os::unix::fs::symlink(at("elsewhere"), at("link")).unwrap();
        free(at("link")).await.unwrap();
        assert!(std::fs::symlink_metadata(at("link")).is_err());
        assert!(std::fs::exists(at("elsewhere")).unwrap());

        std::fs::create_dir(at("one")).unwrap();
        std::fs::write(at("one/b"), "").unwrap();
        let one = at("one");
        let want = format!("{one} is taken: it holds b; nothing was cloned");
        assert_eq!(refused(free(one.clone()).await), want);

        for name in ["a", "d", "c"] {
            std::fs::write(at(&format!("one/{name}")), "").unwrap();
        }
        let want =
            format!("{one} is taken: it holds 4 entries, such as a, b, c; nothing was cloned");
        assert_eq!(refused(free(one).await), want);
        assert!(std::fs::exists(at("one/b")).unwrap());

        let clone = at("clone");
        std::fs::create_dir_all(at("clone/.git")).unwrap();
        let config = "[remote \"origin\"]\n\turl = git@github.com:o/r.git\n";
        std::fs::write(at("clone/.git/config"), config).unwrap();
        let want = format!(
            "{clone} is taken: it holds a clone of git@github.com:o/r.git; nothing was cloned"
        );
        assert_eq!(refused(free(clone).await), want);
    }
}
