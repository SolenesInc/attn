use attn_git::git_executor::{GitLane, GitTask, GitTaskKind};

pub fn observing(lane: GitLane) -> GitTask {
    GitTask {
        kind: GitTaskKind::WorktreeObserve,
        lane,
    }
}
