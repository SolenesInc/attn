mod agent_credential;
mod agent_script;
mod agent_tools;
mod awaited;
mod commands_agent;
mod unconverted;

pub use agent_script::refuse_unless_it_reads;
pub use agent_tools::{AgentTool, check_arguments, tool_catalog};
pub use awaited::{ASK_COMMAND_SOURCE, reads_inbox_doorbells};

use crate::daemon::Features;

/// What the daemon keeps to serve the tools of its agents.
#[derive(Default)]
pub struct Agents {
    key: agent_credential::LoadedKey,
    tools: agent_tools::AgentToolServers,
}

pub fn register(f: &mut Features) {
    agent_credential::register(f);
    agent_tools::register(f);
    commands_agent::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
