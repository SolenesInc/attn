mod adapter_terminals;
mod agent_close_machine;
mod agent_conversation;
mod app_server_host;
mod approval_route;
pub mod awaited;
mod fork_offer;
mod harness_events;
mod harness_executable;
mod harnesses;
mod launch;
mod launch_context;
mod launch_request;
mod launch_watch;
mod no_harness;
mod projections;
mod recovered_evidence;
mod runtime_facts;
mod session_close;
mod session_close_guard;
mod session_context_cap;
mod session_cost;
mod session_exit;
mod session_lifecycle;
mod session_lifetime;
mod session_liveness;
mod session_resolve;
mod session_state;
mod session_words;
mod stop_hook;
mod stop_terminality;
mod succession;
mod unconverted;
mod ws_session;

use std::sync::Arc;

pub use agent_conversation::ConversationTransition;
use app_server_host::AdapterHost;
pub use app_server_host::HostParts;
pub use app_server_host::Registered;
use attn_harness::harness::Host;
use fork_offer::ForkOffers;
use harnesses::Harnesses;
pub use launch::spawn_routing_env;
pub use launch_context::{CrewPriming, is_instruction_setting};
pub use launch_request::wire_launch;
use launch_watch::LaunchWatches;
pub use no_harness::NoHarness;
pub use recovered_evidence::LiveTerminal;
pub use runtime_facts::session_runtime_fact;
use session_cost::CostWindows;
pub use session_lifecycle::BeginClosing;
use session_lifecycle::SessionLifecycles;
pub use session_resolve::{NotOneSession, SessionMatch, several_named};

use crate::agents::chats;
use crate::daemon::Features;
use crate::plugins::awaited::NoPlugins;

pub struct Sessions {
    lifecycles: Arc<SessionLifecycles>,
    harnesses: Harnesses,
    registered: Arc<Registered>,
    launch_watches: LaunchWatches,
    fork_offers: ForkOffers,
    cost_windows: CostWindows,
}

impl Sessions {
    pub fn new(host: HostParts) -> Sessions {
        let of = |owner: &str| -> Arc<dyn Host> { AdapterHost::new(&host, owner) };
        Sessions {
            lifecycles: Arc::default(),
            harnesses: Harnesses::new(&of, &chats(&host.daemon), Arc::new(NoPlugins)),
            registered: host.registered.clone(),
            launch_watches: LaunchWatches::default(),
            fork_offers: ForkOffers::default(),
            cost_windows: CostWindows::default(),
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
