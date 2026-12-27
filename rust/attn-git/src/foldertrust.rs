//! Which folder an agent program is asked to trust for a checkout.

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{is_local, rel};
use serde::{Deserialize, Serialize};

use crate::git::{canonicalize_path, repository_top, repository_worktrees};

/// Where agents of a profile started a conversation: the folders and the origins of their repositories.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Worked {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub directories: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub origins: Vec<String>,
}

enum Known {
    Trusted,
    No,
    /// Trusted when an agent worked in a clone with the origin of this repository.
    ByOrigin(String),
}

/// Whether the user is known to trust the folder: it is at or under a trusted root, or an agent worked in it, in its
/// repository, or in a clone with the same origin. The origin is asked for only when nothing else decides.
pub async fn trusts<F>(
    folder: &str,
    roots: Vec<String>,
    worked: &Worked,
    origin_of: impl FnOnce(String) -> F,
) -> bool
where
    F: Future<Output = String>,
{
    let (folder, directories) = (folder.to_string(), worked.directories.clone());
    match files::outside(move |fs| known(fs, &folder, &roots, &directories)).await {
        Known::Trusted => true,
        Known::No => false,
        Known::ByOrigin(repository) => {
            let origin = origin_of(repository).await;
            !origin.is_empty() && worked.origins.contains(&origin)
        }
    }
}

fn known(fs: &Fs, folder: &str, roots: &[String], directories: &[String]) -> Known {
    let folder = canonicalize_path(fs, folder);
    let mut roots = roots.iter().filter(|root| !root.is_empty());
    if roots.any(|root| within(&canonicalize_path(fs, root), &folder))
        || directories.contains(&folder)
    {
        return Known::Trusted;
    }
    let top = repository_top(fs, &folder);
    if top.is_empty() {
        return Known::No;
    }
    let mut worktrees = repository_worktrees(fs, &top);
    let in_a_worktree =
        |directory: &String| worktrees.iter().any(|worktree| within(worktree, directory));
    if directories.iter().any(in_a_worktree) {
        return Known::Trusted;
    }
    if worktrees.is_empty() {
        return Known::No;
    }
    Known::ByOrigin(worktrees.swap_remove(0))
}

fn within(folder: &str, path: &str) -> bool {
    rel(folder, path).is_ok_and(|way| way == "." || is_local(&way))
}
