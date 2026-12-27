use std::path::Path;

use attn_git::git;
use attn_rt::files;
use attn_store::{Rebuildable, SavedCheckout, SetupPlugins};
use serde::Serialize;

pub const CALL_TIMER: &str = "worktree-plugin-call";

/// What a plugin hears before a worktree is made, and what one that makes it is asked for.
#[derive(Debug, Clone, Default, Serialize)]
pub struct BeforeCreate {
    pub main_repo: String,
    pub branch: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub starting_from: String,
    pub requested_path: Option<String>,
}

impl std::fmt::Display for BeforeCreate {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (repo, branch, from) = (&self.main_repo, &self.branch, &self.starting_from);
        let path = self.requested_path.as_deref().unwrap_or_default();
        write!(
            to,
            "main_repo={repo} branch={branch} starting_from={from} requested_path={path}"
        )
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AfterCreate {
    pub main_repo: String,
    pub path: String,
    pub branch: String,
}

/// A worktree that a plugin made.
pub struct ProvidedWorktree {
    pub path: String,
    pub branch: String,
    pub plugin: String,
}

/// The plugins that set a worktree up: those that its record names, or all that could have when it names none.
#[derive(Debug, Clone, Default)]
pub struct SetupBy {
    pub known: bool,
    pub plugins: Vec<String>,
}

impl SetupBy {
    pub fn stored(&self) -> SetupPlugins {
        self.known.then(|| self.plugins.clone())
    }
}

pub fn source_changed(entry: &Rebuildable) -> String {
    format!(
        "{} comes back with the current bytes of {}, which changed since the worktree was saved",
        entry.path, entry.from
    )
}

pub async fn changed_sources(row: &SavedCheckout) -> Vec<String> {
    let entries = row.setup.iter().flat_map(|setup| setup.rebuildable.clone());
    let copied: Vec<Rebuildable> = entries.filter(|entry| !entry.from.is_empty()).collect();
    files::outside(move |fs| {
        let changed = copied.iter().filter(|entry| {
            git::file_sum(fs, Path::new(&entry.from)).is_ok_and(|sum| sum != entry.sha256)
        });
        changed.map(source_changed).collect()
    })
    .await
}
