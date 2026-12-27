use attn_git::Error;
use attn_git::failure::DeleteFailure;
use attn_git::git::ChangedWork;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_store::SavedCheckout;

/// A checkout that stays, because removing it could lose work or disturb someone.
#[derive(Debug, Clone)]
pub struct KeptCheckout {
    pub path: String,
    pub why: String,
    pub kind: DeleteFailure,
    /// The unfinished changes that the user can approve to be saved.
    pub unsaved: Option<Box<ChangedWork>>,
}

#[derive(Debug, Clone)]
pub enum RemovalFailure {
    Kept(KeptCheckout),
    /// A plugin's own removal failed.
    Provider(Error),
    Failed(Error),
}

impl std::fmt::Display for RemovalFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RemovalFailure::Kept(kept) => write!(f, "kept {}: {}", kept.path, kept.why),
            RemovalFailure::Provider(err) | RemovalFailure::Failed(err) => err.fmt(f),
        }
    }
}

impl From<Error> for RemovalFailure {
    fn from(err: Error) -> RemovalFailure {
        RemovalFailure::Failed(err)
    }
}

pub type Removal<T> = std::result::Result<T, RemovalFailure>;

pub fn kept_as(
    path: &str,
    kind: DeleteFailure,
    why: impl Into<String>,
    unsaved: Option<Box<ChangedWork>>,
) -> RemovalFailure {
    RemovalFailure::Kept(KeptCheckout {
        path: path.into(),
        why: why.into(),
        kind,
        unsaved,
    })
}

pub fn kept(path: &str, why: impl Into<String>) -> RemovalFailure {
    kept_as(path, DeleteFailure::Kept, why, None)
}

/// What attn holds for a checkout that is to come back.
#[derive(Debug, Clone, Default)]
pub enum SavedReturn {
    #[default]
    Nothing,
    Saved(Box<SavedCheckout>),
    Refused(String),
    Pending(String),
}

pub fn unsaved(path: &str) -> String {
    format!("removing {path} did not finish; delete it again to finish saving it")
}

pub const REOPEN: GitTask = GitTask::interactive(GitTaskKind::Reopen);
