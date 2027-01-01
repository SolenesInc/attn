mod adapter_commands;
mod adapter_terminals;
mod adopt_terminal;
mod agent_close_machine;
mod agent_conversation;
mod agent_machine;
mod agent_reload;
mod app_server_host;
mod approval_route;
mod awaited;
mod fork_offer;
mod harness_events;
mod harness_executable;
mod harnesses;
mod hooks;
mod inject_test_session;
mod kept_chat_logs;
pub mod launch;
mod launch_context;
mod launch_model;
mod launch_request;
mod launch_watch;
mod model_switch;
mod prelude;
mod projections;
mod queue_order;
mod recent_files;
mod recovered_evidence;
mod reload;
mod rename;
mod revival;
mod runtime_facts;
mod server_start;
mod session_close;
mod session_close_guard;
mod session_context_cap;
mod session_cost;
mod session_exit;
mod session_lifecycle;
mod session_lifetime;
mod session_liveness;
mod session_profile;
mod session_resolve;
mod session_state;
mod session_words;
mod sessions_filters;
mod shell_tile;
mod snooze;
mod spawn_pipeline;
mod stop_hook;
mod stop_terminality;
mod succession;
mod turn;
mod wait_session;
mod ws_session;

use std::sync::Arc;

use attn_harness::harness::Host;

use crate::prelude::*;
use attnd_api::plugins::host::DaemonPlugins;
use attnd_api::sessions::app_server_host::{AdapterHost, HostParts};
use attnd_macros::methods;
use attnd_state::daemon::features::Features;
use attnd_state::sessions::Sessions;
use attnd_state::sessions::fork_offer::ForkOffers;
use attnd_state::sessions::harnesses::Harnesses;
use attnd_state::sessions::launch_watch::LaunchWatches;
use attnd_state::sessions::server_start::PendingStarts;
use attnd_state::sessions::session_cost::CostWindows;

#[methods]
impl Sessions {
    pub fn new(host: HostParts) -> Sessions {
        let of = |owner: &str| -> Arc<dyn Host> { AdapterHost::new(&host, owner) };
        Sessions {
            lifecycles: Arc::default(),
            harnesses: Harnesses::new(
                &of,
                &harnesses::chats(&host.daemon),
                Arc::new(DaemonPlugins(host.daemon.clone())),
            ),
            registered: host.registered.clone(),
            launch_watches: LaunchWatches::default(),
            fork_offers: ForkOffers::default(),
            forgetting_files: tokio::sync::Mutex::default(),
            cost_windows: CostWindows::default(),
            pending_starts: PendingStarts::default(),
            queues: tokio::sync::Mutex::default(),
        }
    }

    pub fn harnesses(&self) -> &Harnesses {
        &self.harnesses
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
    kept_chat_logs::register(f);
    launch::register(f);
    launch_model::register(f);
    launch_watch::register(f);
    model_switch::register(f);
    server_start::register(f);
    session_close::register(f);
    session_exit::register(f);
    session_lifecycle::register(f);
    ws_session::register(f);
    projections::register(f);
    queue_order::register(f);
    recent_files::register(f);
    reload::register(f);
    revival::register(f);
    wait_session::register(f);
    rename::register(f);
    session_context_cap::register(f);
    sessions_filters::register(f);
    snooze::register(f);
    turn::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::sessions::SessionsInterfaceTable =
    attnd_api::provide_sessions!();
