use attn_rt::CancelCtx;
use attn_rt::files::Fs;
use attn_rt::golang::filepath::join;

use super::repository::{common_git_dir, locate_git_dir};
use crate::disk;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RepoTraits {
    pub has_agents_md: bool,
    pub has_claude_md: bool,
    pub is_worktree: bool,
    pub has_remote: bool,
}

pub fn read_repo_traits(fs: &Fs, folder: &str) -> Option<RepoTraits> {
    let (root, git_dir) = locate_git_dir(fs, &CancelCtx::background(), folder)?;
    let common_dir = common_git_dir(fs, &git_dir);
    Some(RepoTraits {
        has_agents_md: file_exists(fs, &join(&[&root, "AGENTS.md"])),
        has_claude_md: file_exists(fs, &join(&[&root, "CLAUDE.md"])),
        is_worktree: common_dir != git_dir,
        has_remote: config_declares_remote(fs, &common_dir),
    })
}

pub(super) fn file_exists(fs: &Fs, path: &str) -> bool {
    disk::stat(fs, path).is_ok()
}

fn config_declares_remote(fs: &Fs, git_dir: &str) -> bool {
    disk::read_text(fs, join(&[git_dir, "config"])).is_ok_and(|content| {
        content
            .split('\n')
            .any(|line| line.trim().to_ascii_lowercase().starts_with("[remote "))
    })
}
