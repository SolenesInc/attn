pub mod agent_credential;
pub mod agent_tools;
pub mod chat_agents;
pub mod chat_watch;
pub mod external_mcp;
pub mod go_time;
pub mod inbox_delivery;
pub mod inbox_gate;
pub mod returned_input;
pub mod tender_resume;

use std::sync::Weak;

use crate::daemon::Daemon;

/// What the daemon keeps of the mail and the input that is on its way to agents.
pub struct Agents {
    /// For the timers and the deliveries that a borrowed daemon starts.
    pub daemon: Weak<Daemon>,
    pub key: agent_credential::LoadedKey,
    pub tools: agent_tools::AgentToolServers,
    pub external: external_mcp::ExternalServer,
    pub inbox: inbox_delivery::Inbox,
    pub returned: returned_input::ReturnedInputs,
    pub tender_resumes: tender_resume::TenderResumes,
}
