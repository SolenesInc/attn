use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Ends when a plugin registers something or goes away after the call.
    pub fn next_plugin_change(&self) -> impl Future<Output = ()> + 'static {
        self.plugins.registry().next_change()
    }
}
