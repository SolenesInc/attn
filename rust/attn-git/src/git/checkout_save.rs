use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::path::Path;

use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, clean, dir, is_abs, is_local, join};
use attn_rt::golang::quote;
use bstr::{BStr, BString, ByteSlice};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt};

use super::command::{Client, GitProcess, Operation, args_of, launch, text, trimmed, with_stderr};
use super::rebuildable::Rebuildable;
use super::replaceable::{Vouched, sort_ignored};
use super::repository::{canonical, canonicalize_path};
use super::snapshot::{PrivateIndex, split_nul};
use crate::Result;
use crate::disk::{self, Walk};
use crate::error::Error;
use crate::process::{BoxFutureOf, Reader, Stdout};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedCheckout {
    pub reference: String,
    pub commit: String,
    pub path: String,
    pub git_dir: String,
    pub branch: String,
    pub head: String,
    pub ignored: Vec<BString>,
    pub vouched: Vec<Vouched>,
    pub rebuildable: Rebuildable,
}

fn refuse(reason: impl Into<String>) -> Error {
    Error::refused(vec![reason.into()])
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct TreeEntry {
    pub mode: String,
    pub oid: String,
    pub path: BString,
    pub perm: u32,
}

#[derive(Debug, Clone, Default)]
pub(super) struct SavedState {
    pub head: String,
    pub branch: BString,
    pub index: Vec<TreeEntry>,
    pub skip: Vec<BString>,
    pub work: Vec<TreeEntry>,
    pub untracked: Vec<TreeEntry>,
    pub setup: BTreeMap<String, Vec<u8>>,
    pub empty_dirs: Vec<BString>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct SavedManifest {
    version: i64,
    head: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    branch: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    cwd: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    skip: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    empty_dirs: Vec<String>,
    file_mode: u32,
    exec_mode: u32,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    modes: BTreeMap<String, u32>,
}

const MANIFEST_VERSION: i64 = 2;

pub(super) struct Generation {
    pub state: SavedState,
    pub cwd: String,
    pub index_tree: String,
    pub work_tree: String,
}

struct LiveCheckout {
    root: String,
    git_dir: String,
    state: SavedState,
    ignored: Vec<BString>,
}

const SETUP_SPARSE: &str = "sparse-checkout";
const SETUP_WORKTREE_CONFIG: &str = "config.worktree";
const PART_INDEX: &str = "index";
const PART_WORK: &str = "worktree";
const PART_UNTRACKED: &str = "untracked";
const PART_MANIFEST: &str = "manifest.json";

const FILE: &str = "100644";
const EXECUTABLE: &str = "100755";
const LINK: &str = "120000";
const SUBMODULE: &str = "160000";

pub(super) const SAVED_CHECKOUT_IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "attn"),
    ("GIT_AUTHOR_EMAIL", "checkout@attn.invalid"),
    ("GIT_COMMITTER_NAME", "attn"),
    ("GIT_COMMITTER_EMAIL", "checkout@attn.invalid"),
];

pub(super) const NO_LAZY_FETCH: [(&str, &str); 1] = [("GIT_NO_LAZY_FETCH", "1")];

const SUPPORTED_WORKTREE_CONFIG: [&str; 3] = [
    "core.sparsecheckout",
    "core.sparsecheckoutcone",
    "index.sparse",
];

pub(super) const GIT_OPERATION_MARKERS: [&str; 10] = [
    "MERGE_HEAD",
    "CHERRY_PICK_HEAD",
    "REVERT_HEAD",
    "BISECT_LOG",
    "BISECT_START",
    "rebase-merge",
    "rebase-apply",
    "sequencer",
    "MERGE_MSG",
    "SQUASH_MSG",
];

pub const DELEGATION_OWNER_FILE: &str = "attn-delegation-owner";

const DISPOSABLE_WORKTREE_FILES: [&str; 14] = [
    "gitdir",
    "commondir",
    "HEAD",
    "index",
    "ORIG_HEAD",
    "REBASE_HEAD",
    "MERGE_RR",
    "FETCH_HEAD",
    "COMMIT_EDITMSG",
    "AUTO_MERGE",
    "MERGE_LABELS",
    "fsmonitor--daemon",
    "fsmonitor--daemon.ipc",
    DELEGATION_OWNER_FILE,
];

/// Which of a checkout's ignored files stop its removal.
#[derive(Clone, Copy)]
enum Disposable<'a> {
    /// What the saved checkout says can be made again.
    Declared(&'a SavedCheckout),
    All,
    Nothing,
}

struct Removal {
    aside: String,
    removed: String,
}

fn as_go_prints(saved: &SavedCheckout) -> String {
    let vouched = saved.vouched.iter();
    let vouched: Vec<String> = vouched
        .map(|claim| format!("{{Path:{} From:{}}}", claim.path, claim.from))
        .collect();
    format!(
        "{{Ref:{} Commit:{} Path:{} GitDir:{} Branch:{} Head:{} Ignored:[{}] Vouched:[{}] Rebuildable:[{}]}}",
        saved.reference,
        saved.commit,
        saved.path,
        saved.git_dir,
        saved.branch,
        saved.head,
        bstr::join(" ", &saved.ignored).as_bstr(),
        vouched.join(" "),
        text(&bstr::join(" ", &saved.rebuildable.0))
    )
}

fn removal_paths(saved: &SavedCheckout) -> Result<Removal> {
    let commit = saved.commit.get(..12);
    let (Some(commit), false, false) = (commit, saved.path.is_empty(), saved.git_dir.is_empty())
    else {
        return Err(Error::new(format!(
            "saved checkout {} is incomplete",
            as_go_prints(saved)
        )));
    };
    let prefix = join(&[&dir(&saved.path), &format!(".{}", base(&saved.path))]);
    Ok(Removal {
        aside: format!("{prefix}.attn-removing-{commit}"),
        removed: format!("{prefix}.attn-removed-{commit}"),
    })
}

async fn there(path: &str) -> bool {
    let path = path.to_string();
    files::outside(move |fs| disk::exists(fs, &path)).await
}

async fn finish_removal(saved: &SavedCheckout, removed: &str) -> Result<()> {
    let (git_dir, path) = (saved.git_dir.clone(), saved.path.clone());
    let removed = removed.to_string();
    files::outside(move |fs| {
        disk::remove_all(fs, &removed)?;
        if check_worktree_registration(fs, &git_dir, &path).is_err() {
            return Ok(());
        }
        disk::remove_all(fs, &git_dir)
    })
    .await
}

fn check_worktree_registration(fs: &Fs, git_dir: &str, root: &str) -> Result<()> {
    let content = disk::read_text(fs, join(&[git_dir, "gitdir"]))?;
    let mut registered = content.trim().to_string();
    if !is_abs(&registered) {
        registered = join(&[git_dir, &registered]);
    }
    if canonicalize_path(fs, &dir(&registered)) != canonicalize_path(fs, root) {
        return Err(Error::new(format!(
            "{git_dir} registers {registered}, not {root}"
        )));
    }
    Ok(())
}

async fn registered_at(git_dir: &str, root: &str) -> Result<()> {
    let (git_dir, root) = (git_dir.to_string(), root.to_string());
    files::outside(move |fs| check_worktree_registration(fs, &git_dir, &root))
        .await
        .map_err(|err| refuse(err.to_string()))
}

async fn same_path(left: &str, right: &str) -> bool {
    canonical(left).await == canonical(right).await
}

impl Client {
    pub async fn save_checkout(
        &self,
        ctx: &CancelCtx,
        path: &str,
        reference: &str,
        cwd: &str,
    ) -> Result<SavedCheckout> {
        if !cwd.is_empty() && !is_local(cwd) {
            let cwd = quote(cwd);
            return Err(refuse(format!("cwd {cwd} is not inside the checkout")));
        }
        let root = canonical(path).await;
        let live = self.read_checkout(ctx, &root, cwd, true).await?;
        let commit = self.write_generation(ctx, &live, cwd).await?;
        let only_new = ["update-ref", reference, &commit, ""];
        self.ask(ctx, Operation::Metadata, &live.root, &only_new)
            .await
            .map_err(|err| {
                refuse(format!(
                    "{reference} already exists or cannot be created: {err}"
                ))
            })?;
        if let Err(err) = self.confirm_saved(ctx, &live, &commit, cwd).await {
            let undo = ["update-ref", "-d", reference, &commit];
            let _ = self
                .ask(
                    &ctx.without_cancel(),
                    Operation::Metadata,
                    &live.root,
                    &undo,
                )
                .await;
            return Err(err);
        }
        Ok(SavedCheckout {
            reference: reference.into(),
            commit,
            path: live.root,
            git_dir: live.git_dir,
            branch: text(&live.state.branch),
            head: live.state.head,
            ignored: live.ignored,
            ..SavedCheckout::default()
        })
    }

    async fn confirm_saved(
        &self,
        ctx: &CancelCtx,
        live: &LiveCheckout,
        commit: &str,
        cwd: &str,
    ) -> Result<()> {
        let saved = self.read_generation(ctx, &live.root, commit).await?;
        if let Some(difference) = state_difference(&live.state, &saved.state) {
            return Err(Error::new(format!(
                "saved generation {commit} does not match the checkout: {difference}"
            )));
        }
        let again = self.read_checkout(ctx, &live.root, cwd, false).await?;
        match state_difference(&live.state, &again.state) {
            Some(difference) => Err(refuse(format!(
                "the checkout changed while saving: {difference}"
            ))),
            None => Ok(()),
        }
    }

    pub async fn remove_saved_checkout(
        &self,
        ctx: &CancelCtx,
        saved: &SavedCheckout,
    ) -> Result<()> {
        let paths = removal_paths(saved)?;
        if !there(&saved.path).await {
            if there(&paths.aside).await {
                return self.remove_aside(ctx, saved, paths).await;
            }
            return finish_removal(saved, &paths.removed).await;
        }
        let live = self.disposable_checkout(ctx, saved, &saved.path).await?;
        if !same_path(&live.git_dir, &saved.git_dir).await {
            return Err(refuse(format!(
                "{} now uses {}, not {}",
                saved.path, live.git_dir, saved.git_dir
            )));
        }
        registered_at(&live.git_dir, &live.root).await?;
        for taken in [&paths.aside, &paths.removed] {
            if there(taken).await {
                return Err(refuse(format!("{taken} already exists")));
            }
        }
        let (from, to) = (live.root, paths.aside.clone());
        files::outside(move |fs| disk::rename(fs, &from, &to))
            .await
            .map_err(|err| refuse(format!("move aside: {err}")))?;
        self.remove_aside(ctx, saved, paths).await
    }

    async fn disposable_checkout(
        &self,
        ctx: &CancelCtx,
        saved: &SavedCheckout,
        root: &str,
    ) -> Result<LiveCheckout> {
        let generation = self.saved_generation(ctx, root, saved).await?;
        self.matching_checkout(ctx, root, &generation, Disposable::Declared(saved))
            .await
    }

    async fn remove_aside(
        &self,
        ctx: &CancelCtx,
        saved: &SavedCheckout,
        paths: Removal,
    ) -> Result<()> {
        let disposed = self.dispose_aside(ctx, saved, &paths.aside).await;
        let (aside, removed) = (paths.aside.clone(), paths.removed.clone());
        let original = saved.path.clone();
        files::outside(move |fs| {
            let Err(err) = disposed.and_then(|()| disk::rename(fs, &aside, &removed)) else {
                return Ok(());
            };
            if disk::exists(fs, &original) {
                return Err(Error::new(format!(
                    "{err}; the original stays at {aside} because {original} is taken"
                )));
            }
            if let Err(kept) = disk::rename(fs, &aside, &original) {
                return Err(Error::new(format!(
                    "{err}; the original stays at {aside}: {kept}"
                )));
            }
            Err(err)
        })
        .await?;
        finish_removal(saved, &paths.removed).await
    }

    async fn dispose_aside(
        &self,
        ctx: &CancelCtx,
        saved: &SavedCheckout,
        aside: &str,
    ) -> Result<()> {
        let generation = self.saved_generation(ctx, aside, saved).await?;
        let declared = Disposable::Declared(saved);
        let live = self
            .matching_checkout(ctx, aside, &generation, declared)
            .await?;
        if !same_path(&live.git_dir, &saved.git_dir).await {
            return Err(refuse(format!(
                "{aside} uses {}, not {}",
                live.git_dir, saved.git_dir
            )));
        }
        registered_at(&live.git_dir, &saved.path).await?;
        if live.ignored.is_empty() {
            return Ok(());
        }
        let root = aside.to_string();
        files::outside(move |fs| {
            live.ignored.iter().try_for_each(|ignored| {
                let ignored = ignored.strip_suffix(b"/").unwrap_or(ignored);
                disk::remove_all(fs, disk::inside(&root, ignored.into()))
            })
        })
        .await?;
        self.matching_checkout(ctx, aside, &generation, declared)
            .await?;
        Ok(())
    }

    async fn matching_checkout(
        &self,
        ctx: &CancelCtx,
        root: &str,
        generation: &Generation,
        disposable: Disposable<'_>,
    ) -> Result<LiveCheckout> {
        let live = self
            .read_checkout(ctx, root, &generation.cwd, false)
            .await?;
        if let Some(difference) = state_difference(&generation.state, &live.state) {
            return Err(refuse(format!(
                "the checkout changed since saving: {difference}"
            )));
        }
        let kept = match disposable {
            Disposable::All => Vec::new(),
            Disposable::Nothing => live.ignored.clone(),
            Disposable::Declared(saved) => {
                let (root, ignored) = (root.to_string(), live.ignored.clone());
                let (vouched, rebuildable) = (saved.vouched.clone(), saved.rebuildable.clone());
                files::outside(move |fs| sort_ignored(fs, &root, &ignored, &vouched, &rebuildable))
                    .await
                    .kept
            }
        };
        if kept.is_empty() {
            return Ok(live);
        }
        let reasons = kept
            .iter()
            .map(|ignored| format!("ignored {ignored} is not disposable"));
        Err(Error::refused(reasons.collect()))
    }

    pub async fn restore_saved_checkout(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        saved: &SavedCheckout,
    ) -> Result<()> {
        if there(&saved.path).await {
            return Err(refuse(format!("{} is taken", saved.path)));
        }
        let generation = self.saved_generation(ctx, repo_dir, saved).await?;
        let Removal { aside, removed } = removal_paths(saved)?;
        if there(&aside).await {
            return Err(refuse(format!(
                "an interrupted removal left {aside}; remove the saved checkout again to finish it"
            )));
        }
        let state = &generation.state;
        let branch = text(&state.branch);
        let mut add = vec!["worktree", "add", "--no-checkout"];
        if branch.is_empty() {
            add.extend(["--detach", "--", &saved.path, &state.head]);
        } else {
            let name = format!("refs/heads/{branch}");
            let args = ["rev-parse", "--verify", "--quiet", &name];
            let tip = self
                .ask(ctx, Operation::Metadata, repo_dir, &args)
                .await
                .map_err(|_| refuse(format!("branch {branch} no longer exists")))?;
            let moved = trimmed(&tip);
            if moved != state.head {
                let head = &state.head;
                return Err(refuse(format!(
                    "branch {branch} moved from {head} to {moved}"
                )));
            }
            add.extend(["--", &saved.path, &branch]);
        }
        if state.setup.contains_key(SETUP_WORKTREE_CONFIG) {
            let args = ["config", "--bool", "extensions.worktreeConfig"];
            let out = self.output(ctx, Operation::Metadata, repo_dir, &args).await;
            if !out.is_ok_and(|out| trimmed(&out) == "true") {
                return Err(refuse(
                    "extensions.worktreeConfig is off, so the saved config.worktree would not apply",
                ));
            }
        }
        if there(&removed).await || registered_at(&saved.git_dir, &saved.path).await.is_ok() {
            finish_removal(saved, &removed).await?;
        }
        self.combined(ctx, Operation::Worktree, repo_dir, &add)
            .await
            .map_err(|failed| refuse(format!("git worktree add: {}", trimmed(&failed.output))))?;
        if let Err(err) = self.populate_checkout(ctx, &saved.path, &generation).await {
            if let Err(undo) = self.take_back_restore(ctx, repo_dir, &saved.path).await {
                let message = format!("restore {}: {err}; {undo}", saved.path);
                return Err(err.reworded(message));
            }
            return Err(refuse(format!(
                "writing {} failed, so it was taken back out: {err}",
                saved.path
            )));
        }
        let restored = self
            .read_checkout(ctx, &saved.path, &generation.cwd, false)
            .await
            .map_err(|err| err.within(&format!("verify restored {}", saved.path)))?;
        match state_difference(state, &restored.state) {
            Some(difference) => Err(Error::new(format!(
                "restored {} does not match the saved generation: {difference}",
                saved.path
            ))),
            None => Ok(()),
        }
    }

    pub async fn take_back_restore(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        path: &str,
    ) -> Result<()> {
        let args = ["worktree", "remove", "--force", "--", path];
        self.combined(&ctx.without_cancel(), Operation::Worktree, repo_dir, &args)
            .await
            .map_err(|failed| {
                let out = trimmed(&failed.output);
                Error::new(format!("taking {path} back out failed: {out}"))
            })?;
        Ok(())
    }

    /// Whether the checkout is still what was saved. With ignored, the ignored files do not count.
    pub async fn matches_saved_checkout(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        saved: &SavedCheckout,
        with_ignored: bool,
    ) -> Result<()> {
        let disposable = if with_ignored {
            Disposable::All
        } else {
            Disposable::Nothing
        };
        let generation = self.saved_generation(ctx, repo_dir, saved).await?;
        let live = self
            .matching_checkout(ctx, &saved.path, &generation, disposable)
            .await?;
        registered_at(&live.git_dir, &live.root).await
    }

    async fn populate_checkout(
        &self,
        ctx: &CancelCtx,
        root: &str,
        generation: &Generation,
    ) -> Result<()> {
        let state = &generation.state;
        let args = ["rev-parse", "--absolute-git-dir"];
        let git_dir = self.ask(ctx, Operation::Metadata, root, &args).await?;
        let admin = trimmed(&git_dir);
        let setup = state.setup.clone();
        files::outside(move |fs| {
            let sparse = join(&[&admin, "info", SETUP_SPARSE]);
            let config = join(&[&admin, SETUP_WORKTREE_CONFIG]);
            for (name, target) in [(SETUP_SPARSE, sparse), (SETUP_WORKTREE_CONFIG, config)] {
                let Some(content) = setup.get(name) else {
                    disk::remove_file_if_any(fs, &target)?;
                    continue;
                };
                disk::make_dirs(fs, dir(&target), 0o777)?;
                disk::close(disk::write(fs, &target, content, 0o666)?, &target)?;
            }
            Ok::<_, Error>(())
        })
        .await?;
        let args = ["read-tree", &generation.index_tree];
        self.ask(ctx, Operation::Worktree, root, &args).await?;
        if !state.skip.is_empty() {
            let mut paths = bstr::join("\0", &state.skip);
            paths.push(0);
            let args = args_of(&["update-index", "-z", "--skip-worktree", "--stdin"]);
            self.output_with_env(ctx, Operation::Worktree, root, &[], Some(paths), args)
                .await?;
        }
        let entries = [&state.work[..], &state.untracked[..]].concat();
        self.write_files(ctx, root, &entries).await?;
        let (top, empty_dirs) = (root.to_string(), state.empty_dirs.clone());
        files::outside(move |fs| {
            empty_dirs
                .iter()
                .try_for_each(|dir| disk::make_dirs(fs, disk::inside(&top, dir.as_ref()), 0o777))
        })
        .await?;
        let enabled = async |key: &str| {
            let args = ["config", "--bool", key];
            let out = self.ask(ctx, Operation::Metadata, root, &args).await;
            out.is_ok_and(|out| trimmed(&out) == "true")
        };
        if enabled("core.sparseCheckout").await && enabled("index.sparse").await {
            let args = ["sparse-checkout", "reapply"];
            self.ask(ctx, Operation::Worktree, root, &args).await?;
        }
        let args = ["update-index", "-q", "--refresh"];
        self.ask(ctx, Operation::Worktree, root, &args).await?;
        Ok(())
    }

    async fn write_files(&self, ctx: &CancelCtx, root: &str, entries: &[TreeEntry]) -> Result<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let asked: String = entries
            .iter()
            .map(|entry| format!("{}\n", entry.oid))
            .collect();
        let mut writer = BlobWriter {
            root,
            entries,
            failure: None,
        };
        let process = GitProcess {
            dir: root,
            stdin: Some(asked.into_bytes()),
            read: Some(&mut writer),
            ..GitProcess::default()
        };
        let op = Operation::Worktree;
        let args = args_of(&["cat-file", "--batch"]);
        let read = launch(ctx, op, op.timeout(), process, args).await;
        if let Some(failure) = writer.failure {
            return Err(failure);
        }
        read.map(|_| ())
            .map_err(|failed| with_stderr("cat-file", failed.error))
    }

    pub async fn saved_ref_commit(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        reference: &str,
    ) -> Result<String> {
        let args = ["for-each-ref", "--format=%(objectname)", reference];
        let out = self.ask(ctx, Operation::Metadata, repo_dir, &args).await?;
        Ok(trimmed(&out))
    }

    pub async fn release_saved_checkout(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        saved: &SavedCheckout,
    ) -> Result<()> {
        let current = self
            .saved_ref_commit(ctx, repo_dir, &saved.reference)
            .await?;
        if current.is_empty() {
            return Ok(());
        }
        if current != saved.commit {
            return Err(refuse(format!(
                "{} points at {current}, not {}",
                saved.reference, saved.commit
            )));
        }
        let args = ["update-ref", "-d", &saved.reference, &saved.commit];
        self.ask(ctx, Operation::Metadata, repo_dir, &args).await?;
        Ok(())
    }

    async fn saved_generation(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        saved: &SavedCheckout,
    ) -> Result<Generation> {
        let current = self
            .saved_ref_commit(ctx, repo_dir, &saved.reference)
            .await?;
        if current != saved.commit {
            return Err(refuse(format!(
                "{} points at {}, not {}",
                saved.reference,
                quote(&current),
                saved.commit
            )));
        }
        self.read_generation(ctx, repo_dir, &saved.commit).await
    }

    async fn read_checkout(
        &self,
        ctx: &CancelCtx,
        root: &str,
        cwd: &str,
        write: bool,
    ) -> Result<LiveCheckout> {
        let git = async |args: &[&str]| self.ask(ctx, Operation::Metadata, root, args).await;
        let top = git(&[
            "rev-parse",
            "--show-toplevel",
            "--absolute-git-dir",
            "--path-format=absolute",
            "--git-common-dir",
        ])
        .await?;
        let answer = trimmed(&top);
        let lines: Vec<&str> = answer.split('\n').collect();
        let [top_level, git_dir, common_dir] = lines[..] else {
            let answer = quote(&text(&top));
            return Err(Error::new(format!("rev-parse in {root}: {answer}")));
        };
        if canonical(top_level).await != root {
            return Err(refuse(format!("{root} is not the top of a checkout")));
        }
        if same_path(git_dir, common_dir).await {
            return Err(refuse(format!(
                "{root} is a repository's main checkout, not a linked worktree"
            )));
        }
        let (setup, mut reasons) = self.private_state(ctx, root, git_dir, common_dir).await?;
        let head = git(&["rev-parse", "--verify", "--quiet", "HEAD"])
            .await
            .map_err(|_| refuse(format!("{root} has no commit at HEAD")))?;
        let branch = git(&["symbolic-ref", "--quiet", "HEAD"]).await;
        let branch = BString::from(branch.unwrap_or_default().trim());
        if !branch.is_empty() && !branch.starts_with(b"refs/heads/") {
            reasons.push(format!("HEAD points at {branch}, not a branch"));
        }
        let sparse = git(&["config", "--bool", "core.sparseCheckout"]).await;
        let sparse = sparse.is_ok_and(|out| trimmed(&out) == "true");
        let mut state = SavedState {
            head: trimmed(&head),
            branch: branch
                .strip_prefix(b"refs/heads/")
                .unwrap_or(&branch)
                .into(),
            setup,
            ..SavedState::default()
        };

        let listed = git(&["ls-files", "--stage", "-v", "-z"]).await?;
        let on_disk = self.skipped_but_there(root, &listed).await;
        let mut tracked = Vec::new();
        for record in split_nul(&listed) {
            let (fields, path) = record_fields(record);
            let [tag, mode, oid, stage] = &fields[..] else {
                let record = quote(&text(record));
                return Err(Error::new(format!("ls-files record {record}")));
            };
            if stage != "0" {
                reasons.push(format!("unresolved conflict in {path}"));
                continue;
            }
            if mode == SUBMODULE {
                reasons.push(format!("submodule {path} is not supported"));
                continue;
            }
            match &tag[..] {
                "S" if !sparse => reasons.push(format!(
                    "{path} is marked skip-worktree without a sparse checkout"
                )),
                "S" => {
                    state.skip.push(path.into());
                    if on_disk.contains(path) {
                        reasons.push(format!(
                            "{path} is outside the sparse selection but on disk"
                        ));
                    }
                }
                "H" => tracked.push(path.into()),
                _ => reasons.push(format!("{path} carries index flag {}", quote(tag))),
            }
            state.index.push(TreeEntry {
                mode: mode.clone(),
                oid: oid.clone(),
                path: path.into(),
                perm: 0,
            });
        }
        let untracked = git(&["ls-files", "--others", "--exclude-standard", "-z"]).await?;
        let mut others = Vec::new();
        for path in split_nul(&untracked) {
            if path.ends_with(b"/") {
                reasons.push(format!("nested repository {}", path.as_bstr()));
                continue;
            }
            others.push(path.into());
        }
        let ignored = git(&[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ])
        .await?;
        let ignored: Vec<BString> = split_nul(&ignored).into_iter().map(Into::into).collect();
        let (work, unread) = self.hash_files(ctx, root, tracked, write).await?;
        reasons.extend(unread);
        let (extra, unread) = self.hash_files(ctx, root, others, write).await?;
        reasons.extend(unread);
        let cwd = clean(cwd);
        let (top, whole) = (root.to_string(), reasons.is_empty());
        let (listed, unsaved, empty_dirs);
        (state.work, state.untracked, listed, unsaved, empty_dirs) = files::outside(move |fs| {
            let unsaved = if whole {
                unsaved_on_disk(fs, &top, &ignored, &[&work, &extra])
            } else {
                Ok(Vec::new())
            };
            let needed = cwd != "." && needs_empty_dir(fs, &top, &cwd, &[&work, &extra]);
            let empty_dirs = needed.then(|| BString::from(cwd));
            (work, extra, ignored, unsaved, empty_dirs)
        })
        .await;
        reasons.extend(unsaved?);
        if !reasons.is_empty() {
            return Err(Error::refused(reasons));
        }
        state.empty_dirs = empty_dirs.into_iter().collect();
        Ok(LiveCheckout {
            root: root.into(),
            git_dir: git_dir.into(),
            state,
            ignored: listed,
        })
    }

    /// The paths that git keeps out of the checkout, by their S, and that the disk has.
    async fn skipped_but_there(&self, root: &str, listed: &[u8]) -> HashSet<BString> {
        let skipped = split_nul(listed).into_iter().map(record_fields);
        let skipped = skipped.filter(|(fields, _)| fields.first().is_some_and(|tag| tag == "S"));
        let paths: Vec<BString> = skipped.map(|(_, path)| path.into()).collect();
        let root = root.to_string();
        files::outside(move |fs| {
            let there =
                |path: &BString| disk::lstat(fs, disk::inside(&root, path.as_ref())).is_ok();
            paths.into_iter().filter(there).collect()
        })
        .await
    }

    /// Refuses a worktree whose Git folder holds what a save would lose. Its files are not read.
    pub async fn check_private_state(&self, ctx: &CancelCtx, path: &str) -> Result<()> {
        let root = canonical(path).await;
        let args = [
            "rev-parse",
            "--absolute-git-dir",
            "--path-format=absolute",
            "--git-common-dir",
        ];
        let answer = self.ask(ctx, Operation::Metadata, &root, &args).await?;
        let answer = trimmed(&answer);
        let Some((git_dir, common_dir)) = answer.split_once('\n') else {
            return Err(Error::new(format!(
                "rev-parse in {root}: {}",
                quote(&answer)
            )));
        };
        let (_, reasons) = self.private_state(ctx, &root, git_dir, common_dir).await?;
        match reasons.is_empty() {
            true => Ok(()),
            false => Err(Error::refused(reasons)),
        }
    }

    /// The setup in the worktree's own Git folder, and why what else is there cannot be saved.
    async fn private_state(
        &self,
        ctx: &CancelCtx,
        root: &str,
        git_dir: &str,
        common_dir: &str,
    ) -> Result<(BTreeMap<String, Vec<u8>>, Vec<String>)> {
        let (setup, mut reasons) = self.inspect_worktree_git_dir(ctx, git_dir).await?;
        let only = self
            .reflog_only_commits(ctx, root, git_dir, common_dir)
            .await?;
        if only > 0 {
            reasons.push(format!(
                "{only} commits are reachable only from this worktree's HEAD reflog"
            ));
        }
        Ok((setup, reasons))
    }

    async fn inspect_worktree_git_dir(
        &self,
        ctx: &CancelCtx,
        git_dir: &str,
    ) -> Result<(BTreeMap<String, Vec<u8>>, Vec<String>)> {
        let top = git_dir.to_string();
        let names = files::outside(move |fs| {
            let entries = disk::read_dir(fs, &top)?.into_iter();
            let names = entries.map(|entry| entry.file_name().to_string_lossy().into_owned());
            Ok::<Vec<_>, Error>(names.collect())
        })
        .await?;
        let (mut setup, mut reasons) = (BTreeMap::new(), Vec::new());
        for name in names {
            if DISPOSABLE_WORKTREE_FILES.contains(&&name[..]) || name.starts_with("sharedindex.") {
                continue;
            }
            let path = join(&[git_dir, &name]);
            match &name[..] {
                "logs" | "refs" => {
                    let top = git_dir.to_string();
                    for (own, commit) in files::outside(move |fs| own_refs(fs, &top, &path)).await?
                    {
                        if !self.on_a_branch(ctx, git_dir, &commit).await? {
                            reasons.push(format!("worktree-local {own}"));
                        }
                    }
                }
                "info" => {
                    let (sparse, others) =
                        files::outside(move |fs| git_dir_info(fs, &path)).await?;
                    setup.extend(sparse.map(|content| (SETUP_SPARSE.into(), content)));
                    reasons.extend(others);
                }
                SETUP_WORKTREE_CONFIG => {
                    let args = ["config", "--file", &path, "--name-only", "--list", "-z"];
                    let keys = self
                        .output(ctx, Operation::Metadata, git_dir, &args)
                        .await?;
                    for key in split_nul(&keys).into_iter().map(text) {
                        if !SUPPORTED_WORKTREE_CONFIG.contains(&&key.to_lowercase()[..]) {
                            reasons.push(format!("private setting {key} in config.worktree"));
                        }
                    }
                    let content = files::outside(move |fs| disk::read(fs, &path)).await?;
                    setup.insert(name, content);
                }
                "locked" => reasons.push("the worktree is locked".into()),
                _ if name.ends_with(".lock") || GIT_OPERATION_MARKERS.contains(&&name[..]) => {
                    reasons.push(format!("a Git operation is in progress ({name})"));
                }
                _ => reasons.push(format!("{name} in the worktree's Git directory")),
            }
        }
        Ok((setup, reasons))
    }

    /// Whether a branch or a remote branch reaches the commit, so it stays when the worktree goes.
    async fn on_a_branch(&self, ctx: &CancelCtx, git_dir: &str, commit: &str) -> Result<bool> {
        if commit.is_empty() {
            return Ok(false);
        }
        let kind = ["cat-file", "-t", commit];
        let kind = self.output(ctx, Operation::Metadata, git_dir, &kind).await;
        if kind.is_ok_and(|kind| trimmed(&kind) != "commit") {
            return Ok(false);
        }
        let args = [
            "rev-list",
            "--max-count=1",
            commit,
            "--not",
            "--branches",
            "--remotes",
        ];
        match self.output(ctx, Operation::Metadata, git_dir, &args).await {
            Ok(beyond) => Ok(beyond.trim().is_empty()),
            Err(err) if ctx.err().is_some() => Err(err.into()),
            Err(_) => Ok(false),
        }
    }

    async fn reflog_only_commits(
        &self,
        ctx: &CancelCtx,
        root: &str,
        git_dir: &str,
        common_dir: &str,
    ) -> Result<usize> {
        let own = join(&[git_dir, "logs", "HEAD"]);
        let shared = join(&[common_dir, "logs"]);
        let asked = files::outside(move |fs| {
            let mut asked = String::new();
            for oid in reflog_commits(fs, Path::new(&own))? {
                asked.push_str(&format!("{oid}\n"));
            }
            if asked.is_empty() {
                return Ok::<_, Error>(asked);
            }
            disk::walk(fs, Path::new(&shared), &mut |entry| {
                match entry.error {
                    Some(err) if err.not_found() => return Ok(Walk::On),
                    Some(err) => return Err(err),
                    None => {}
                }
                if !entry.is_dir {
                    for oid in reflog_commits(fs, entry.path)? {
                        asked.push_str(&format!("^{oid}\n"));
                    }
                }
                Ok(Walk::On)
            })?;
            Ok(asked)
        })
        .await?;
        if asked.is_empty() {
            return Ok(0);
        }
        let args = args_of(&["rev-list", "--ignore-missing", "--stdin", "--not", "--all"]);
        let asked = Some(asked.into_bytes());
        let out = self
            .output_with_env(ctx, Operation::Metadata, root, &[], asked, args)
            .await?;
        Ok(out.fields().count())
    }

    /// The entries with their object ids, or the reasons why the files cannot be saved.
    async fn hash_files(
        &self,
        ctx: &CancelCtx,
        root: &str,
        paths: Vec<BString>,
        write: bool,
    ) -> Result<(Vec<TreeEntry>, Vec<String>)> {
        let top = root.to_string();
        let found = files::outside(move |fs| find_files(fs, &top, paths)).await;
        let mut entries = found.entries;
        if !found.reasons.is_empty() {
            return Ok((entries, found.reasons));
        }
        let hash = async |stdin: Vec<u8>, from: &str| {
            let mut args = vec!["hash-object", "--no-filters"];
            if write {
                args.push("-w");
            }
            args.push(from);
            let (stdin, args) = (Some(stdin), args_of(&args));
            self.output_with_env(ctx, Operation::Diff, root, &[], stdin, args)
                .await
        };
        for (at, target) in found.links {
            entries[at].oid = trimmed(&hash(target.into(), "--stdin").await?);
        }
        let regular: Vec<usize> = (0..entries.len())
            .filter(|at| entries[*at].mode != LINK)
            .collect();
        if regular.is_empty() {
            return Ok((entries, Vec::new()));
        }
        let asked = regular
            .iter()
            .flat_map(|at| [&entries[*at].path[..], b"\n"]);
        let asked = asked.collect::<Vec<_>>().concat();
        let out = text(&hash(asked, "--stdin-paths").await?);
        let oids: Vec<&str> = out.split_whitespace().collect();
        if oids.len() != regular.len() {
            return Err(Error::new(format!(
                "hash-object returned {} ids for {} files",
                oids.len(),
                regular.len()
            )));
        }
        for (at, oid) in regular.into_iter().zip(oids) {
            entries[at].oid = oid.into();
        }
        Ok((entries, Vec::new()))
    }

    async fn write_generation(
        &self,
        ctx: &CancelCtx,
        live: &LiveCheckout,
        cwd: &str,
    ) -> Result<String> {
        let (root, state) = (&live.root[..], &live.state);
        let private = self.private_index(ctx, root).await?;
        let args = args_of(&["write-tree"]);
        let index = self
            .output_with_env(ctx, Operation::Diff, root, &private.env(), None, args)
            .await;
        private.remove().await;
        let index = trimmed(&index?);
        let kept = self.tree_entries(ctx, root, &index).await?;
        if let Some(difference) = entries_difference("index", &state.index, &kept) {
            return Err(refuse(format!(
                "the index holds entries a tree cannot keep, such as intent-to-add: {difference}"
            )));
        }
        let work = self.build_tree(ctx, root, &state.work).await?;
        let untracked = self.build_tree(ctx, root, &state.untracked).await?;
        let modes = permissions(&[&state.work, &state.untracked]);
        let texts = |parts: &[BString]| parts.iter().map(|part| text(part)).collect();
        let manifest = SavedManifest {
            version: MANIFEST_VERSION,
            head: state.head.clone(),
            branch: text(&state.branch),
            cwd: cwd.into(),
            skip: texts(&state.skip),
            empty_dirs: texts(&state.empty_dirs),
            file_mode: modes.file,
            exec_mode: modes.exec,
            modes: modes.exceptions,
        };
        let manifest =
            attn_rt::golang::json(&manifest).map_err(|err| Error::new(err.to_string()))?;
        let mut parts = format!(
            "040000 tree {index}\t{PART_INDEX}\0040000 tree {work}\t{PART_WORK}\0040000 tree {untracked}\t{PART_UNTRACKED}\0"
        );
        let mut blobs = state.setup.clone();
        blobs.insert(PART_MANIFEST.into(), manifest.into());
        for (name, content) in blobs {
            let args = args_of(&["hash-object", "-w", "--stdin"]);
            let oid = self
                .output_with_env(ctx, Operation::Metadata, root, &[], Some(content), args)
                .await?;
            parts.push_str(&format!("100644 blob {}\t{name}\0", trimmed(&oid)));
        }
        let (parts, args) = (Some(parts.into_bytes()), args_of(&["mktree", "-z"]));
        let tree = self
            .output_with_env(ctx, Operation::Metadata, root, &[], parts, args)
            .await?;
        let message = format!("attn saved checkout {root}");
        let args = args_of(&[
            "commit-tree",
            "--no-gpg-sign",
            &trimmed(&tree),
            "-p",
            &state.head,
            "-m",
            &message,
        ]);
        let env = &SAVED_CHECKOUT_IDENTITY;
        let commit = self
            .output_with_env(ctx, Operation::Metadata, root, env, None, args)
            .await?;
        Ok(trimmed(&commit))
    }

    async fn build_tree(
        &self,
        ctx: &CancelCtx,
        root: &str,
        entries: &[TreeEntry],
    ) -> Result<String> {
        let mut info = Vec::new();
        for entry in entries {
            info.extend_from_slice(format!("{} {}\t", entry.mode, entry.oid).as_bytes());
            info.extend_from_slice(&entry.path);
            info.push(0);
        }
        let index = PrivateIndex::empty("attn-checkout-index-").await?;
        let built = async {
            let args = args_of(&["update-index", "-z", "--add", "--index-info"]);
            self.output_with_env(ctx, Operation::Diff, root, &index.env(), Some(info), args)
                .await?;
            let args = args_of(&["write-tree"]);
            self.output_with_env(ctx, Operation::Diff, root, &index.env(), None, args)
                .await
        }
        .await;
        index.remove().await;
        Ok(trimmed(&built?))
    }

    async fn tree_entries(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        tree: &str,
    ) -> Result<Vec<TreeEntry>> {
        let args = ["ls-tree", "-r", "-z", "--full-tree", tree];
        let out = self.ask(ctx, Operation::Diff, folder, &args).await?;
        split_nul(&out)
            .into_iter()
            .map(|record| {
                let (mode, _, oid, path) = tree_record(record)?;
                Ok(TreeEntry {
                    mode,
                    oid,
                    path: path.into(),
                    perm: 0,
                })
            })
            .collect()
    }

    pub(super) async fn read_generation(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        commit: &str,
    ) -> Result<Generation> {
        let args = args_of(&[
            "rev-list",
            "--objects",
            "--no-walk",
            "--filter=blob:none",
            commit,
        ]);
        let objects = self
            .output_with_env(ctx, Operation::Diff, folder, &NO_LAZY_FETCH, None, args)
            .await
            .map_err(|err| refuse(format!("generation {commit} is incomplete: {err}")))?;
        let objects = trimmed(&objects);
        let mut ids: Vec<&str> = objects
            .split('\n')
            .map(|line| line.split(' ').next().unwrap_or_default())
            .collect();
        let args = ["ls-tree", "-z", commit];
        let top = self.ask(ctx, Operation::Metadata, folder, &args).await?;
        let mut trees: HashMap<String, String> = HashMap::new();
        let mut blobs: Vec<(String, String)> = Vec::new();
        for record in split_nul(&top) {
            let (_, kind, oid, name) = tree_record(record)?;
            if kind == "tree" {
                trees.insert(text(name), oid);
            } else {
                blobs.push((text(name), oid));
            }
        }
        let tree = |part: &str| trees.get(part).cloned().unwrap_or_default();
        let mut work = self.tree_entries(ctx, folder, &tree(PART_WORK)).await?;
        let mut untracked = self
            .tree_entries(ctx, folder, &tree(PART_UNTRACKED))
            .await?;
        ids.extend(blobs.iter().map(|(_, oid)| &oid[..]));
        ids.extend(work.iter().chain(&untracked).map(|entry| &entry.oid[..]));
        let ids = Some((ids.join("\n") + "\n").into_bytes());
        let args = args_of(&["cat-file", "--batch-check"]);
        let checked = self
            .output_with_env(ctx, Operation::Diff, folder, &NO_LAZY_FETCH, ids, args)
            .await?;
        if checked.contains_str(" missing\n") {
            return Err(refuse(format!(
                "generation {commit} is incomplete: objects are missing"
            )));
        }
        let specs: Vec<BString> = blobs.iter().map(|(_, oid)| oid[..].into()).collect();
        let contents = self.read_blobs(ctx, folder, &specs).await?;
        let (mut manifest, mut setup) = (SavedManifest::default(), BTreeMap::new());
        for ((name, _), content) in blobs.into_iter().zip(contents) {
            let content = content.unwrap_or_default();
            if name == PART_MANIFEST {
                manifest =
                    serde_json::from_slice(&content).map_err(|err| Error::new(err.to_string()))?;
            } else {
                setup.insert(name, content);
            }
        }
        let index_tree = tree(PART_INDEX);
        if manifest.version != MANIFEST_VERSION || index_tree.is_empty() {
            return Err(refuse(format!(
                "generation {commit} has no supported manifest"
            )));
        }
        let index = self.tree_entries(ctx, folder, &index_tree).await?;
        for entry in work.iter_mut().chain(&mut untracked) {
            let exception = std::str::from_utf8(&entry.path).ok();
            let exception = exception.and_then(|path| manifest.modes.get(path));
            entry.perm = match (exception, &entry.mode[..]) {
                (Some(perm), _) => *perm,
                (None, FILE) => manifest.file_mode,
                (None, EXECUTABLE) => manifest.exec_mode,
                _ => 0,
            };
        }
        let head = format!("{}^{{commit}}", manifest.head);
        let args = ["rev-parse", "--verify", &head];
        self.ask(ctx, Operation::Metadata, folder, &args)
            .await
            .map_err(|err| refuse(format!("saved HEAD {} is missing: {err}", manifest.head)))?;
        let bytes = |parts: Vec<String>| parts.into_iter().map(BString::from).collect();
        Ok(Generation {
            cwd: manifest.cwd,
            work_tree: tree(PART_WORK),
            index_tree,
            state: SavedState {
                head: manifest.head,
                branch: manifest.branch.into(),
                index,
                skip: bytes(manifest.skip),
                work,
                untracked,
                setup,
                empty_dirs: bytes(manifest.empty_dirs),
            },
        })
    }
}

/// The fields before the tab, and the path after it.
fn record_fields(record: &[u8]) -> (Vec<String>, &BStr) {
    let (fields, path) = record.split_once_str("\t").unwrap_or((record, b""));
    (fields.fields().map(text).collect(), path.into())
}

fn tree_record(record: &[u8]) -> Result<(String, String, String, &BStr)> {
    let (fields, path) = record_fields(record);
    match <[String; 3]>::try_from(fields) {
        Ok([mode, kind, oid]) => Ok((mode, kind, oid, path)),
        Err(_) => {
            let record = quote(&text(record));
            Err(Error::new(format!("ls-tree record {record}")))
        }
    }
}

struct BlobWriter<'a> {
    root: &'a str,
    entries: &'a [TreeEntry],
    failure: Option<Error>,
}

impl Reader for BlobWriter<'_> {
    fn read<'a>(&'a mut self, stdout: &'a mut Stdout) -> BoxFutureOf<'a, bool> {
        Box::pin(async move {
            for entry in self.entries {
                if let Err(err) = write_blob(stdout, self.root, entry).await {
                    self.failure = Some(err);
                    return true;
                }
            }
            false
        })
    }
}

/// What is read before it goes to the disk. Most files fit in one, which makes one trip to a file thread for each.
const BLOB_PART: usize = 1 << 20;

async fn read_part(stdout: &mut Stdout, size: usize) -> Result<Vec<u8>> {
    let mut part = vec![0; size];
    let read = stdout.read_exact(&mut part).await;
    read.map_err(|_| Error::new("EOF"))?;
    Ok(part)
}

/// A file that is written in parts. Closing it can hang, so one that is left over is closed on another thread.
#[derive(Default)]
struct Unfinished(Option<File>);

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(file) = self.0.take() {
            files::drop_outside(file);
        }
    }
}

async fn write_blob(stdout: &mut Stdout, root: &str, entry: &TreeEntry) -> Result<()> {
    let mut header = Vec::new();
    let read = stdout.read_until(b'\n', &mut header).await;
    if read.is_err() || !header.ends_with(b"\n") {
        return Err(Error::new(format!("read {}: EOF", entry.path)));
    }
    let header = text(&header);
    let fields: Vec<&str> = header.split_whitespace().collect();
    let [_, "blob", size] = fields[..] else {
        let answer = header.trim();
        return Err(Error::new(format!(
            "object {} for {}: {answer}",
            entry.oid, entry.path
        )));
    };
    let Ok(mut left) = size.parse::<usize>() else {
        let header = quote(&header);
        return Err(Error::new(format!("object {}: header {header}", entry.oid)));
    };
    let target = disk::inside(root, entry.path.as_ref());
    if entry.mode == LINK {
        let link = read_part(stdout, left).await?;
        files::outside(move |fs| {
            disk::make_dirs(fs, target.parent().unwrap_or(&target), 0o777)?;
            disk::symlink(fs, &link, &target)
        })
        .await?;
    } else {
        let mut file = Unfinished::default();
        loop {
            let part = read_part(stdout, left.min(BLOB_PART)).await?;
            left -= part.len();
            let (target, perm) = (target.clone(), entry.perm);
            file = files::outside(move |fs| {
                let mut open = match file.0.take() {
                    Some(open) => open,
                    None => {
                        disk::make_dirs(fs, target.parent().unwrap_or(&target), 0o777)?;
                        disk::create_new(fs, &target, 0o600)?
                    }
                };
                disk::append(&mut open, &target, &part)?;
                if left > 0 {
                    return Ok(Unfinished(Some(open)));
                }
                disk::change_mode(&open, &target, perm)?;
                disk::close(open, &target)?;
                Ok::<_, Error>(Unfinished::default())
            })
            .await?;
            if left == 0 {
                break;
            }
        }
    }
    read_part(stdout, 1).await?;
    Ok(())
}

/// What a worktree's Git folder holds under logs or refs besides the reflog of HEAD, each with the commit that it names
/// when it is a ref that names one.
fn own_refs(fs: &Fs, git_dir: &str, folder: &str) -> Result<Vec<(String, String)>> {
    let mut own = Vec::new();
    disk::walk(fs, Path::new(folder), &mut |entry| {
        if let Some(err) = entry.error {
            return Err(err);
        }
        let path = entry.path.strip_prefix(git_dir).unwrap_or(entry.path);
        if !entry.is_dir && path != Path::new("logs/HEAD") {
            let commit = match path.starts_with("refs") {
                true => disk::read_text(fs, entry.path)?.trim().to_string(),
                false => String::new(),
            };
            let names_one = commit.bytes().all(|byte| byte.is_ascii_hexdigit());
            let commit = if names_one { commit } else { String::new() };
            own.push((path.display().to_string(), commit));
        }
        Ok(Walk::On)
    })?;
    Ok(own)
}

/// The sparse selection, and what else is there.
fn git_dir_info(fs: &Fs, folder: &str) -> Result<(Option<Vec<u8>>, Vec<String>)> {
    let (mut sparse, mut reasons) = (None, Vec::new());
    for entry in disk::read_dir(fs, folder)? {
        let name = entry.file_name();
        if name == SETUP_SPARSE && entry.file_type().is_ok_and(|kind| kind.is_file()) {
            sparse = Some(disk::read(fs, entry.path())?);
            continue;
        }
        let name = name.to_string_lossy();
        reasons.push(format!("info/{name} in the worktree's Git directory"));
    }
    Ok((sparse, reasons))
}

fn reflog_commits(fs: &Fs, path: &Path) -> Result<Vec<String>> {
    let content = match disk::read_text(fs, path) {
        Err(err) if err.not_found() => return Ok(Vec::new()),
        content => content?,
    };
    let mut seen = HashSet::new();
    let oids = content
        .split('\n')
        .flat_map(|line| line.split_whitespace().take(2));
    Ok(oids
        .filter(|oid| oid.bytes().any(|byte| byte != b'0') && seen.insert(*oid))
        .map(str::to_string)
        .collect())
}

fn needs_empty_dir(fs: &Fs, root: &str, cwd: &str, saved: &[&[TreeEntry]]) -> bool {
    let inside = format!("{cwd}/");
    disk::lstat(fs, join(&[root, cwd])).is_ok_and(|info| info.is_dir())
        && !saved
            .iter()
            .flat_map(|entries| entries.iter())
            .any(|entry| entry.path.starts_with(inside.as_bytes()))
}

const UNSAVED_REPORTED: usize = 5;

fn unsaved_on_disk(
    fs: &Fs,
    root: &str,
    ignored: &[BString],
    saved: &[&[TreeEntry]],
) -> Result<Vec<String>> {
    let ignored = ignored
        .iter()
        .map(|path| path.strip_suffix(b"/").unwrap_or(path));
    let saved = saved.iter().flat_map(|entries| entries.iter());
    let mut accounted: HashSet<&[u8]> = ignored.chain(saved.map(|entry| &entry.path[..])).collect();
    accounted.insert(b".git");
    let mut unsaved = Vec::new();
    disk::walk(fs, Path::new(root), &mut |entry| {
        let path = entry.path.strip_prefix(root).unwrap_or(entry.path);
        let is_root = path.as_os_str().is_empty();
        if let Some(err) = entry.error {
            let path = if is_root {
                ".".into()
            } else {
                path.to_string_lossy()
            };
            unsaved.push(format!("cannot read {path}: {err}"));
            return Ok(Walk::On);
        }
        let known = accounted.contains(path.as_os_str().as_encoded_bytes());
        if known && entry.is_dir {
            return Ok(Walk::Skip);
        }
        if !is_root && !known && !entry.is_dir {
            unsaved.push(path.to_string_lossy().into_owned());
        }
        Ok(Walk::On)
    })?;
    if unsaved.is_empty() {
        return Ok(unsaved);
    }
    let shown = unsaved[..unsaved.len().min(UNSAVED_REPORTED)].join(", ");
    let mut reasons = vec![format!("{shown} is on disk but neither saved nor ignored")];
    if let Some(more @ 1..) = unsaved.len().checked_sub(UNSAVED_REPORTED) {
        reasons.push(format!("and {more} more unsaved paths"));
    }
    Ok(reasons)
}

#[derive(Default)]
struct Found {
    entries: Vec<TreeEntry>,
    /// The place of each link in the entries, and what it points at.
    links: Vec<(usize, BString)>,
    reasons: Vec<String>,
}

fn find_files(fs: &Fs, root: &str, paths: Vec<BString>) -> Found {
    let mut found = Found::default();
    let mut real_dirs = HashMap::new();
    for path in paths {
        if !inside_real_dirs(fs, root, &path, &mut real_dirs) {
            continue;
        }
        if let Err(reason) = found.add(fs, root, path) {
            found.reasons.push(reason);
        }
    }
    found
}

impl Found {
    fn add(&mut self, fs: &Fs, root: &str, path: BString) -> Result<(), String> {
        let full = disk::inside(root, path.as_ref());
        let unread = |err: Error| format!("cannot read {path}: {err}");
        let info = match disk::lstat(fs, &full) {
            Err(err) if err.not_found() || err.not_a_folder() => return Ok(()),
            info => info.map_err(unread)?,
        };
        if info.is_dir() {
            return Ok(());
        }
        if path.find_byteset(b"\n\r").is_some() || path.starts_with(b"\"") {
            let path = quote(&text(&path));
            return Err(format!("path {path} cannot be named to git hash-object"));
        }
        let mode = disk::go_mode(&info);
        let perm = mode & 0o777;
        let mut entry = TreeEntry::default();
        if info.is_symlink() {
            let target = disk::read_link(fs, &full).map_err(unread)?;
            self.links.push((self.entries.len(), target));
            entry.mode = LINK.into();
        } else if disk::is_marked(mode) {
            return Err(format!("{path} carries setuid, setgid or sticky bits"));
        } else if info.is_file() {
            disk::open(fs, &full).map_err(unread)?;
            entry.mode = if perm & 0o111 == 0 { FILE } else { EXECUTABLE }.into();
            entry.perm = perm;
        } else {
            let kind = disk::go_type(&info);
            return Err(format!("{path} is a {kind}, not a file or symlink"));
        }
        entry.path = path;
        self.entries.push(entry);
        Ok(())
    }
}

/// False when a folder on the way to the path is a link: what is behind it is not in the checkout.
fn inside_real_dirs(
    fs: &Fs,
    root: &str,
    path: &[u8],
    real_dirs: &mut HashMap<Vec<u8>, bool>,
) -> bool {
    let Some(slash) = path.rfind_byte(b'/') else {
        return true;
    };
    let folder = &path[..slash];
    if let Some(real) = real_dirs.get(folder) {
        return *real;
    }
    let real = disk::lstat(fs, disk::inside(root, folder.into())).is_ok_and(|info| info.is_dir())
        && inside_real_dirs(fs, root, folder, real_dirs);
    real_dirs.insert(folder.into(), real);
    real
}

struct Permissions {
    file: u32,
    exec: u32,
    exceptions: BTreeMap<String, u32>,
}

/// The permissions that most files have, and the files that have others.
fn permissions(saved: &[&[TreeEntry]]) -> Permissions {
    let entries = || saved.iter().flat_map(|entries| entries.iter());
    let common = |mode: &str, fallback: u32| {
        let mut counts: BTreeMap<u32, usize> = BTreeMap::new();
        for entry in entries().filter(|entry| entry.mode == mode) {
            *counts.entry(entry.perm).or_default() += 1;
        }
        let most = counts.into_iter().rev().max_by_key(|(_, count)| *count);
        most.map_or(fallback, |(perm, _)| perm)
    };
    let (file, exec) = (common(FILE, 0o644), common(EXECUTABLE, 0o755));
    let exceptions = entries().filter(|entry| match &entry.mode[..] {
        FILE => entry.perm != file,
        EXECUTABLE => entry.perm != exec,
        _ => false,
    });
    Permissions {
        file,
        exec,
        exceptions: exceptions
            .map(|entry| (text(&entry.path), entry.perm))
            .collect(),
    }
}

fn state_difference(want: &SavedState, got: &SavedState) -> Option<String> {
    if want.head != got.head {
        return Some(format!("HEAD is {}, not {}", got.head, want.head));
    }
    if want.branch != got.branch {
        let (got, want) = (quote(&text(&got.branch)), quote(&text(&want.branch)));
        return Some(format!("branch is {got}, not {want}"));
    }
    if want.skip != got.skip {
        return Some("the sparse selection differs".into());
    }
    if want.empty_dirs != got.empty_dirs {
        return Some("the kept empty directory differs".into());
    }
    for name in [SETUP_SPARSE, SETUP_WORKTREE_CONFIG] {
        let content = |state: &SavedState| state.setup.get(name).cloned().unwrap_or_default();
        if content(want) != content(got) {
            return Some(format!("{name} differs"));
        }
    }
    if want.setup.len() != got.setup.len() {
        return Some("the worktree's setup differs".into());
    }
    entries_difference("index", &want.index, &got.index)
        .or_else(|| entries_difference("working tree", &want.work, &got.work))
        .or_else(|| entries_difference("untracked files", &want.untracked, &got.untracked))
}

fn entries_difference(part: &str, want: &[TreeEntry], got: &[TreeEntry]) -> Option<String> {
    let mut wanted: BTreeMap<&BString, &TreeEntry> =
        want.iter().map(|entry| (&entry.path, entry)).collect();
    for entry in got {
        let path = &entry.path;
        match wanted.remove(path) {
            None => return Some(format!("{part} has {path} that was not saved")),
            Some(prior) if prior != entry => return Some(format!("{part} differs at {path}")),
            Some(_) => {}
        }
    }
    let (path, _) = wanted.first_key_value()?;
    Some(format!("{part} lacks {path}"))
}
