use std::os::unix::fs::MetadataExt;

use attn_rt::CancelCtx;
use attn_rt::files;
use bstr::BString;
use sha2::{Digest, Sha256};

use super::command::{Client, Operation, args_of};
use super::repository::canonical;
use super::snapshot::split_nul;
use crate::Result;
use crate::disk;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: BString,
    pub status: String,
    pub bytes: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangedWork {
    pub files: Vec<ChangedFile>,
    pub token: String,
}

impl ChangedWork {
    pub fn bytes(&self) -> i64 {
        self.files.iter().map(|file| file.bytes).sum()
    }
}

/// The first half of the sum in hexadecimal.
pub(super) fn token(sum: Sha256) -> String {
    let sum = sum.finalize();
    sum[..16].iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Client {
    pub async fn changed_work(&self, ctx: &CancelCtx, path: &str) -> Result<ChangedWork> {
        let root = canonical(path).await;
        let quiet = [("GIT_OPTIONAL_LOCKS", "0")];
        let ask = async |op, args: &[&str]| {
            self.output_with_env(ctx, op, &root, &quiet, None, args_of(args))
                .await
        };
        let status = ["status", "--porcelain", "-z", "--untracked-files=all"];
        let status = ask(Operation::Status, &status).await?;
        let head = ["rev-parse", "--verify", "--quiet", "HEAD"];
        let head = ask(Operation::Metadata, &head).await?;
        let staged = ["diff", "--cached", "--raw", "-z", "--no-abbrev"];
        let staged = ask(Operation::Status, &staged).await?;
        let mut sum = Sha256::new();
        for part in [&head, &staged] {
            sum.update(part);
            sum.update([0]);
        }
        files::outside(move |fs| {
            let mut files = Vec::new();
            let mut entries = split_nul(&status).into_iter();
            while let Some(entry) = entries.next() {
                if entry.len() < 4 {
                    continue;
                }
                let mut file = ChangedFile {
                    status: String::from_utf8_lossy(&entry[..2]).into_owned(),
                    path: entry[3..].into(),
                    bytes: 0,
                };
                if matches!(entry[0], b'R' | b'C') {
                    entries.next();
                }
                sum.update(&entry[..2]);
                sum.update([0]);
                sum.update(&file.path);
                sum.update([0]);
                match disk::lstat(fs, disk::inside(&root, file.path.as_ref())) {
                    Err(err) if err.not_found() => sum.update(b"gone\0"),
                    Err(err) => return Err(err),
                    Ok(info) => {
                        if info.is_file() {
                            file.bytes = info.size() as i64;
                        }
                        let seconds = info.mtime().wrapping_mul(1_000_000_000);
                        let modified = seconds.wrapping_add(info.mtime_nsec());
                        let mode = disk::go_mode(&info);
                        sum.update(format!("{}\0{modified}\0{mode:o}\0", info.size()));
                    }
                }
                files.push(file);
            }
            files.sort_by(|a, b| a.path.cmp(&b.path));
            Ok(ChangedWork {
                files,
                token: token(sum),
            })
        })
        .await
    }
}
