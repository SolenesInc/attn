use attn_git::git_executor::{GitTask, GitTaskKind};

pub const REVIEW: GitTask = GitTask::interactive(GitTaskKind::Review);
