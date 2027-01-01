pub mod agent_limits;
pub mod app_relay;
pub mod bridge_session;
pub mod bridge_socket;
pub mod machine_load;
pub mod outpost_terminal;
pub mod outposts;

use attn_machine::machinevitals::{Processes, Sampler};

/// What this feature keeps while the daemon runs.
pub struct Machines {
    /// The outposts of this home.
    pub outposts: outposts::Outposts,
    /// This machine as the outpost of a home.
    pub outpost: bridge_socket::Outpost,
    pub bridge_order: outpost_terminal::BridgeOrder,
    pub vitals: Sampler,
    pub processes: Processes,
    pub load: machine_load::Load,
    pub agent_limits: agent_limits::AgentLimits,
}
