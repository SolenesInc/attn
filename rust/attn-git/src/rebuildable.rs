//! What a plugin can make again in a checkout, so that nobody has to keep it.

use std::io::ErrorKind;
use std::path::Path;

use attn_rt::files::Fs;
use attn_rt::gojson;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, quote};
use serde::{Deserialize, Serialize};

use crate::git;

gojson::from_json! {
    pub struct Claim {
        pub path: String,
        pub from: String,
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rebuildable {
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha256: String,
}

pub fn pin_rebuildable(fs: &Fs, root: &str, claims: &[Claim]) -> Result<Vec<Rebuildable>, String> {
    claims.iter().map(|claim| pinned(fs, root, claim)).collect()
}

fn pinned(fs: &Fs, root: &str, claim: &Claim) -> Result<Rebuildable, String> {
    let named = quote(&claim.path);
    let rel = filepath::clean(&claim.path);
    let parts: Vec<&str> = rel.split('/').collect();
    if claim.path.is_empty() || filepath::is_abs(&rel) || matches!(parts[0], "." | ".." | ".git") {
        return Err(format!(
            "rebuildable {named} is not a path inside the checkout"
        ));
    }
    let mut at = root.to_string();
    let mut found = None;
    for (i, part) in parts.iter().enumerate() {
        at = filepath::join(&[&at, part]);
        found = match fs.symlink_metadata(&at) {
            Ok(info) => Some(info),
            Err(err) if err.kind() == ErrorKind::NotFound => None,
            Err(err) => return Err(PathError::new("lstat", &at, err).to_string()),
        };
        let Some(info) = &found else { break };
        if i < parts.len() - 1 && info.is_symlink() {
            let link = parts[..=i].join("/");
            return Err(format!(
                "rebuildable {named} is reached through the link {link}"
            ));
        }
    }
    let sha256 = if !claim.from.is_empty() {
        let made = filepath::join(&[root, &rel]);
        let made = Path::new(&made);
        git::same_bytes(fs, made, &claim.from, root)
            .and_then(|()| git::file_sum(fs, made))
            .map_err(|err| format!("rebuildable {named}: {err}"))?
    } else if found.is_some_and(|info| !info.is_dir()) {
        return Err(format!(
            "rebuildable {named} is not a directory and names no source to copy it from"
        ));
    } else {
        String::new()
    };
    Ok(Rebuildable {
        path: claim.path.clone(),
        from: claim.from.clone(),
        sha256,
    })
}
