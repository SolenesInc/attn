pub mod adapter_commands;
pub mod adapter_terminals;
pub mod adopt_terminal;
pub mod agent_conversation;
pub mod agent_machine;
pub mod app_server_host;
pub mod harness_events;
pub mod harness_executable;
pub mod harnesses;
pub mod hooks;
pub mod launch;
pub mod launch_context;
pub mod launch_model;
pub mod launch_request;
pub mod launch_watch;
pub mod no_harness;
pub mod projections;
pub mod recovered_evidence;
pub mod runtime_facts;
pub mod session_close;
pub mod session_exit;
pub mod session_profile;
pub mod session_resolve;
pub mod spawn_pipeline;

use std::sync::Arc;

use attn_session_monitor::session_lifecycle::SessionLifecycles;

use attnd_macros::methods;
use attnd_state::sessions::Sessions;
use attnd_state::sessions::app_server_host::Registered;
use attnd_state::sessions::launch_watch::LaunchWatches;

#[methods]
impl Sessions {
    /// The commands, snapshots and jobs that the adapters gave as they were built.
    pub fn registered(&self) -> &Registered {
        &self.registered
    }

    pub fn launch_watches(&self) -> &LaunchWatches {
        &self.launch_watches
    }

    pub fn lifecycles(&self) -> &Arc<SessionLifecycles> {
        &self.lifecycles
    }
}
