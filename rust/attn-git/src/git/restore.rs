use std::collections::{HashMap, HashSet};
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use bstr::{BStr, BString, ByteSlice, ByteVec};

use super::command::{Client, Operation, args_of, text, trimmed};
use super::snapshot::{LEFT_OUT, LeftOut, PrivateIndex, UntrackedLimits, split_nul};
use crate::Result;
use crate::disk::{self, Walk};
use crate::error::Error;

/// What returning a checkout to a snapshot changes, or would change.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Restored {
    pub changed: Vec<BString>,
    /// What one of the two snapshots left out for its size. It stays as it is.
    pub left_out: Vec<BString>,
    /// What differs but stays, because it is ignored, a repository of its own, or in the place of such a file.
    pub kept: Vec<BString>,
    /// The tree of the files as they are after it.
    pub tree: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub restored: Restored,
    pub added: i64,
    pub removed: i64,
    /// The tree of the files as they are now.
    pub now: String,
}

const SUBMODULE: &[u8] = b"160000";
const NOTHING: &[u8] = b"000000";

#[derive(Debug, Clone, PartialEq, Eq)]
struct Blob {
    mode: BString,
    oid: BString,
}

impl Blob {
    fn there(&self) -> bool {
        self.mode != NOTHING
    }
}

#[derive(Debug, Clone)]
struct Change {
    path: BString,
    now: Blob,
    then: Blob,
}

impl Change {
    fn removes(&self) -> bool {
        !self.then.there()
    }

    fn adds(&self) -> bool {
        !self.now.there()
    }

    fn moves_a_submodule(&self) -> bool {
        self.now.mode == SUBMODULE || self.then.mode == SUBMODULE
    }
}

struct Plan {
    now: String,
    then: String,
    changes: Vec<Change>,
    restored: Restored,
}

fn parse_raw(out: &[u8]) -> Vec<Change> {
    let mut parts = split_nul(out).into_iter();
    let mut changes = Vec::new();
    while let (Some(head), Some(path)) = (parts.next(), parts.next()) {
        let fields: Vec<&[u8]> = head.trim_start_with(|c| c == ':').fields().collect();
        let [now_mode, then_mode, now, then, _] = fields[..] else {
            continue;
        };
        let blob = |mode: &[u8], oid: &[u8]| Blob {
            mode: mode.into(),
            oid: oid.into(),
        };
        changes.push(Change {
            path: path.into(),
            now: blob(now_mode, now),
            then: blob(then_mode, then),
        });
    }
    changes
}

/// Whether git names the path itself, or a folder it is in, which git names with a slash at its end.
fn is_among(tops: &[BString], path: &BStr) -> bool {
    tops.iter()
        .any(|top| top == path || (top.ends_with(b"/") && path.starts_with(top)))
}

fn folders_of(path: &BStr) -> impl Iterator<Item = &BStr> {
    path.find_iter(b"/").map(|slash| path[..slash].as_bstr())
}

/// The disk where a file is to be written, and what may go from there because a snapshot holds it.
struct Ground<'a> {
    fs: &'a Fs,
    root: &'a str,
    removed: HashSet<BString>,
    kept: HashSet<BString>,
}

impl Ground<'_> {
    fn is_taken(&self, path: &BStr) -> bool {
        for folder in folders_of(path) {
            if self.kept.contains(folder) {
                return true;
            }
            match disk::lstat(self.fs, disk::inside(self.root, folder)) {
                Ok(info) if info.is_dir() => {}
                Ok(_) => return !self.removed.contains(folder),
                Err(err) => return !(err.not_found() || err.not_a_folder()),
            }
        }
        let at = disk::inside(self.root, path);
        match disk::lstat(self.fs, &at) {
            Ok(info) if info.is_dir() => self.holds_more_than_goes(&at),
            Ok(info) => !self.is_removed_under_another_case(path, &info),
            Err(err) => !(err.not_found() || err.not_a_folder()),
        }
    }

    fn holds_more_than_goes(&self, folder: &Path) -> bool {
        let mut more = false;
        let mut see = |entry: disk::Entry<'_>| {
            let path = entry.path.strip_prefix(self.root).unwrap_or(entry.path);
            let path = <[u8]>::from_path(path).unwrap_or_default().as_bstr();
            more |= entry.error.is_some() || (!entry.is_dir && !self.removed.contains(path));
            Ok(if more { Walk::Skip } else { Walk::On })
        };
        disk::walk(self.fs, folder, &mut see).is_err() || more
    }

    /// On a disk that ignores case, a file renamed from Name to name is one file with two paths.
    fn is_removed_under_another_case(&self, path: &BStr, info: &std::fs::Metadata) -> bool {
        let lower = path.to_lowercase();
        let mut same = self
            .removed
            .iter()
            .filter(|gone| gone.to_lowercase() == lower);
        same.any(|gone| {
            let gone = disk::lstat(self.fs, disk::inside(self.root, gone.as_bstr()));
            gone.is_ok_and(|gone| (gone.dev(), gone.ino()) == (info.dev(), info.ino()))
        })
    }
}

impl Client {
    /// What restore_worktree would do now, with the lines it would add and remove. It changes nothing.
    pub async fn preview_restore(
        &self,
        ctx: &CancelCtx,
        root: &str,
        snapshot: &str,
        limits: UntrackedLimits,
    ) -> Result<Preview> {
        let (index, now_left_out) = self.stage_worktree(ctx, root, limits).await?;
        let plan = self
            .plan(ctx, root, snapshot, &index, &now_left_out, None)
            .await;
        index.remove().await;
        let plan = plan?;
        let files = self.tree_changes(ctx, root, &plan.now, &plan.then).await?;
        Ok(Preview {
            added: files.iter().map(|file| file.added).sum(),
            removed: files.iter().map(|file| file.removed).sum(),
            restored: plan.restored,
            now: plan.now,
        })
    }

    /// Returns the files of the checkout that a folder is in to a snapshot of it. The folder itself stays, also with no
    /// file left in it. It its commits, branches, staging, submodules and
    /// ignored files alone. The files as they are now go to the ref way_back first. A way_back that exists stays, so
    /// that a restore that was cut off can run again. A restore that fails puts back what it changed.
    pub async fn restore_worktree(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        snapshot: &str,
        way_back: &str,
        message: &str,
        limits: UntrackedLimits,
    ) -> Result<Restored> {
        let root = &self.repo_root(ctx, folder).await?;
        let (index, now_left_out) = self.stage_worktree(ctx, root, limits).await?;
        let prepared: Result<Plan> = async {
            if self.resolve_commit(ctx, root, way_back).await.is_ok() {
                let cut_off = self.tree_diff(ctx, root, way_back, snapshot).await?;
                return self
                    .plan_the_rest(ctx, root, snapshot, &index, &now_left_out, &cut_off)
                    .await;
            }
            let plan = self
                .plan(ctx, root, snapshot, &index, &now_left_out, None)
                .await?;
            self.commit_index(ctx, root, way_back, message, &now_left_out, &index)
                .await?;
            Ok(plan)
        }
        .await;
        let applied = match &prepared {
            Ok(plan) => self.apply(ctx, root, folder, &index, plan).await,
            Err(_) => Ok(()),
        };
        index.remove().await;
        let plan = prepared?;
        let Err(err) = applied else {
            return Ok(plan.restored);
        };
        let end = match self.undo(ctx, folder, &plan, way_back, limits).await {
            Ok(()) => "the files are as they were".to_string(),
            Err(undo) => format!(
                "some files may have changed, and git keeps them as they were at {way_back}: {undo}"
            ),
        };
        let message = format!("{err}; {end}");
        Err(err.reworded(message))
    }

    /// What a restore that was cut off has still to do. A file that someone changed after it was cut off stays.
    async fn plan_the_rest(
        &self,
        ctx: &CancelCtx,
        root: &str,
        snapshot: &str,
        index: &PrivateIndex,
        now_left_out: &[LeftOut],
        cut_off: &[Change],
    ) -> Result<Plan> {
        let untouched: HashMap<&BStr, &Blob> = cut_off
            .iter()
            .map(|change| (change.path.as_bstr(), &change.now))
            .collect();
        let mut plan = self
            .plan(ctx, root, snapshot, index, now_left_out, Some(&untouched))
            .await?;
        let restored = &mut plan.restored;
        let done = cut_off.iter().map(|change| &change.path).filter(|path| {
            !restored.kept.contains(path) && !is_among(&restored.left_out, path.as_bstr())
        });
        restored.changed = done.cloned().collect();
        Ok(plan)
    }

    /// Puts back the files that a failed restore wrote or took away. It names the ones whose content is neither the old nor
    /// the new one: git wrote a part of them, or someone else changed them meanwhile.
    async fn undo(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        failed: &Plan,
        way_back: &str,
        limits: UntrackedLimits,
    ) -> Result<()> {
        let root = &self.repo_root(ctx, folder).await?;
        let written: HashMap<&BStr, &Blob> = failed
            .changes
            .iter()
            .map(|change| (change.path.as_bstr(), &change.then))
            .collect();
        let (index, now_left_out) = self.stage_worktree(ctx, root, limits).await?;
        let undone = async {
            let plan = self
                .plan(ctx, root, way_back, &index, &now_left_out, Some(&written))
                .await?;
            self.apply(ctx, root, folder, &index, &plan).await?;
            let unknown = plan.restored.kept.iter();
            let unknown: Vec<String> = unknown
                .filter(|path| written.contains_key(path.as_bstr()))
                .map(ToString::to_string)
                .collect();
            match unknown.is_empty() {
                true => Ok(()),
                false => Err(Error::new(format!(
                    "could not put back {}",
                    unknown.join(", ")
                ))),
            }
        }
        .await;
        index.remove().await;
        undone
    }

    /// With only, a path stays as it is unless it is missing or has the content that only names.
    async fn plan(
        &self,
        ctx: &CancelCtx,
        root: &str,
        snapshot: &str,
        index: &PrivateIndex,
        now_left_out: &[LeftOut],
        only: Option<&HashMap<&BStr, &Blob>>,
    ) -> Result<Plan> {
        let write_tree = args_of(&["write-tree"]);
        let now = self
            .output_with_env(ctx, Operation::Diff, root, &index.env(), None, write_tree)
            .await?;
        let now = trimmed(&now);
        let changes = self.tree_diff(ctx, root, &now, snapshot).await?;

        let then_left_out = self.left_out_of(ctx, root, snapshot).await?;
        let mut left_out: Vec<BString> =
            now_left_out.iter().map(|left| left.path.clone()).collect();
        left_out.extend(then_left_out);
        left_out.sort();
        left_out.dedup();

        let ignored = self.ignored_then(ctx, root, snapshot, &changes).await?;
        let is_unknown = |change: &Change, only: &HashMap<&BStr, &Blob>| {
            let expected = only.get(change.path.as_bstr());
            expected.is_none_or(|expected| change.now.there() && **expected != change.now)
        };
        let stays = |change: &Change| {
            is_among(&left_out, change.path.as_bstr())
                || change.moves_a_submodule()
                || ignored.contains(&change.path)
                || only.is_some_and(|only| is_unknown(change, only))
        };
        let (kept, changes): (Vec<Change>, Vec<Change>) = changes.into_iter().partition(stays);
        let (mut kept, changes) = keep_what_is_unknown(root, kept, changes).await;
        kept.sort_by(|a, b| a.path.cmp(&b.path));

        let then = self.tree_with(ctx, root, snapshot, &kept).await?;
        let kept = kept.into_iter().map(|change| change.path);
        let restored = Restored {
            changed: changes.iter().map(|change| change.path.clone()).collect(),
            kept: kept
                .filter(|path| !is_among(&left_out, path.as_bstr()))
                .collect(),
            left_out,
            tree: then.clone(),
        };
        Ok(Plan {
            now,
            then,
            changes,
            restored,
        })
    }

    async fn tree_diff(
        &self,
        ctx: &CancelCtx,
        root: &str,
        now: &str,
        then: &str,
    ) -> Result<Vec<Change>> {
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "--no-ext-diff",
            now,
            then,
        ];
        Ok(parse_raw(
            &self.ask(ctx, Operation::Diff, root, &args).await?,
        ))
    }

    async fn left_out_of(
        &self,
        ctx: &CancelCtx,
        root: &str,
        snapshot: &str,
    ) -> Result<Vec<BString>> {
        let args = [
            "log",
            "-1",
            "--format=%B",
            "--no-show-signature",
            snapshot,
            "--",
        ];
        let message = self.ask(ctx, Operation::Metadata, root, &args).await?;
        let lines = message.lines();
        Ok(lines
            .filter_map(|line| line.strip_prefix(LEFT_OUT.as_bytes()))
            .map(|path| Vec::unescape_bytes(text(path)).into())
            .collect())
    }

    /// The files that would go and that the rules of the snapshot ignore, so that it could not hold them.
    async fn ignored_then(
        &self,
        ctx: &CancelCtx,
        root: &str,
        snapshot: &str,
        changes: &[Change],
    ) -> Result<HashSet<BString>> {
        let going: Vec<&BString> = changes
            .iter()
            .filter(|change| change.removes())
            .map(|change| &change.path)
            .collect();
        if going.is_empty() {
            return Ok(HashSet::new());
        }
        let folders = going.iter().flat_map(|path| folders_of(path.as_bstr()));
        let mut rules: Vec<BString> = folders
            .map(|folder| [folder.as_bytes(), b"/.gitignore"].concat().into())
            .collect();
        rules.push(".gitignore".into());
        rules.sort();
        rules.dedup();
        let specs: Vec<BString> = rules
            .iter()
            .map(|path| [snapshot.as_bytes(), b":", path].concat().into())
            .collect();
        let contents = self.read_blobs(ctx, root, &specs).await?;
        let git_dir = self
            .ask(
                ctx,
                Operation::Metadata,
                root,
                &["rev-parse", "--absolute-git-dir"],
            )
            .await?;
        let git_dir = trimmed(&git_dir);
        let asked = going.iter().flat_map(|path| [&path[..], b"\0"].concat());
        let asked: Vec<u8> = asked.collect();

        let folder = files::run(|fs| {
            disk::make_temp_dir(fs, attn_rt::files::temp_dir(), "attn-restore-rules-")
        })
        .await?;
        let place = folder.clone();
        let laid_out = files::outside(move |fs| {
            for (path, content) in rules.iter().zip(&contents) {
                let Some(content) = content else { continue };
                let at = place.join(disk::path_of(path));
                disk::make_dirs(fs, at.parent().unwrap_or(&place), 0o700)?;
                disk::close(disk::write(fs, &at, content, 0o600)?, &at)?;
            }
            Ok(())
        })
        .await;
        let found = match laid_out {
            Err(err) => Err(err),
            Ok(()) => {
                let work_tree = folder.to_string_lossy().into_owned();
                let env = [
                    ("GIT_DIR", git_dir.as_str()),
                    ("GIT_WORK_TREE", work_tree.as_str()),
                ];
                let args = args_of(&["check-ignore", "--no-index", "--stdin", "-z"]);
                self.output_with_env(ctx, Operation::Status, &work_tree, &env, Some(asked), args)
                    .await
            }
        };
        let _ = files::run(move |fs| disk::remove_all(fs, &folder)).await;
        match found {
            Err(err) if err.exited_with(1) => Ok(HashSet::new()),
            found => Ok(split_nul(&found?).into_iter().map(BString::from).collect()),
        }
    }

    /// The tree of the snapshot, but with what is there now for the paths that stay.
    async fn tree_with(
        &self,
        ctx: &CancelCtx,
        root: &str,
        snapshot: &str,
        kept: &[Change],
    ) -> Result<String> {
        if kept.is_empty() {
            let tree = format!("{snapshot}^{{tree}}");
            let args = ["rev-parse", "--verify", "--end-of-options", &tree];
            return Ok(trimmed(
                &self.ask(ctx, Operation::Metadata, root, &args).await?,
            ));
        }
        let entries = kept
            .iter()
            .flat_map(|Change { path, now, .. }| {
                [&now.mode[..], b" ", &now.oid, b"\t", path, b"\0"].concat()
            })
            .collect();
        let index = PrivateIndex::empty("attn-restore-index-").await?;
        let steps = async {
            let env = index.env();
            let run = |stdin, args: &[&str]| {
                self.output_with_env(ctx, Operation::Diff, root, &env, stdin, args_of(args))
            };
            run(None, &["read-tree", snapshot]).await?;
            run(Some(entries), &["update-index", "-z", "--index-info"]).await?;
            run(None, &["write-tree"]).await
        }
        .await;
        index.remove().await;
        Ok(trimmed(&steps?))
    }

    /// Git looks at every file before it touches one, and refuses when a file is no longer what the index says. It never
    /// removes the folder that it runs in.
    async fn apply(
        &self,
        ctx: &CancelCtx,
        root: &str,
        folder: &str,
        index: &PrivateIndex,
        plan: &Plan,
    ) -> Result<()> {
        if plan.changes.is_empty() {
            return Ok(());
        }
        let env = index.env();
        let refresh = args_of(&["update-index", "-q", "--refresh"]);
        match self
            .output_with_env(ctx, Operation::Status, root, &env, None, refresh)
            .await
        {
            Err(err) if err.exit().is_none() => return Err(err),
            _ => {}
        }
        let read = [
            "read-tree",
            "--no-recurse-submodules",
            "-m",
            "-u",
            &plan.now,
            &plan.then,
        ];
        self.output_with_env(ctx, Operation::Worktree, folder, &env, None, args_of(&read))
            .await?;
        self.all_gone(root, plan).await
    }

    /// Git only warns about a file that it could not remove.
    async fn all_gone(&self, root: &str, plan: &Plan) -> Result<()> {
        let written = plan.changes.iter().filter(|change| !change.removes());
        let written: Vec<BString> = written
            .map(|change| change.path.to_lowercase().into())
            .collect();
        let written: HashSet<&BStr> = written.iter().map(|path| path.as_bstr()).collect();
        let filled: HashSet<&BStr> = written.iter().flat_map(|path| folders_of(path)).collect();
        let is_replaced = |path: &[u8]| {
            let path = path.to_lowercase();
            let path = path.as_bstr();
            written.contains(path)
                || filled.contains(path)
                || folders_of(path).any(|folder| written.contains(folder))
        };
        let going = plan
            .changes
            .iter()
            .filter(|change| change.removes() && !is_replaced(&change.path));
        let going: Vec<BString> = going.map(|change| change.path.clone()).collect();
        let root = root.to_string();
        let left = files::outside(move |fs| {
            let there =
                |path: &BString| disk::lstat(fs, disk::inside(&root, path.as_bstr())).is_ok();
            going.into_iter().find(there)
        })
        .await;
        match left {
            Some(path) => Err(Error::new(format!("could not remove {path}"))),
            None => Ok(()),
        }
    }
}

/// Moves the changes that would write over something no snapshot holds to the ones that stay.
async fn keep_what_is_unknown(
    root: &str,
    mut kept: Vec<Change>,
    changes: Vec<Change>,
) -> (Vec<Change>, Vec<Change>) {
    let root = root.to_string();
    files::outside(move |fs| {
        let removed = changes.iter().filter(|change| change.removes());
        let ground = Ground {
            fs,
            root: &root,
            removed: removed.map(|change| change.path.clone()).collect(),
            kept: kept
                .iter()
                .filter(|change| !change.adds())
                .map(|change| change.path.clone())
                .collect(),
        };
        let (taken, changes): (Vec<Change>, Vec<Change>) = changes
            .into_iter()
            .partition(|change| change.adds() && ground.is_taken(change.path.as_bstr()));
        kept.extend(taken);
        (kept, changes)
    })
    .await
}
