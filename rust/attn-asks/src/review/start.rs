use std::io::{ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;

use attn_git::git::{Client, UntrackedLimits};
use attn_protocol::{ReviewLeftOut, ReviewStartResult};
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base as base_name, dir as folder_of, is_abs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::tolerant_text;
use sha2::{Digest, Sha256};

use super::grammar::{FRAME_BRIEF, Frontmatter, frontmatter};
use crate::disk;

/// Keep a forgotten build or package store out of a snapshot. Measured across the 341 repositories and worktrees on the
/// user's Mac on 2026-11-10: a healthy change carries at most 70 untracked files, 5.7 MB in all, 486 KB for the biggest.
/// The worktrees past them held a package store (20,922 files, 298 MB) and an investigation's logs (81 files, 435 MB).
pub const UNTRACKED_LIMITS: UntrackedLimits = UntrackedLimits {
    files: 1000,
    bytes: 64 << 20,
    file_bytes: 16 << 20,
};

fn ref_prefix(document: &str) -> String {
    let sum = Sha256::digest(document);
    let id: String = sum[..8].iter().map(|byte| format!("{byte:02x}")).collect();
    format!("refs/attn/review/{id}")
}

pub fn head_ref(document: &str) -> String {
    ref_prefix(document) + "/head"
}

pub fn sent_ref(document: &str) -> String {
    ref_prefix(document) + "/sent"
}

/// Takes a snapshot of the working tree and writes what the review compares into the document's frontmatter.
pub async fn start(
    ctx: &CancelCtx,
    client: &Client,
    document: &str,
    dir: &str,
    base: &str,
) -> Result<ReviewStartResult, String> {
    if !is_abs(document) {
        return Err(format!("document path must be absolute: {document}"));
    }
    let root = client.repo_root(ctx, dir).await;
    let root = root.map_err(|err| format!("{dir} is not inside a git repository: {err}"))?;
    let path = document.to_string();
    let text = match files::outside(move |fs| disk::read(fs, &path)).await {
        Err(err) if err.err.kind() == ErrorKind::NotFound => None,
        read => Some(read.map_err(|err| err.to_string())?),
    };
    let created = text.is_none();
    let text = text.unwrap_or_default();
    let meta = frontmatter(&tolerant_text(&text));
    if meta.body_start == 0 && text.starts_with(b"---") {
        return Err(format!(
            "{document} opens a frontmatter block with --- and never closes it. Close it with a --- line"
        ));
    }
    let base = start_base(ctx, client, &root, document, base, &meta).await?;
    let message = format!("attn review head of {document}");
    let name = head_ref(document);
    let taken = client.snapshot_worktree(ctx, &root, &name, &message, UNTRACKED_LIMITS);
    let taken = taken.await;
    let (head, left_out) = taken.map_err(|err| format!("snapshot {root}: {err}"))?;
    let frame = match meta.value("frame") {
        "" => FRAME_BRIEF,
        frame => frame,
    };
    let values = [
        ("attn", "review"),
        ("frame", frame),
        ("repository", &root),
        ("base", &base),
        ("head", &head),
    ];
    let written = rewrite_frontmatter(&text, meta.body_start, &values);
    let path = document.to_string();
    let written = files::outside(move |fs| write_atomically(fs, &path, &written)).await;
    written.map_err(|err| err.to_string())?;
    let left_out = left_out.into_iter().map(|left| ReviewLeftOut {
        path: tolerant_text(&left.path).into(),
        reason: left.reason,
    });
    Ok(ReviewStartResult {
        document: document.into(),
        repository: root,
        created,
        base: Some(base).filter(|base| !base.is_empty()),
        head,
        left_out: left_out.collect(),
    })
}

/// Remembers the head that was sent, for the next start to take as its base.
pub async fn mark_sent(
    ctx: &CancelCtx,
    client: &Client,
    document: &str,
    text: &str,
) -> Result<(), String> {
    let meta = frontmatter(text);
    let (Some(root), Some(head)) = (meta.absolute("repository"), meta.get("head")) else {
        return Err(format!(
            "{document} names no repository or head in its frontmatter. Run `attn review start {document}` from the repository under review"
        ));
    };
    let (root, head) = (&root.value, &head.value);
    let commit = client.resolve_commit(ctx, root, head).await;
    let commit = commit.map_err(|err| format!("the reviewed head {head}: {err}"))?;
    let name = sent_ref(document);
    let marked = client.update_ref(ctx, root, &name, &commit).await;
    marked.map_err(|err| err.to_string())
}

/// The commit that was asked for, or the head that was sent last, or the base that the document names. None is "".
async fn start_base(
    ctx: &CancelCtx,
    client: &Client,
    root: &str,
    document: &str,
    asked: &str,
    meta: &Frontmatter,
) -> Result<String, String> {
    if !asked.is_empty() {
        let commit = client.resolve_commit(ctx, root, asked).await;
        return commit.map_err(|err| format!("--base {asked}: {err}"));
    }
    if let Ok(sent) = client.resolve_commit(ctx, root, &sent_ref(document)).await {
        return Ok(sent);
    }
    let named = meta.value("base");
    if named.is_empty() || meta.value("repository") != root {
        return Ok(String::new());
    }
    let commit = client.resolve_commit(ctx, root, named).await;
    commit.map_err(|err| format!("the document's base {named}: {err}. Pass one with --base"))
}

/// The text with these values in its frontmatter, and every other byte as it was. A key without a value goes.
fn rewrite_frontmatter(text: &[u8], body_start: usize, values: &[(&str, &str)]) -> Vec<u8> {
    let mut lines = text.split_inclusive(|&byte| byte == b'\n');
    let header: Vec<&[u8]> = lines.by_ref().take(body_start).collect();
    let mut out = b"---\n".to_vec();
    let mut written = Vec::new();
    for line in header
        .get(1..body_start.saturating_sub(1))
        .unwrap_or_default()
    {
        let line = line.strip_suffix(b"\n").unwrap_or(line);
        let text = tolerant_text(line);
        let ours = text
            .split_once(':')
            .and_then(|(key, _)| values.iter().find(|(ours, _)| *ours == key.trim()));
        let Some((key, value)) = ours else {
            out.extend(line);
            out.push(b'\n');
            continue;
        };
        if !written.contains(key) && !value.is_empty() {
            out.extend(format!("{key}: {value}\n").bytes());
        }
        written.push(*key);
    }
    for (key, value) in values {
        if !written.contains(key) && !value.is_empty() {
            out.extend(format!("{key}: {value}\n").bytes());
        }
    }
    out.extend(b"---\n");
    out.extend(lines.flatten());
    out
}

fn write_atomically(fs: &Fs, path: &str, content: &[u8]) -> Result<(), PathError> {
    let mode = fs.metadata(path).map(|info| info.permissions());
    let mode = mode.map_or(0o644, |permissions| permissions.mode() & 0o777);
    let folder = folder_of(path);
    fs.create_dir_all(&folder, 0o755)
        .map_err(|err| PathError::new("mkdir", &folder, err))?;
    let prefix = format!(".{}.", base_name(path));
    let (mut file, made) = fs
        .create_temp(&folder, &prefix)
        .map_err(|err| PathError::new("open", &format!("{folder}/{prefix}"), err))?;
    let made = made.to_string_lossy().into_owned();
    let put = || {
        file.write_all(content)
            .map_err(|err| PathError::new("write", &made, err))?;
        files::close(file).map_err(|err| PathError::new("close", &made, err))?;
        fs.set_permissions(&made, PermissionsExt::from_mode(mode))
            .map_err(|err| PathError::new("chmod", &made, err))?;
        disk::rename(fs, &made, path)
    };
    let put = put();
    if put.is_err() {
        let _ = fs.remove_file(&made);
    }
    put
}
