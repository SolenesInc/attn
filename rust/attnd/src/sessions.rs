mod adapter_commands;
mod adapter_terminals;
mod adopt_terminal;
mod agent_close_machine;
mod agent_conversation;
mod agent_machine;
mod agent_reload;
mod app_server_host;
mod approval_route;
pub mod awaited;
mod fork_offer;
mod harness_events;
mod harness_executable;
mod harnesses;
mod hooks;
mod inject_test_session;
mod launch;
mod launch_context;
mod launch_request;
pub mod launch_watch;
mod no_harness;
pub mod projections;
mod recent_files;
mod recovered_evidence;
mod reload;
mod rename;
mod revival;
mod runtime_facts;
mod server_adopt;
mod session_close;
mod session_close_guard;
mod session_context_cap;
mod session_cost;
mod session_exit;
mod session_lifecycle;
mod session_lifetime;
mod session_liveness;
pub mod session_profile;
mod session_resolve;
mod session_state;
mod session_words;
mod sessions_filters;
mod shell_tile;
mod snooze;
pub mod spawn_pipeline;
mod stop_hook;
mod stop_terminality;
mod succession;
mod turn;
mod unconverted;
mod wait_session;
mod ws_session;

use std::sync::Arc;

pub use adapter_commands::SHARED_CODEX_SNAPSHOT;
pub use adopt_terminal::Adoption;
pub use agent_conversation::ConversationTransition;
pub use agent_machine::reviewer_in_loop;
pub use app_server_host::AdapterHost;
pub use app_server_host::HostParts;
pub use app_server_host::Registered;
use attn_harness::harness::Host;
pub use attn_session_monitor::agent_launch::{AgentLaunch, decode_agent_launch};
use attn_session_monitor::session_lifecycle::SessionLifecycles;
pub use attn_session_monitor::session_lifecycle::SessionPhase;
use fork_offer::ForkOffers;
pub use harness_executable::why_no_executable;
use harnesses::Harnesses;
pub use launch::{spawn_routing_env, stored_intent_spawn};
pub use launch_context::is_instruction_setting;
pub use launch_request::wire_launch;
use launch_watch::LaunchWatches;
pub use launch_watch::{LaunchOutcome, LaunchWatch};
pub use no_harness::NoHarness;
pub use projections::SESSIONS_UPDATED;
pub use recovered_evidence::LiveTerminal;
pub use runtime_facts::session_runtime_fact;
use server_adopt::PendingAdoptions;
pub use session_close::SessionTeardown;
use session_cost::CostWindows;
pub use session_profile::{LaunchPlacement, Placed, profile_not_found};
pub use session_resolve::{NotOneSession, SessionMatch, several_named};
pub use spawn_pipeline::{SpawnPolicy, SpawnRequest};

use crate::agents::chats;
use crate::daemon::Features;
use crate::plugins::DaemonPlugins;

pub struct Sessions {
    lifecycles: Arc<SessionLifecycles>,
    harnesses: Harnesses,
    registered: Arc<Registered>,
    launch_watches: LaunchWatches,
    fork_offers: ForkOffers,
    /// Held while files that are gone are forgotten.
    forgetting_files: tokio::sync::Mutex<()>,
    cost_windows: CostWindows,
    pending_adoptions: PendingAdoptions,
}

impl Sessions {
    pub fn new(host: HostParts) -> Sessions {
        let of = |owner: &str| -> Arc<dyn Host> { AdapterHost::new(&host, owner) };
        Sessions {
            lifecycles: Arc::default(),
            harnesses: Harnesses::new(
                &of,
                &chats(&host.daemon),
                Arc::new(DaemonPlugins(host.daemon.clone())),
            ),
            registered: host.registered.clone(),
            launch_watches: LaunchWatches::default(),
            fork_offers: ForkOffers::default(),
            forgetting_files: tokio::sync::Mutex::default(),
            cost_windows: CostWindows::default(),
            pending_adoptions: PendingAdoptions::default(),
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
    adapter_commands::register(f);
    agent_close_machine::register(f);
    agent_machine::register(f);
    agent_reload::register(f);
    harnesses::register(f);
    hooks::register(f);
    fork_offer::register(f);
    inject_test_session::register(f);
    launch::register(f);
    launch_watch::register(f);
    server_adopt::register(f);
    session_close::register(f);
    session_lifecycle::register(f);
    ws_session::register(f);
    projections::register(f);
    recent_files::register(f);
    reload::register(f);
    revival::register(f);
    wait_session::register(f);
    rename::register(f);
    session_context_cap::register(f);
    sessions_filters::register(f);
    snooze::register(f);
    turn::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
