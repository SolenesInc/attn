mod agent_credential;
mod agent_inbox;
mod agent_msg;
pub mod agent_script;
mod agent_tools;
mod agent_turn;
mod awaited;
mod commands_agent;
mod go_time;
mod inbox;
mod inbox_delivery;
mod inbox_from;
mod inbox_gate;
mod inbox_paste;
mod inbox_start_cause;
mod returned_input;
mod tender_resume;
mod unconverted;
mod ws_session_message;

pub use agent_msg::reads_inbox_doorbells;
pub use agent_script::refuse_unless_it_reads;
pub use agent_tools::{AgentTool, check_arguments, tool_catalog};
pub use inbox_delivery::PLACED;
pub use inbox_from::ASK_COMMAND_SOURCE;

use std::sync::Weak;

use crate::daemon::{Daemon, Features};

/// What the daemon keeps of the mail and the input that is on its way to agents.
pub struct Agents {
    /// For the timers and the deliveries that a borrowed daemon starts.
    daemon: Weak<Daemon>,
    key: agent_credential::LoadedKey,
    tools: agent_tools::AgentToolServers,
    inbox: inbox_delivery::Inbox,
    returned: returned_input::ReturnedInputs,
    tender_resumes: tender_resume::TenderResumes,
}

impl Agents {
    pub fn new(daemon: Weak<Daemon>) -> Agents {
        Agents {
            daemon,
            key: Default::default(),
            tools: Default::default(),
            inbox: Default::default(),
            returned: Default::default(),
            tender_resumes: Default::default(),
        }
    }
}

pub fn register(f: &mut Features) {
    agent_credential::register(f);
    agent_inbox::register(f);
    agent_msg::register(f);
    agent_tools::register(f);
    commands_agent::register(f);
    inbox_delivery::register(f);
    ws_session_message::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
