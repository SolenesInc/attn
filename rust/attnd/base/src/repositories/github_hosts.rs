use attnd_macros::methods;
use attnd_state::repositories::github_hosts::GitHub;

#[methods]
impl GitHub {
    pub fn available(&self) -> bool {
        !self.clients.hosts().is_empty()
    }
}
