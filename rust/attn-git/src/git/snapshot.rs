use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::FileTimes;
use std::path::{Path, PathBuf};

use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::quote;
use attn_rt::golang::text::os_error;
use bstr::{BString, ByteSlice};

use super::command::{Client, Operation, args_of, text, trimmed};
use crate::Result;
use crate::disk;
use crate::error::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UntrackedLimits {
    pub files: usize,
    pub bytes: i64,
    pub file_bytes: i64,
}

/// Keep a forgotten build or package store out of a snapshot. Measured across the 341 repositories and worktrees on the
/// user's Mac on 2026-11-10: a healthy change carries at most 70 untracked files, 5.7 MB in all, 486 KB for the biggest.
/// The worktrees past them held a package store (20,922 files, 298 MB) and an investigation's logs (81 files, 435 MB).
pub const UNTRACKED_LIMITS: UntrackedLimits = UntrackedLimits {
    files: 1000,
    bytes: 64 << 20,
    file_bytes: 16 << 20,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftOut {
    pub path: BString,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileChange {
    pub status: u8,
    pub path: BString,
    pub old_path: BString,
    pub added: i64,
    pub removed: i64,
    pub binary: bool,
}

/// Starts a line of a snapshot's message that names a path it left out. A restore must not remove such a path.
pub(super) const LEFT_OUT: &str = "Left-out: ";

/// The content, or None when the object is not there or is no blob.
pub type Blob = Option<Vec<u8>>;

const SNAPSHOT_IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "attn review"),
    ("GIT_AUTHOR_EMAIL", "review@attn.invalid"),
    ("GIT_COMMITTER_NAME", "attn review"),
    ("GIT_COMMITTER_EMAIL", "review@attn.invalid"),
];

/// A copy of a checkout's index, so that staging changes nothing the user sees.
pub(super) struct PrivateIndex {
    dir: PathBuf,
    file: String,
}

impl PrivateIndex {
    pub(super) fn env(&self) -> [(&str, &str); 1] {
        [("GIT_INDEX_FILE", &self.file)]
    }

    pub(super) async fn remove(self) {
        let _ = files::run(move |fs| disk::remove_all(fs, &self.dir)).await;
    }

    /// Without a file yet, which git makes.
    pub(super) async fn empty(prefix: &'static str) -> Result<PrivateIndex> {
        files::run(move |fs| {
            let dir = disk::make_temp_dir(fs, attn_rt::files::temp_dir(), prefix)?;
            let file = dir.join("index").to_string_lossy().into_owned();
            Ok(PrivateIndex { dir, file })
        })
        .await
    }
}

fn copy_index(fs: &Fs, from: &str, to: &str) -> Result<()> {
    let info = match disk::stat(fs, from) {
        Err(err) if err.not_found() => return Ok(()),
        info => info?,
    };
    let copy = disk::write(fs, to, &disk::read(fs, from)?, 0o600)?;
    let modified = info.modified();
    let modified = modified.map_err(|err| Error::new(err.to_string()))?;
    let times = FileTimes::new()
        .set_accessed(modified)
        .set_modified(modified);
    copy.set_times(times)
        .map_err(|err| Error::new(format!("chtimes {to}: {}", os_error(&err))))?;
    disk::close(copy, to)
}

impl Client {
    pub async fn resolve_commit(&self, ctx: &CancelCtx, root: &str, rev: &str) -> Result<String> {
        let commit = format!("{rev}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &commit,
        ];
        match self.ask(ctx, Operation::Metadata, root, &args).await {
            Ok(out) => Ok(trimmed(&out)),
            Err(err) if err.exit().is_some() => {
                Err(Error::new(format!("{rev} is not a commit in {root}")))
            }
            Err(err) => Err(err),
        }
    }

    pub async fn update_ref(
        &self,
        ctx: &CancelCtx,
        root: &str,
        name: &str,
        commit: &str,
    ) -> Result<()> {
        let args = ["update-ref", name, commit];
        self.ask(ctx, Operation::Metadata, root, &args).await?;
        Ok(())
    }

    /// Removes every ref whose name starts with the prefix, which ends with a slash.
    pub async fn remove_refs(&self, ctx: &CancelCtx, repository: &str, prefix: &str) -> Result<()> {
        let list = ["for-each-ref", "--format=delete %(refname)", prefix];
        let deletes = self
            .ask(ctx, Operation::Metadata, repository, &list)
            .await?;
        let args = args_of(&["update-ref", "--stdin"]);
        self.output_with_env(
            ctx,
            Operation::Metadata,
            repository,
            &[],
            Some(deletes),
            args,
        )
        .await?;
        Ok(())
    }

    pub async fn snapshot_worktree(
        &self,
        ctx: &CancelCtx,
        root: &str,
        name: &str,
        message: &str,
        limits: UntrackedLimits,
    ) -> Result<(String, Vec<LeftOut>)> {
        let (index, left_out) = self.stage_worktree(ctx, root, limits).await?;
        let committed = self
            .commit_index(ctx, root, name, message, &[], &index)
            .await;
        index.remove().await;
        Ok((committed?, left_out))
    }

    /// A snapshot that restore_worktree can return to: its message also names what it left out.
    pub async fn snapshot_to_restore(
        &self,
        ctx: &CancelCtx,
        root: &str,
        name: &str,
        message: &str,
        limits: UntrackedLimits,
    ) -> Result<(String, Vec<LeftOut>)> {
        let (index, left_out) = self.stage_worktree(ctx, root, limits).await?;
        let committed = self
            .commit_index(ctx, root, name, message, &left_out, &index)
            .await;
        index.remove().await;
        Ok((committed?, left_out))
    }

    pub(super) async fn commit_index(
        &self,
        ctx: &CancelCtx,
        root: &str,
        name: &str,
        message: &str,
        left_out: &[LeftOut],
        index: &PrivateIndex,
    ) -> Result<String> {
        let args = args_of(&["write-tree"]);
        let tree = self
            .output_with_env(ctx, Operation::Diff, root, &index.env(), None, args)
            .await?;
        let tree = trimmed(&tree);
        let mut args = args_of(&["commit-tree", "--no-gpg-sign", &tree, "-m", message]);
        if !left_out.is_empty() {
            let lines = left_out
                .iter()
                .map(|left| format!("{LEFT_OUT}{}\n", left.path.escape_bytes()));
            args.extend(args_of(&["-m", &lines.collect::<String>()]));
        }
        if let Ok(parent) = self.resolve_commit(ctx, root, "HEAD").await {
            args.extend(args_of(&["-p", &parent]));
        }
        let commit = self
            .output_with_env(
                ctx,
                Operation::Metadata,
                root,
                &SNAPSHOT_IDENTITY,
                None,
                args,
            )
            .await?;
        let commit = trimmed(&commit);
        self.update_ref(ctx, root, name, &commit).await?;
        Ok(commit)
    }

    pub(super) async fn private_index(&self, ctx: &CancelCtx, root: &str) -> Result<PrivateIndex> {
        let args = ["rev-parse", "--path-format=absolute", "--git-path", "index"];
        let path = self.ask(ctx, Operation::Metadata, root, &args).await?;
        let from = trimmed(&path);
        let index = PrivateIndex::empty("attn-review-index-").await?;
        let to = index.file.clone();
        if let Err(err) = files::outside(move |fs| copy_index(fs, &from, &to)).await {
            index.remove().await;
            return Err(err);
        }
        Ok(index)
    }

    pub(super) async fn stage_worktree(
        &self,
        ctx: &CancelCtx,
        root: &str,
        limits: UntrackedLimits,
    ) -> Result<(PrivateIndex, Vec<LeftOut>)> {
        let index = self.private_index(ctx, root).await?;
        match self.stage_into(ctx, root, limits, &index).await {
            Ok(left_out) => Ok((index, left_out)),
            Err(err) => {
                index.remove().await;
                Err(err)
            }
        }
    }

    async fn stage_into(
        &self,
        ctx: &CancelCtx,
        root: &str,
        limits: UntrackedLimits,
        index: &PrivateIndex,
    ) -> Result<Vec<LeftOut>> {
        let env = index.env();
        self.output_with_env(
            ctx,
            Operation::Diff,
            root,
            &env,
            None,
            args_of(&["add", "-u"]),
        )
        .await?;
        let args = args_of(&[
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=normal",
            "--ignore-submodules=dirty",
        ]);
        let status = self
            .output_with_env(ctx, Operation::Status, root, &env, None, args)
            .await?;
        let mut untracked: Vec<BString> = split_nul(&status)
            .into_iter()
            .filter_map(|entry| entry.strip_prefix(b"?? "))
            .map(BString::from)
            .collect();
        let left_out = self
            .oversized_untracked(ctx, root, &untracked, limits)
            .await?;
        let excluded: HashSet<&BString> = left_out.iter().map(|left| &left.path).collect();
        untracked.retain(|path| !excluded.contains(path));
        if !untracked.is_empty() {
            let args = args_of(&[
                "--literal-pathspecs",
                "add",
                "-A",
                "--pathspec-from-file=-",
                "--pathspec-file-nul",
            ]);
            let paths = bstr::join("\0", &untracked);
            self.output_with_env(ctx, Operation::Diff, root, &env, Some(paths), args)
                .await?;
        }
        Ok(left_out)
    }

    async fn oversized_untracked(
        &self,
        ctx: &CancelCtx,
        root: &str,
        tops: &[BString],
        limits: UntrackedLimits,
    ) -> Result<Vec<LeftOut>> {
        let is_dir = |top: &&BString| top.ends_with(b"/");
        let dirs: Vec<BString> = tops.iter().filter(is_dir).cloned().collect();
        let mut files: Vec<BString> = tops.iter().filter(|top| !is_dir(top)).cloned().collect();
        if !dirs.is_empty() {
            let mut args = args_of(&[
                "--literal-pathspecs",
                "ls-files",
                "-o",
                "--exclude-standard",
                "-z",
                "--",
            ]);
            args.extend(dirs);
            let out = self
                .output_with_env(ctx, Operation::Status, root, &[], None, args)
                .await?;
            files.extend(split_nul(&out).into_iter().map(BString::from));
        }
        let (root, tops) = (PathBuf::from(root), tops.to_vec());
        Ok(files::outside(move |fs| {
            let mut sums: HashMap<&[u8], UntrackedSum> = tops
                .iter()
                .map(|top| (&top[..], UntrackedSum::default()))
                .collect();
            for file in &files {
                let mut owner = &file[..];
                loop {
                    if let Some(sum) = sums.get_mut(owner) {
                        sum.add(fs, &root.join(disk::path_of(file)));
                        break;
                    }
                    let parent = owner.strip_suffix(b"/").unwrap_or(owner);
                    match parent.rfind_byte(b'/') {
                        Some(slash) => owner = &parent[..=slash],
                        None => break,
                    }
                }
            }
            tops.iter()
                .filter_map(|top| {
                    let reason = sums[&top[..]].over(top.ends_with(b"/"), limits)?;
                    Some(LeftOut {
                        path: top.clone(),
                        reason,
                    })
                })
                .collect()
        })
        .await)
    }

    /// One answer for each spec, such as a commit and a path joined by a colon.
    pub async fn read_blobs(
        &self,
        ctx: &CancelCtx,
        root: &str,
        specs: &[BString],
    ) -> Result<Vec<Blob>> {
        if specs.is_empty() {
            return Ok(Vec::new());
        }
        let asked = specs.iter().flat_map(|spec| [&spec[..], b"\n"].concat());
        let args = args_of(&["cat-file", "--batch"]);
        let out = self
            .output_with_env(ctx, Operation::Diff, root, &[], Some(asked.collect()), args)
            .await?;
        let mut rest = &out[..];
        let mut blobs = Vec::with_capacity(specs.len());
        for spec in specs {
            let cut =
                |what: &str, why: &str| Error::new(format!("git cat-file: {what} {spec}: {why}"));
            let end = rest
                .find_byte(b'\n')
                .ok_or_else(|| cut("answer for", "EOF"))?;
            let header = &rest[..end];
            rest = &rest[end + 1..];
            let fields: Vec<&[u8]> = header.fields().collect();
            let [_, kind, size] = fields[..] else {
                blobs.push(None);
                continue;
            };
            let Ok(size) = text(size).parse::<usize>() else {
                let header = quote(&(text(header) + "\n"));
                return Err(Error::new(format!("git cat-file: header {header}")));
            };
            if rest.len() < size + 1 {
                let why = if rest.is_empty() {
                    "EOF"
                } else {
                    "unexpected EOF"
                };
                return Err(cut("content of", why));
            }
            blobs.push((kind == b"blob").then(|| rest[..size].to_vec()));
            rest = &rest[size + 1..];
        }
        Ok(blobs)
    }

    pub async fn tree_changes(
        &self,
        ctx: &CancelCtx,
        root: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<FileChange>> {
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "-M",
            "--no-ext-diff",
            "--raw",
            "--numstat",
            from,
            to,
        ];
        let out = self.ask(ctx, Operation::Diff, root, &args).await?;
        Ok(parse_changes(&out))
    }

    /// The changes from one tree to the other by path: a file that moved is one that goes and one that comes.
    pub async fn path_changes(
        &self,
        ctx: &CancelCtx,
        root: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<FileChange>> {
        let args = [
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--raw",
            "--numstat",
            from,
            to,
        ];
        let out = self.ask(ctx, Operation::Diff, root, &args).await?;
        Ok(parse_changes(&out))
    }

    /// The change of one file from one tree to the other, as a unified diff.
    pub async fn path_diff(
        &self,
        ctx: &CancelCtx,
        root: &str,
        from: &str,
        to: &str,
        path: &str,
    ) -> Result<BString> {
        let args = [
            "--literal-pathspecs",
            "diff-tree",
            "-r",
            "-p",
            "--no-renames",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            "--no-commit-id",
            from,
            to,
            "--",
            path,
        ];
        Ok(self.ask(ctx, Operation::Diff, root, &args).await?.into())
    }

    pub async fn worktree_changes(
        &self,
        ctx: &CancelCtx,
        root: &str,
        from: &str,
        limits: UntrackedLimits,
    ) -> Result<Vec<FileChange>> {
        let (index, _) = self.stage_worktree(ctx, root, limits).await?;
        let args = args_of(&[
            "diff",
            "--cached",
            "-z",
            "-M",
            "--no-ext-diff",
            "--raw",
            "--numstat",
            from,
            "--",
        ]);
        let out = self
            .output_with_env(ctx, Operation::Diff, root, &index.env(), None, args)
            .await;
        index.remove().await;
        Ok(parse_changes(&out?))
    }
}

#[derive(Default)]
struct UntrackedSum {
    files: usize,
    bytes: i64,
    biggest: i64,
}

impl UntrackedSum {
    fn add(&mut self, fs: &Fs, file: &Path) {
        let size = disk::lstat(fs, file).map_or(0, |info| info.len() as i64);
        self.files += 1;
        self.bytes += size;
        self.biggest = self.biggest.max(size);
    }

    fn over(&self, is_dir: bool, limits: UntrackedLimits) -> Option<String> {
        if self.files > limits.files {
            return Some(format!(
                "{} untracked files, over the limit of {}",
                self.files, limits.files
            ));
        }
        if self.bytes > limits.bytes {
            return Some(format!(
                "{} untracked, over the limit of {}",
                megabytes(self.bytes),
                megabytes(limits.bytes)
            ));
        }
        (!is_dir && self.biggest > limits.file_bytes).then(|| {
            format!(
                "{}, over the limit of {} for one untracked file",
                megabytes(self.biggest),
                megabytes(limits.file_bytes)
            )
        })
    }
}

pub(super) fn megabytes(bytes: i64) -> String {
    format!("{:.1} MB", bytes as f64 / f64::from(1 << 20))
}

pub(super) fn split_nul(out: &[u8]) -> Vec<&[u8]> {
    out.split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .collect()
}

pub(super) fn parse_changes(out: &[u8]) -> Vec<FileChange> {
    let mut parts = out.split(|byte| *byte == 0).peekable();
    let mut changes: Vec<FileChange> = Vec::new();
    let mut at: BTreeMap<BString, usize> = BTreeMap::new();
    while let Some(part) = parts.next() {
        if part.starts_with(b":") {
            let status = part.fields().last().map(|field| field[0]);
            let (Some(status), Some(old_path)) = (status, parts.next()) else {
                break;
            };
            let mut change = FileChange {
                status,
                path: old_path.into(),
                old_path: old_path.into(),
                ..FileChange::default()
            };
            if matches!(status, b'R' | b'C')
                && let Some(path) = parts.next()
            {
                change.path = path.into();
            }
            at.insert(change.path.clone(), changes.len());
            changes.push(change);
            continue;
        }
        let fields: Vec<&[u8]> = part.splitn(3, |byte| *byte == b'\t').collect();
        let [added, removed, mut path] = fields[..] else {
            continue;
        };
        if path.is_empty() {
            let mut names = parts.clone();
            if let (Some(_), Some(renamed)) = (names.next(), names.next()) {
                path = renamed;
                parts = names;
            }
        }
        let Some(change) = at.get(path.as_bstr()).map(|index| &mut changes[*index]) else {
            continue;
        };
        if added == b"-" {
            change.binary = true;
        } else {
            let number = |field: &[u8]| text(field).parse().unwrap_or(0);
            (change.added, change.removed) = (number(added), number(removed));
        }
    }
    changes
}
