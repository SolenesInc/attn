pub mod harness_catalog;
pub mod registry;
pub mod runtime;
pub mod worktree;

use attnd_macros::methods;
use attnd_state::plugins::Plugins;
use attnd_state::plugins::declarative::Declared;
use attnd_state::plugins::registry::Registry;

#[methods]
impl Plugins {
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    fn declared(&self) -> &Declared {
        &self.declared
    }
}
