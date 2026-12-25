use std::collections::HashMap;
use std::sync::Arc;

use attn_git::git::{Client, canonicalize_path};
use attn_git::{Cause, Error, Result, disk};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{SAVED_CHECKOUT_RESTORING, SavedCheckout};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use super::git_executor::{GitExecutor, GitTask};
use crate::daemon::Daemon;
use crate::pausepoints::{WORKTREE_CLAIM_AWAITED, WORKTREE_RETURN_AWAITED};

/// Go's unfinishedCheckoutError, by name.
pub const UNFINISHED_CHECKOUT: &str = "unfinished checkout";
/// Go's errCheckoutLeaseRequired, by name.
pub const LEASE_REQUIRED: &str = "checkout lease required";

pub fn unfinished(why: String) -> Error {
    Error::caused(why, Cause::Named(UNFINISHED_CHECKOUT))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaseKind {
    Shared,
    Creating,
    Removing,
    Restoring,
    Discarding,
    Settling,
}

impl LeaseKind {
    fn exclusive(self) -> bool {
        self != LeaseKind::Shared
    }

    fn doing(self) -> &'static str {
        match self {
            LeaseKind::Shared => "a session is starting in it now",
            LeaseKind::Creating => "attn is creating it now",
            LeaseKind::Removing => "attn is removing it now",
            LeaseKind::Restoring => "attn is putting it back now",
            LeaseKind::Discarding => "attn is discarding what it saved of it now",
            LeaseKind::Settling => "attn is settling what the last daemon left of it now",
        }
    }
}

/// What a lease is about: one or two folders, and a branch of a repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CheckoutKey {
    pub path: String,
    pub extra_path: String,
    pub main_repo: String,
    pub branch: String,
}

/// A folder that the user names, as git and attn's tables name it.
pub async fn canonical(path: &str) -> String {
    let path = path.to_string();
    files::outside(move |fs| canonicalize_path(fs, &path)).await
}

impl CheckoutKey {
    pub fn at(path: impl Into<String>) -> CheckoutKey {
        CheckoutKey {
            path: path.into(),
            ..CheckoutKey::default()
        }
    }

    pub fn of(path: &str, main_repo: &str, branch: &str) -> CheckoutKey {
        CheckoutKey {
            path: path.into(),
            main_repo: main_repo.into(),
            branch: branch.into(),
            ..CheckoutKey::default()
        }
    }

    pub async fn normalized(self) -> CheckoutKey {
        files::outside(move |fs| self.normalize(fs)).await
    }

    fn normalize(mut self, fs: &Fs) -> CheckoutKey {
        for path in [&mut self.path, &mut self.extra_path, &mut self.main_repo] {
            let named = path.trim();
            if !named.is_empty() {
                *path = canonicalize_path(fs, named);
            }
        }
        if self.extra_path == self.path {
            self.extra_path.clear();
        }
        self.branch = self.branch.trim().into();
        self
    }

    pub async fn merged(&self, other: CheckoutKey) -> CheckoutKey {
        self.merge(other.normalized().await)
    }

    /// Both keys are normalized.
    fn merge(&self, other: CheckoutKey) -> CheckoutKey {
        let mut out = self.clone();
        if !other.path.is_empty() && other.path != out.path {
            if other.path == out.extra_path {
                std::mem::swap(&mut out.path, &mut out.extra_path);
            } else {
                if !out.path.is_empty() && out.extra_path.is_empty() {
                    out.extra_path = std::mem::take(&mut out.path);
                }
                out.path = other.path;
            }
        }
        if !other.extra_path.is_empty() && other.extra_path != out.path {
            out.extra_path = other.extra_path;
        }
        if !other.main_repo.is_empty() {
            out.main_repo = other.main_repo;
        }
        if !other.branch.is_empty() {
            out.branch = other.branch;
        }
        out
    }

    fn covers_path(&self, dir: &str) -> Option<&str> {
        let roots = [&self.path, &self.extra_path];
        let root = roots.into_iter().find(|root| path_at_or_below(dir, root));
        root.map(String::as_str)
    }

    /// The folder of this key that covers the other's, or else its own.
    fn root_for(&self, other: &CheckoutKey) -> String {
        self.covers_path(&other.path).unwrap_or(&self.path).into()
    }

    fn conflicts(&self, other: &CheckoutKey) -> bool {
        let paths = |key: &CheckoutKey| [key.path.clone(), key.extra_path.clone()];
        let theirs = paths(other);
        paths(self)
            .iter()
            .any(|mine| theirs.iter().any(|their| paths_conflict(mine, their)))
            || (self.names_branch()
                && self.main_repo == other.main_repo
                && self.branch == other.branch)
    }

    fn names_branch(&self) -> bool {
        !self.main_repo.is_empty() && !self.branch.is_empty()
    }
}

fn paths_conflict(a: &str, b: &str) -> bool {
    path_at_or_below(a, b) || path_at_or_below(b, a)
}

pub fn path_at_or_below(dir: &str, root: &str) -> bool {
    if dir.is_empty() || root.is_empty() {
        return false;
    }
    let Some(below) = dir.strip_prefix(root) else {
        return false;
    };
    below.is_empty() || root == "/" || below.starts_with('/')
}

struct Held {
    id: u64,
    key: CheckoutKey,
    kind: LeaseKind,
    settling_restore: bool,
    done: CancellationToken,
}

impl Held {
    fn puts_back(&self) -> bool {
        self.kind == LeaseKind::Restoring
            || (self.kind == LeaseKind::Settling && self.settling_restore)
    }
}

/// Who is making, using or removing which checkout. Two leases that conflict are never held together, unless both are
/// shared.
#[derive(Default)]
pub struct CheckoutCoordinator(Mutex<Leases>);

#[derive(Default)]
struct Leases {
    next: u64,
    held: Vec<Held>,
    leftovers: HashMap<String, SavedCheckout>,
}

impl Leases {
    fn blocker(&self, key: &CheckoutKey, ignore: Option<u64>) -> Option<CancellationToken> {
        let mut others = self.held.iter().filter(|held| Some(held.id) != ignore);
        let blocker = others.find(|held| held.key.conflicts(key));
        blocker.map(|held| held.done.clone())
    }

    fn of(&mut self, id: u64) -> Option<&mut Held> {
        self.held.iter_mut().find(|held| held.id == id)
    }

    fn take(&mut self, id: u64) -> Option<Held> {
        let at = self.held.iter().position(|held| held.id == id)?;
        Some(self.held.remove(at))
    }

    fn add(&mut self, key: CheckoutKey, kind: LeaseKind, settling_restore: bool) -> u64 {
        self.next += 1;
        self.held.push(Held {
            id: self.next,
            key,
            kind,
            settling_restore,
            done: CancellationToken::new(),
        });
        self.next
    }
}

/// Held until it is dropped.
#[must_use = "dropping it lets others have the checkout"]
pub struct CheckoutLease {
    of: Arc<CheckoutCoordinator>,
    id: u64,
}

impl Drop for CheckoutLease {
    fn drop(&mut self) {
        let held = self.of.0.lock().take(self.id);
        if let Some(held) = held {
            held.done.cancel();
        }
    }
}

impl CheckoutLease {
    async fn active_exclusive_covering(&self, target: &CheckoutKey) -> bool {
        let target = target.clone().normalized().await;
        if target.path.is_empty() && !target.names_branch() {
            return false;
        }
        let mut leases = self.of.0.lock();
        let Some(held) = leases.of(self.id) else {
            return false;
        };
        let covers = |path: &str| path.is_empty() || held.key.covers_path(path).is_some();
        held.kind.exclusive()
            && covers(&target.path)
            && covers(&target.extra_path)
            && (!target.names_branch()
                || (held.key.main_repo == target.main_repo && held.key.branch == target.branch))
    }

    pub fn set_kind(&self, kind: LeaseKind) {
        if let Some(held) = self.of.0.lock().of(self.id) {
            held.kind = kind;
        }
    }

    /// Makes the lease cover `next` too. True when it had to wait: it was given up meanwhile, so whatever was checked under
    /// it has to be checked again. After an error the lease is gone.
    pub async fn expand(&mut self, ctx: &CancelCtx, next: CheckoutKey) -> Result<bool> {
        let next = next.normalized().await;
        let (expanded, given_up, mut blocker) = {
            let mut leases = self.of.0.lock();
            let Some(held) = leases.of(self.id) else {
                return Ok(false);
            };
            let expanded = held.key.merge(next);
            if expanded == held.key {
                return Ok(false);
            }
            let Some(blocker) = leases.blocker(&expanded, Some(self.id)) else {
                if let Some(held) = leases.of(self.id) {
                    held.key = expanded;
                }
                return Ok(false);
            };
            let Some(given_up) = leases.take(self.id) else {
                return Ok(false);
            };
            (expanded, given_up, blocker)
        };
        given_up.done.cancel();
        loop {
            pausepoint::at(WORKTREE_CLAIM_AWAITED).await;
            ctx.wait(blocker.cancelled()).await.map_err(Error::ended)?;
            let mut leases = self.of.0.lock();
            match leases.blocker(&expanded, None) {
                Some(next) => blocker = next,
                None => {
                    self.id = leases.add(expanded, given_up.kind, given_up.settling_restore);
                    return Ok(true);
                }
            }
        }
    }
}

enum SharedBlock {
    Refused(String),
    Until(CancellationToken, LeaseKind),
}

impl CheckoutCoordinator {
    pub async fn acquire_exclusive(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        key: CheckoutKey,
        kind: LeaseKind,
    ) -> Result<CheckoutLease> {
        self.acquire(ctx, key, kind, false).await
    }

    pub async fn acquire_settling(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        row: &SavedCheckout,
    ) -> Result<CheckoutLease> {
        let key = CheckoutKey::of(&row.path, &row.main_repo, &row.branch);
        let restore = row.phase == SAVED_CHECKOUT_RESTORING;
        self.acquire(ctx, key, LeaseKind::Settling, restore).await
    }

    async fn acquire(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        key: CheckoutKey,
        kind: LeaseKind,
        settling_restore: bool,
    ) -> Result<CheckoutLease> {
        let key = key.normalized().await;
        loop {
            let blocker = {
                let mut leases = self.0.lock();
                match leases.blocker(&key, None) {
                    Some(blocker) => blocker,
                    None => {
                        let id = leases.add(key, kind, settling_restore);
                        return Ok(self.lease(id));
                    }
                }
            };
            pausepoint::at(WORKTREE_CLAIM_AWAITED).await;
            ctx.wait(blocker.cancelled()).await.map_err(Error::ended)?;
        }
    }

    fn lease(self: &Arc<Self>, id: u64) -> CheckoutLease {
        CheckoutLease {
            of: self.clone(),
            id,
        }
    }

    /// None for a key that names neither a folder nor a branch.
    pub async fn acquire_shared(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        key: CheckoutKey,
    ) -> Result<Option<CheckoutLease>> {
        let key = key.normalized().await;
        if key.path.is_empty() && !key.names_branch() {
            return Ok(None);
        }
        loop {
            let blocked = {
                let mut leases = self.0.lock();
                match leases.blocks_shared(&key) {
                    Some(blocked) => blocked,
                    None => {
                        let id = leases.add(key, LeaseKind::Shared, false);
                        return Ok(Some(self.lease(id)));
                    }
                }
            };
            let (blocker, kind) = match blocked {
                SharedBlock::Refused(why) => return Err(unfinished(why)),
                SharedBlock::Until(blocker, kind) => (blocker, kind),
            };
            if matches!(kind, LeaseKind::Restoring | LeaseKind::Settling) {
                pausepoint::at(WORKTREE_RETURN_AWAITED).await;
            }
            ctx.wait(blocker.cancelled()).await.map_err(Error::ended)?;
        }
    }

    /// Ends when the checkout that holds the folder is put back.
    pub async fn covering_restore(&self, dir: &str) -> Option<CancellationToken> {
        let dir = canonical(dir).await;
        let leases = self.0.lock();
        let mut held = leases.held.iter();
        let found = held.find(|held| held.key.covers_path(&dir).is_some() && held.puts_back());
        found.map(|held| held.done.clone())
    }

    async fn root_held_for(&self, key: CheckoutKey, kind: LeaseKind) -> Option<String> {
        let key = key.normalized().await;
        let leases = self.0.lock();
        let mut held = leases.held.iter();
        let found = held.find(|held| held.kind == kind && held.key.conflicts(&key));
        found.map(|held| held.key.root_for(&key))
    }

    pub async fn covering_settling(&self, key: CheckoutKey) -> Option<String> {
        self.root_held_for(key, LeaseKind::Settling).await
    }

    pub async fn covering_removing(&self, key: CheckoutKey) -> Option<String> {
        self.root_held_for(key, LeaseKind::Removing).await
    }

    /// What is done with the checkout now, by anyone but the holder of `ignore`.
    pub async fn covering(
        &self,
        key: CheckoutKey,
        ignore: Option<&CheckoutLease>,
    ) -> Option<&'static str> {
        let key = key.normalized().await;
        let ignore = ignore.map(|lease| lease.id);
        let leases = self.0.lock();
        let mut others = leases.held.iter().filter(|held| Some(held.id) != ignore);
        let found = others.find(|held| held.key.conflicts(&key));
        found.map(|held| held.kind.doing())
    }

    pub async fn await_restore(&self, ctx: &CancelCtx, key: CheckoutKey) -> Result<()> {
        let key = key.normalized().await;
        loop {
            let (done, puts_back) = {
                let leases = self.0.lock();
                let mut held = leases.held.iter();
                let found = held.find(|held| {
                    held.key.conflicts(&key)
                        && (held.puts_back() || held.kind == LeaseKind::Creating)
                });
                let Some(found) = found else { return Ok(()) };
                (found.done.clone(), found.puts_back())
            };
            if puts_back {
                pausepoint::at(WORKTREE_RETURN_AWAITED).await;
            }
            ctx.wait(done.cancelled()).await.map_err(Error::ended)?;
        }
    }

    /// What the last daemon was saving or putting back when it ended.
    pub fn claim_leftovers(&self, rows: Vec<SavedCheckout>) {
        let rows = rows.into_iter().map(|row| (row.generation.clone(), row));
        self.0.lock().leftovers = rows.collect();
    }

    pub fn holds_leftover(&self, generation: &str) -> bool {
        self.0.lock().leftovers.contains_key(generation)
    }

    pub fn leftover_settled(&self, generation: &str) {
        self.0.lock().leftovers.remove(generation);
    }
}

impl Leases {
    fn blocks_shared(&self, key: &CheckoutKey) -> Option<SharedBlock> {
        let mut held = self.held.iter();
        let held = held.find(|held| held.kind.exclusive() && held.key.conflicts(key))?;
        let root = held.key.root_for(key);
        Some(match held.kind {
            LeaseKind::Removing => SharedBlock::Refused(format!(
                "removing {root} has not finished; if no delete is still running, delete the worktree again to finish it"
            )),
            LeaseKind::Settling if !held.settling_restore => SharedBlock::Refused(format!(
                "attn is still settling what the last daemon left of {root}; try again shortly"
            )),
            kind => SharedBlock::Until(held.done.clone(), kind),
        })
    }
}

/// Runs git that changes a checkout, for the holder of an exclusive lease that covers it.
pub async fn checkout_mutation<T, F: Future<Output = Result<T>> + Send>(
    git: &GitExecutor,
    ctx: &CancelCtx,
    lease: Option<&CheckoutLease>,
    target: &CheckoutKey,
    task: GitTask,
    run: impl FnOnce(CancelCtx, Client) -> F,
) -> Result<T> {
    let covered = match lease {
        Some(lease) => lease.active_exclusive_covering(target).await,
        None => false,
    };
    if !covered {
        return Err(Error::caused(
            "checkout mutation requires an active exclusive checkout lease",
            Cause::Named(LEASE_REQUIRED),
        ));
    }
    git.run(ctx, task, run).await
}

/// The longest folder of the rows that holds `canon`, with its repository and branch. The first of two that are the same.
async fn deepest_holding(
    canon: &str,
    rows: Vec<(String, String, String)>,
) -> Option<(String, String)> {
    let canon = canon.to_string();
    files::outside(move |fs| {
        let mut best = (0, None);
        for (path, main_repo, branch) in rows {
            let root = canonicalize_path(fs, &path);
            if root.len() > best.0 && path_at_or_below(&canon, &root) {
                best = (root.len(), Some((main_repo, branch)));
            }
        }
        best.1
    })
    .await
}

impl Daemon {
    pub async fn checkout_key_for_path(&self, path: &str) -> CheckoutKey {
        let canon = canonical(path.trim()).await;
        if canon.is_empty() {
            return CheckoutKey::default();
        }
        let key =
            |(main_repo, branch): (String, String)| CheckoutKey::of(&canon, &main_repo, &branch);
        if let Some(wt) = self.store.worktree(&canon).await {
            return key((wt.main_repo, wt.branch));
        }
        let listed = self.store.worktrees().await.into_iter();
        let listed = listed.map(|wt| (wt.path, wt.main_repo, wt.branch));
        if let Some(found) = deepest_holding(&canon, listed.collect()).await {
            return key(found);
        }
        let named = |rows: Vec<SavedCheckout>| {
            let rows = rows.into_iter();
            rows.map(|row| (row.path, row.main_repo, row.branch))
                .collect::<Vec<_>>()
        };
        let saved = self.store.saved_checkouts_for("", &canon, "").await;
        for (path, main_repo, branch) in named(saved.unwrap_or_default()) {
            if canonical(&path).await == canon {
                return key((main_repo, branch));
            }
        }
        let unsettled = self.store.unsettled_saved_checkouts().await;
        let unsettled = named(unsettled.unwrap_or_default());
        match deepest_holding(&canon, unsettled).await {
            Some(found) => key(found),
            None => CheckoutKey::at(canon),
        }
    }

    pub async fn shared_checkout_key(&self, ctx: &CancelCtx, dir: &str) -> CheckoutKey {
        let canon = canonical(dir.trim()).await;
        if canon.is_empty() {
            return CheckoutKey::default();
        }
        let (looked, asked) = (canon.clone(), ctx.clone());
        let on_disk = files::outside(move |fs| quick_checkout_branch(fs, &asked, &looked)).await;
        match on_disk {
            Some((main_repo, branch)) => CheckoutKey::of(&canon, &main_repo, &branch),
            None => self.checkout_key_for_path(&canon).await,
        }
    }
}

fn not_empty(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

fn below(root: &str, path: &str) -> String {
    match filepath::is_abs(path) {
        true => filepath::clean(path),
        false => filepath::join(&[root, path]),
    }
}

/// The git folder of the checkout at `root` and the one of its repository.
fn git_dirs(fs: &Fs, root: &str, git_path: &str, is_dir: bool) -> Option<(String, String)> {
    if is_dir {
        let head = disk::lstat(fs, filepath::join(&[git_path, "HEAD"])).ok()?;
        return head.is_file().then(|| (git_path.into(), git_path.into()));
    }
    let link = disk::read_text(fs, git_path).ok()?;
    let git_dir = below(root, not_empty(link.trim().strip_prefix("gitdir: ")?)?);
    let common_dir = match disk::read_text(fs, filepath::join(&[&git_dir, "commondir"])) {
        Ok(common) => below(&git_dir, not_empty(&common)?),
        Err(_) => {
            let holder = filepath::dir(&git_dir);
            if filepath::base(&holder) != "worktrees" {
                return None;
            }
            filepath::dir(&holder)
        }
    };
    Some((git_dir, common_dir))
}

/// The repository and the branch of the checkout that holds a folder, from its files alone.
fn quick_checkout_branch(fs: &Fs, ctx: &CancelCtx, dir: &str) -> Option<(String, String)> {
    if ctx.err().is_some() || !disk::stat(fs, dir).ok()?.is_dir() {
        return None;
    }
    let mut root = canonicalize_path(fs, dir);
    loop {
        if ctx.err().is_some() {
            return None;
        }
        let git_path = filepath::join(&[&root, ".git"]);
        match disk::lstat(fs, &git_path) {
            Ok(entry) => {
                if !entry.is_dir() && !entry.is_file() {
                    return None;
                }
                let (git_dir, common_dir) = git_dirs(fs, &root, &git_path, entry.is_dir())?;
                if filepath::base(&common_dir) != ".git" {
                    return None;
                }
                let head = disk::read_text(fs, filepath::join(&[&git_dir, "HEAD"])).ok()?;
                let branch = not_empty(head.trim().strip_prefix("ref: refs/heads/")?)?;
                let main_repo = canonicalize_path(fs, &filepath::dir(&common_dir));
                return (branch != ".invalid").then(|| (main_repo, branch.into()));
            }
            Err(err) if err.not_found() => {}
            Err(_) => return None,
        }
        let parent = filepath::dir(&root);
        if parent == root {
            return None;
        }
        root = parent;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coordinator() -> Arc<CheckoutCoordinator> {
        Arc::default()
    }

    async fn lease(of: &Arc<CheckoutCoordinator>, path: &str, kind: LeaseKind) -> CheckoutLease {
        let key = CheckoutKey::of(path, "/r/repo", "feat");
        let ctx = CancelCtx::background();
        let taken = of.acquire_exclusive(&ctx, key, kind);
        taken.await.unwrap()
    }

    #[test]
    fn a_folder_is_below_another_only_at_a_border_between_names() {
        for (dir, root, below) in [
            ("/a/b", "/a/b", true),
            ("/a/b/c", "/a/b", true),
            ("/a/bc", "/a/b", false),
            ("/a", "/a/b", false),
            ("/a", "/", true),
            ("", "/a", false),
            ("/a", "", false),
        ] {
            assert_eq!(path_at_or_below(dir, root), below, "{dir} below {root}");
        }
    }

    #[test]
    fn a_merged_key_keeps_both_folders() {
        let first = CheckoutKey::of("/w/a", "/r/repo", "one");
        let both = first.merge(CheckoutKey::of("/w/b", "", "two"));
        let want = CheckoutKey {
            path: "/w/b".into(),
            extra_path: "/w/a".into(),
            main_repo: "/r/repo".into(),
            branch: "two".into(),
        };
        assert_eq!(both, want);
        let swapped = both.merge(CheckoutKey::at("/w/a"));
        assert_eq!(
            (swapped.path, swapped.extra_path),
            ("/w/a".into(), "/w/b".into())
        );
    }

    #[tokio::test]
    async fn a_lease_conflicts_by_folder_and_by_branch() {
        let of = coordinator();
        let ctx = CancelCtx::background();
        let removing = lease(&of, "/w/a", LeaseKind::Removing).await;
        for key in [
            CheckoutKey::at("/w/a/sub"),
            CheckoutKey::of("/w/other", "/r/repo", "feat"),
        ] {
            let refused = of.acquire_shared(&ctx, key).await.err().unwrap();
            assert!(refused.is_named(UNFINISHED_CHECKOUT));
            assert!(refused.to_string().starts_with("removing /w/a has not"));
        }
        let elsewhere = CheckoutKey::of("/w/other", "/r/repo", "main");
        assert!(of.acquire_shared(&ctx, elsewhere).await.unwrap().is_some());
        let nothing = of.acquire_shared(&ctx, CheckoutKey::default());
        assert!(nothing.await.unwrap().is_none());
        drop(removing);
    }

    #[tokio::test]
    async fn a_start_waits_for_a_checkout_that_is_put_back() {
        let of = coordinator();
        let ctx = CancelCtx::background();
        let restoring = lease(&of, "/w/a", LeaseKind::Restoring).await;
        assert!(of.covering_restore("/w/a/sub").await.is_some());
        let doing = of.covering(CheckoutKey::at("/w/a"), None).await;
        assert_eq!(doing, Some("attn is putting it back now"));
        let left = CancelCtx::background();
        left.cancel();
        let gave_up = of.acquire_shared(&left, CheckoutKey::at("/w/a/sub"));
        assert!(gave_up.await.is_err());
        drop(restoring);
        let started = of.acquire_shared(&ctx, CheckoutKey::at("/w/a/sub"));
        assert!(started.await.unwrap().is_some());
    }

    #[tokio::test]
    async fn a_lease_that_grows_into_another_is_given_up_until_that_one_ends() {
        let of = coordinator();
        let ctx = CancelCtx::background();
        let other = lease(&of, "/w/b", LeaseKind::Creating).await;
        let key = CheckoutKey::at("/w/a");
        let grows = of.acquire_exclusive(&ctx, key.clone(), LeaseKind::Removing);
        let mut grows = grows.await.unwrap();
        assert!(!grows.expand(&ctx, CheckoutKey::at("/w/c")).await.unwrap());
        assert!(grows.active_exclusive_covering(&key).await);
        let left = CancelCtx::background();
        left.cancel();
        assert!(grows.expand(&left, CheckoutKey::at("/w/b")).await.is_err());
        assert!(!grows.active_exclusive_covering(&key).await);
        assert_eq!(of.covering(key, None).await, None);
        drop((other, grows));
        assert!(of.0.lock().held.is_empty());
    }

    #[tokio::test]
    async fn only_an_exclusive_lease_that_covers_the_checkout_lets_git_change_it() {
        let of = coordinator();
        let git = GitExecutor::new(super::super::git_executor::PRODUCTION);
        let task = GitTask::interactive(super::super::git_executor::GitTaskKind::WorktreeMutation);
        let ctx = CancelCtx::background();
        let target = CheckoutKey::of("/w/a", "/r/repo", "feat");
        let run = async |lease: Option<&CheckoutLease>| {
            checkout_mutation(&git, &ctx, lease, &target, task, |_, _| async { Ok(()) }).await
        };
        assert!(run(None).await.unwrap_err().is_named(LEASE_REQUIRED));
        let shared = of.acquire_shared(&ctx, target.clone()).await.unwrap();
        assert!(run(shared.as_ref()).await.is_err());
        drop(shared);
        let elsewhere = lease(&of, "/w/b", LeaseKind::Removing).await;
        assert!(run(Some(&elsewhere)).await.is_err());
        drop(elsewhere);
        let covers = lease(&of, "/w", LeaseKind::Removing).await;
        assert!(run(Some(&covers)).await.is_ok());
    }
}
