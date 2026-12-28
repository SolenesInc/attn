use attn_git::Result;
use attn_git::checkout_coordinator::CheckoutLease;
use attn_protocol::{DelegationWorktreeOwner, LaunchWorktree};
use attn_rt::BoxFuture;

use attnd_base::repositories::launch_worktree::LaunchedWorktree;
use attnd_base::repositories::worktree::WorktreeRequest;

/// Where the launch keeps its progress. Both do nothing before the session is recorded.
pub trait LaunchRecord: Send + Sync {
    /// The session starts in this folder now.
    fn moved(&self, cwd: String) -> BoxFuture<Result<()>>;
    fn progressed(&self, worktree: LaunchedWorktree) -> BoxFuture<Result<()>>;
}

/// What the steps of a launch need to know of it, and what they change.
pub struct WorktreeLaunch<'a> {
    pub session: &'a str,
    /// "" for this machine.
    pub host: &'a str,
    pub asked: &'a LaunchWorktree,
    /// The start named a repository instead of a folder.
    pub found_repository: bool,
    pub resumes: bool,
    pub cwd: String,
    pub worktree: LaunchedWorktree,
    pub lease: Option<CheckoutLease>,
    pub record: &'a dyn LaunchRecord,
}

impl WorktreeLaunch<'_> {
    pub fn existing(&self) -> bool {
        self.asked.existing.unwrap_or_default()
    }

    pub fn request(&self) -> WorktreeRequest {
        WorktreeRequest {
            main_repo: self.worktree.main_repo.clone(),
            branch: self.asked.branch.clone(),
            starting_from: self.worktree.starting_from.clone(),
            existing: self.existing(),
            fetch: self.found_repository,
            requested_path: String::new(),
            recovering: self.resumes,
            lock: String::new(),
        }
    }

    pub fn owner(&self) -> DelegationWorktreeOwner {
        DelegationWorktreeOwner {
            token: self.session.into(),
            recovering: self.resumes,
        }
    }

    pub async fn progressed(&self) -> Result<()> {
        self.record.progressed(self.worktree.clone()).await
    }

    pub async fn start_in(&mut self, path: &str, branch: &str) -> Result<()> {
        self.worktree.path = path.into();
        self.worktree.branch = branch.into();
        self.cwd = path.into();
        self.record.moved(path.into()).await?;
        self.progressed().await
    }

    pub async fn start_in_shared(&mut self) -> Result<()> {
        let (path, branch) = (self.worktree.path.clone(), self.worktree.branch.clone());
        self.start_in(&path, &branch).await
    }

    pub fn share(&mut self, path: String, branch: &str) {
        self.worktree.path = path;
        self.worktree.branch = branch.into();
        self.worktree.shared = true;
    }
}
