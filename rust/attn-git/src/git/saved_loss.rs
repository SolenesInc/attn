use std::collections::{BTreeMap, HashMap, HashSet};

use attn_rt::CancelCtx;
use attn_rt::files;
use bstr::{BString, ByteSlice};
use sha2::{Digest, Sha256};

use super::changed_files::{ChangedFile, token};
use super::checkout_save::{Generation, NO_LAZY_FETCH, SavedCheckout};
use super::command::{Client, Operation, args_of, text};
use super::snapshot::split_nul;
use crate::Result;
use crate::disk;
use crate::error::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostCommit {
    pub commit: String,
    pub subject: String,
}

/// What would be lost with a saved checkout.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedLoss {
    pub held: bool,
    pub commits: Vec<LostCommit>,
    pub files: Vec<ChangedFile>,
    pub token: String,
}

impl SavedLoss {
    pub fn bytes(&self) -> i64 {
        self.files.iter().map(|file| file.bytes).sum()
    }
}

struct RawChange {
    status: u8,
    oid: String,
    path: BString,
}

fn is_null(oid: &str) -> bool {
    oid.bytes().all(|byte| byte == b'0')
}

impl Client {
    pub async fn saved_checkout_loss(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        saved: &SavedCheckout,
    ) -> Result<SavedLoss> {
        let not_held = || SavedLoss {
            token: loss_token(&saved.commit, &[], &[]),
            ..SavedLoss::default()
        };
        let looked = repo_dir.to_string();
        let looked = files::outside(move |fs| disk::stat(fs, &looked)).await;
        if looked.is_err_and(|err| err.not_found()) {
            return Ok(not_held());
        }
        if self
            .saved_ref_commit(ctx, repo_dir, &saved.reference)
            .await?
            != saved.commit
        {
            return Ok(not_held());
        }
        let generation = self.read_generation(ctx, repo_dir, &saved.commit).await?;
        let commits = self
            .unreached_commits(ctx, repo_dir, &generation.state.head)
            .await?;
        let files = self.saved_changes(ctx, repo_dir, &generation).await?;
        Ok(SavedLoss {
            held: true,
            token: loss_token(&saved.commit, &commits, &files),
            commits,
            files,
        })
    }

    async fn unreached_commits(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        head: &str,
    ) -> Result<Vec<LostCommit>> {
        let args = [
            "log",
            "--format=%H%x00%s",
            head,
            "--not",
            "--branches",
            "--remotes",
            "--tags",
            "--",
        ];
        let out = self.ask(ctx, Operation::Metadata, repo_dir, &args).await?;
        let lines = out.trim().split(|byte| *byte == b'\n');
        Ok(lines
            .filter_map(|line| line.split_once_str("\0"))
            .map(|(commit, subject)| LostCommit {
                commit: text(commit),
                subject: text(subject),
            })
            .collect())
    }

    async fn saved_changes(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        generation: &Generation,
    ) -> Result<Vec<ChangedFile>> {
        struct Change {
            index: u8,
            work: u8,
            oid: String,
        }
        let state = &generation.state;
        let staged = self.raw_diff(ctx, repo_dir, &state.head, &generation.index_tree);
        let staged = staged.await?;
        let unstaged = self.raw_diff(ctx, repo_dir, &generation.index_tree, &generation.work_tree);
        let unstaged = unstaged.await?;
        let skipped: HashSet<&BString> = state.skip.iter().collect();
        let mut changes: BTreeMap<BString, Change> = BTreeMap::new();
        for change in staged {
            let kept = Change {
                index: change.status,
                work: b' ',
                oid: change.oid,
            };
            changes.insert(change.path, kept);
        }
        for change in unstaged {
            if change.status == b'D' && skipped.contains(&change.path) {
                continue;
            }
            let kept = changes.entry(change.path).or_insert_with(|| Change {
                index: b' ',
                work: b' ',
                oid: String::new(),
            });
            kept.work = change.status;
            if !is_null(&change.oid) {
                kept.oid = change.oid;
            }
        }
        let mut entries: Vec<(BString, String, String)> = changes
            .into_iter()
            .map(|(path, change)| (path, text(&[change.index, change.work]), change.oid))
            .collect();
        let untracked = state.untracked.iter();
        entries.extend(untracked.map(|entry| (entry.path.clone(), "??".into(), entry.oid.clone())));
        entries.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        let oids = entries.iter().map(|(_, _, oid)| &oid[..]);
        let sizes = self.blob_sizes(ctx, repo_dir, oids.collect()).await?;
        Ok(entries
            .into_iter()
            .map(|(path, status, oid)| ChangedFile {
                path,
                status,
                bytes: sizes.get(&oid).copied().unwrap_or_default(),
            })
            .collect())
    }

    async fn raw_diff(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        from: &str,
        to: &str,
    ) -> Result<Vec<RawChange>> {
        let args = [
            "diff",
            "--raw",
            "-z",
            "--no-abbrev",
            "--no-renames",
            from,
            to,
        ];
        let out = self.ask(ctx, Operation::Diff, repo_dir, &args).await?;
        split_nul(&out)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|record| {
                let fields: Vec<&[u8]> = record[0].fields().collect();
                let [_, _, _, oid, status] = fields[..] else {
                    let shown = attn_rt::golang::quote(&text(record[0]));
                    return Err(Error::new(format!("diff --raw record {shown}")));
                };
                Ok(RawChange {
                    status: status[0],
                    oid: text(oid),
                    path: record[1].into(),
                })
            })
            .collect()
    }

    async fn blob_sizes(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        oids: Vec<&str>,
    ) -> Result<HashMap<String, i64>> {
        let asked: String = oids
            .iter()
            .filter(|oid| !is_null(oid))
            .map(|oid| format!("{oid}\n"))
            .collect();
        if asked.is_empty() {
            return Ok(HashMap::new());
        }
        let out = self
            .output_with_env(
                ctx,
                Operation::Diff,
                repo_dir,
                &NO_LAZY_FETCH,
                Some(asked.into_bytes()),
                args_of(&["cat-file", "--batch-check"]),
            )
            .await?;
        let answers = text(&out);
        Ok(answers
            .lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let [oid, _, size] = fields[..] else {
                    return None;
                };
                Some((oid.to_string(), size.parse().unwrap_or(0)))
            })
            .collect())
    }
}

pub(super) fn loss_token(commit: &str, commits: &[LostCommit], files: &[ChangedFile]) -> String {
    let mut sum = Sha256::new();
    sum.update(format!("{commit}\0"));
    for lost in commits {
        sum.update(format!("c\0{}\0", lost.commit));
    }
    for file in files {
        sum.update(format!("f\0{}\0", file.status));
        sum.update(&file.path);
        sum.update(format!("\0{}\0", file.bytes));
    }
    token(sum)
}
