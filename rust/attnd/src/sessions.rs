mod adapter_terminals;
mod agent_conversation;
mod app_server_host;
mod approval_route;
mod awaited;
mod harness_events;
mod harness_executable;
mod harnesses;
mod launch;
mod launch_context;
mod launch_watch;
mod projections;
mod session_close;
mod session_context_cap;
mod session_lifecycle;
mod session_lifetime;
mod session_resolve;
mod session_runtime;
mod session_state;
mod stop_hook;
mod stop_terminality;
mod unconverted;
mod ws_session;

use std::sync::Arc;

use app_server_host::AdapterHost;
pub use app_server_host::HostParts;
pub use app_server_host::Registered;
use attn_harness::harness::Host;
use harnesses::Harnesses;
pub use launch::{spawn_routing_env, wire_launch};
pub use launch_context::CrewPriming;
use launch_watch::LaunchWatches;
pub use session_lifecycle::BeginClosing;
use session_lifecycle::SessionLifecycles;
pub use session_resolve::{NotOneSession, several_named};

use crate::daemon::Features;
use crate::plugins::awaited::NoPlugins;

pub struct Sessions {
    lifecycles: Arc<SessionLifecycles>,
    harnesses: Harnesses,
    registered: Arc<Registered>,
    launch_watches: LaunchWatches,
}

impl Sessions {
    pub fn new(host: HostParts) -> Sessions {
        let of = |owner: &str| -> Arc<dyn Host> { AdapterHost::new(&host, owner) };
        Sessions {
            lifecycles: Arc::default(),
            harnesses: Harnesses::new(&of, &|_| None, Arc::new(NoPlugins)),
            registered: host.registered.clone(),
            launch_watches: LaunchWatches::default(),
        }
    }

    pub fn harnesses(&self) -> &Harnesses {
        &self.harnesses
    }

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

pub fn register(f: &mut Features) {
    harnesses::register(f);
    launch::register(f);
    session_close::register(f);
    session_lifecycle::register(f);
    ws_session::register(f);
    projections::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
