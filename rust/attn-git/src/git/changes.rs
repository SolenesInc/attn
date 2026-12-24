use std::path::PathBuf;

use attn_rt::CancelCtx;
use attn_rt::golang::quote;

use super::command::{Client, Operation, text};
use super::snapshot::split_nul;
use crate::Result;
use crate::disk::path_of;
use crate::error::Error;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeChanges {
    pub head: String,
    pub dirty: Vec<PathBuf>,
    pub moved: Vec<PathBuf>,
}

impl Client {
    pub async fn worktree_changes_since(
        &self,
        ctx: &CancelCtx,
        folder: &str,
        since: &str,
    ) -> Result<WorktreeChanges> {
        let args = ["rev-parse", "--show-prefix", "HEAD"];
        let out = self.output(ctx, Operation::Metadata, folder, &args).await?;
        let lines: Vec<&[u8]> = out
            .strip_suffix(b"\n")
            .unwrap_or(&out)
            .split(|byte| *byte == b'\n')
            .collect();
        let [prefix, head] = lines[..] else {
            return Err(Error::new(format!(
                "git rev-parse --show-prefix HEAD in {folder} answered {}, want the folder's prefix and the commit",
                quote(&text(&out))
            )));
        };
        let top = PathBuf::from(attn_rt::golang::filepath::clean(folder));
        let under = |path: &[u8]| -> PathBuf {
            let path = top.join(path_of(path.strip_prefix(prefix).unwrap_or(path)));
            path.components().collect()
        };
        let mut changes = WorktreeChanges {
            head: text(head),
            ..WorktreeChanges::default()
        };
        let args = [
            "--no-optional-locks",
            "status",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--",
            ".",
        ];
        let status = self.output(ctx, Operation::Status, folder, &args).await?;
        let entries = split_nul(&status).into_iter();
        changes.dirty = entries
            .filter(|entry| entry.len() > 3)
            .map(|entry| under(&entry[3..]))
            .collect();
        if since.is_empty() || since == changes.head {
            return Ok(changes);
        }
        let args = [
            "diff",
            "--name-only",
            "--no-renames",
            "-z",
            since,
            &changes.head,
            "--",
            ".",
        ];
        let diff = self.output(ctx, Operation::Diff, folder, &args).await?;
        changes.moved = split_nul(&diff).into_iter().map(under).collect();
        Ok(changes)
    }
}
