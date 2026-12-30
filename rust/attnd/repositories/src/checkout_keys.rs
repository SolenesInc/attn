//! Which checkout a folder belongs to.

use attn_git::checkout_coordinator::{CheckoutKey, canonical, path_at_or_below};
use attn_git::disk;
use attn_git::git::canonicalize_path;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};
use attn_store::SavedCheckout;

use attnd_macros::methods;
use attnd_state::daemon::Daemon;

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

#[methods]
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
        let saved = self
            .store
            .across_profiles("checkout key lookup checks saved checkouts across profiles")
            .saved_checkouts_for("", &canon, "")
            .await;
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
