use attn_rt::CancelCtx;
use attn_rt::golang::filepath::clean;
use attn_rt::golang::pathmatch::matches;
use attn_rt::golang::quote;
use bstr::{BStr, BString, ByteSlice};

use super::command::{Client, Operation, text, trimmed};
use crate::Result;
use crate::error::Error;

pub const REBUILDABLE_FILE: &str = ".attn/rebuildable";

/// The path patterns that a repository declares as output its own tools make again.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rebuildable(pub Vec<BString>);

pub(super) fn parse_rebuildable(content: &[u8]) -> Result<Rebuildable> {
    let mut patterns = Vec::new();
    for line in content.split_str("\n").map(ByteSlice::trim) {
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        let pattern = line.trim_with(|c| c == '/');
        let words = text(pattern);
        if matches(pattern, b"").is_err()
            || pattern.is_empty()
            || clean(&words) != words
            || matches!(pattern, b"." | b"..")
            || pattern.starts_with(b"../")
        {
            return Err(Error::new(format!(
                "{REBUILDABLE_FILE}: {} is not a path pattern inside the repository",
                quoted(line)
            )));
        }
        patterns.push(pattern.into());
    }
    Ok(Rebuildable(patterns))
}

/// Go's %q, which shows a byte that is not text as \xe9.
fn quoted(line: &[u8]) -> String {
    let mut shown = String::from("\"");
    for chunk in line.utf8_chunks() {
        let valid = quote(chunk.valid());
        shown.push_str(&valid[1..valid.len() - 1]);
        for byte in chunk.invalid() {
            shown.push_str(&format!("\\x{byte:02x}"));
        }
    }
    shown + "\""
}

impl Rebuildable {
    /// True when a pattern matches the entry or a folder above it.
    pub fn covers(&self, entry: &BStr) -> bool {
        let mut at: &[u8] = entry.strip_suffix(b"/").unwrap_or(entry);
        while !matches!(at, b"" | b"." | b"/") {
            if self
                .0
                .iter()
                .any(|pattern| matches(pattern, at) == Ok(true))
            {
                return true;
            }
            at = at.rfind_byte(b'/').map_or(b"", |slash| &at[..slash]);
        }
        false
    }
}

impl Client {
    pub async fn rebuildable_at(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        revision: &str,
    ) -> Result<Rebuildable> {
        let args = [
            "ls-tree",
            "--full-tree",
            "--name-only",
            revision,
            "--",
            REBUILDABLE_FILE,
        ];
        let listed = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        if trimmed(&listed).is_empty() {
            return Ok(Rebuildable::default());
        }
        let blob = format!("{revision}:{REBUILDABLE_FILE}");
        let args = ["cat-file", "blob", &blob];
        let content = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        parse_rebuildable(&content)
    }
}
