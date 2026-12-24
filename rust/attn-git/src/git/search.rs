use std::collections::HashMap;

use attn_rt::CancelCtx;
use bstr::{BStr, BString, ByteSlice, ByteVec};
use tokio::io::AsyncBufReadExt;

use super::command::{
    Client, Env, GitProcess, Operation, args_of, launch, merged_env, with_stderr,
};
use super::snapshot::split_nul;
use crate::Result;
use crate::process::{BoxFutureOf, Reader, Stdout};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrepHit {
    pub path: BString,
    pub line: i64,
    pub text: BString,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrepResult {
    pub hits: Vec<GrepHit>,
    /// The files with more hits than were asked of one file.
    pub crowded: Vec<BString>,
    pub more: bool,
}

struct GrepReader<'a> {
    query: &'a str,
    per_file: usize,
    limit: usize,
    line_bytes: usize,
    in_file: HashMap<BString, usize>,
    result: GrepResult,
}

impl GrepReader<'_> {
    /// True when there are more hits than were asked for.
    fn see(&mut self, mut hit: GrepHit) -> bool {
        let count = self.in_file.entry(hit.path.clone()).or_default();
        *count += 1;
        if *count <= self.per_file {
            if self.result.hits.len() == self.limit {
                self.result.more = true;
                return true;
            }
            hit.text = around_match(hit.text.as_ref(), self.query, self.line_bytes);
            self.result.hits.push(hit);
        } else if *count == self.per_file + 1 {
            self.result.crowded.push(hit.path);
        }
        false
    }
}

impl Reader for GrepReader<'_> {
    fn read<'a>(&'a mut self, stdout: &'a mut Stdout) -> BoxFutureOf<'a, bool> {
        Box::pin(async move {
            loop {
                let mut record = Vec::new();
                let read = stdout.read_until(b'\n', &mut record).await;
                if grep_hit(&record).is_some_and(|hit| self.see(hit)) {
                    return true;
                }
                if read.is_err() || !record.ends_with(b"\n") {
                    return false;
                }
            }
        })
    }
}

impl Client {
    pub async fn list_files(&self, ctx: &CancelCtx, root: &str) -> Result<Vec<BString>> {
        self.list(ctx, root, vec![]).await
    }

    pub async fn list_files_matching(
        &self,
        ctx: &CancelCtx,
        root: &str,
        globs: &[&str],
    ) -> Result<Vec<BString>> {
        let globs = globs.iter().map(|glob| format!(":(glob){glob}").into());
        self.list(
            ctx,
            root,
            std::iter::once("--".into()).chain(globs).collect(),
        )
        .await
    }

    async fn list(&self, ctx: &CancelCtx, root: &str, which: Vec<BString>) -> Result<Vec<BString>> {
        let mut args = args_of(&[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ]);
        args.extend(which);
        let out = self
            .output_with_env(ctx, Operation::Metadata, root, &[], None, args)
            .await?;
        Ok(split_nul(&out).into_iter().map(BString::from).collect())
    }

    pub async fn grep(
        &self,
        ctx: &CancelCtx,
        root: &str,
        query: &str,
        per_file: usize,
        limit: usize,
        line_bytes: usize,
    ) -> Result<GrepResult> {
        let mut reader = GrepReader {
            query,
            per_file,
            limit,
            line_bytes,
            in_file: HashMap::new(),
            result: GrepResult::default(),
        };
        let args = args_of(&[
            "grep",
            "-z",
            "-n",
            "-I",
            "-F",
            "-i",
            "--untracked",
            "--no-color",
            "-e",
            query,
            "--",
        ]);
        let env: Env = merged_env::<&str, &str>(&[]);
        let process = GitProcess {
            dir: root,
            env: Some(env),
            read: Some(&mut reader),
            ..GitProcess::default()
        };
        let op = Operation::Metadata;
        match launch(ctx, op, op.timeout(), process, args).await {
            Ok(_) => Ok(reader.result),
            Err(failed) if failed.error.exited_with(1) => Ok(GrepResult::default()),
            Err(failed) => Err(with_stderr("grep", failed.error)),
        }
    }
}

fn grep_hit(record: &[u8]) -> Option<GrepHit> {
    let record = record.strip_suffix(b"\n").unwrap_or(record);
    let parts: Vec<&[u8]> = record.splitn(3, |byte| *byte == 0).collect();
    let [path, line, text] = parts[..] else {
        return None;
    };
    Some(GrepHit {
        path: path.into(),
        line: std::str::from_utf8(line).ok()?.parse().ok()?,
        text: text.trim_end_with(|c| c == '\r').into(),
    })
}

/// Go's strings.ToLower, where each byte that is not text counts as a character of three bytes.
fn lower(text: &[u8]) -> Vec<u8> {
    let mut lower = Vec::with_capacity(text.len());
    for chunk in text.utf8_chunks() {
        lower.push_str(attn_rt::golang::text::to_lower(chunk.valid()));
        lower.push_str("\u{fffd}".repeat(chunk.invalid().len()));
    }
    lower
}

pub(super) fn around_match(line: &BStr, query: &str, width: usize) -> BString {
    if line.len() <= width {
        return line.into();
    }
    let lowered = lower(line);
    let at = if lowered.len() == line.len() {
        lowered.find(lower(query.as_bytes())).unwrap_or(0)
    } else {
        0
    };
    let start = rune_start(line, at.saturating_sub(width / 8));
    let end = rune_start(line, line.len().min(start + width));
    let mut part = BString::from(&line[start..end]);
    if start > 0 {
        part.insert_str(0, "…");
    }
    if end < line.len() {
        part.push_str("…");
    }
    part
}

fn rune_start(text: &[u8], mut at: usize) -> usize {
    while at > 0 && at < text.len() && text[at] & 0xc0 == 0x80 {
        at -= 1;
    }
    at
}
