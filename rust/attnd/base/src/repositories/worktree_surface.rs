use attn_git::checkout_coordinator::canonical;

use attnd_macros::methods;
use attnd_state::repositories::worktree_surface::WorktreeCreators;

/// Go's machine.normalize for this machine: "" for nothing.
pub async fn normalized(path: &str) -> String {
    match path.trim() {
        "" => String::new(),
        path => canonical(path).await,
    }
}

#[methods]
impl WorktreeCreators {
    pub fn forget_profile(&self, profile: &str) {
        let mut creators = self.0.lock();
        creators.by_path.retain(|_, owner| owner != profile);
        creators.by_repo.retain(|_, owners| {
            owners.retain(|owner| owner != profile);
            !owners.is_empty()
        });
    }
}
