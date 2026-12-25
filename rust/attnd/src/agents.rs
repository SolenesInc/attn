mod agent_attachment;
mod agent_catalog;
mod agent_credential;
mod agent_inbox;
mod agent_msg;
mod agent_peek;
pub mod agent_script;
mod agent_skills;
mod agent_tools;
mod agent_turn;
mod approval_rules;
mod attn_stack;
mod chat_accounts;
mod chat_agents;
mod chat_place;
mod chat_switch;
mod chat_talk;
mod chat_watch;
mod commands_agent;
mod courier;
mod external_mcp;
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
pub use agent_peek::NoPeek;
pub use agent_script::{call_limit, refuse_unless_it_reads};
pub use agent_tools::{AgentTool, Audience, check_arguments, tool_catalog};
pub use chat_agents::{ChatAgents, chats};
pub use chat_watch::{ChatViewer, ChatWatches, ack_courier_of, close_courier_of};
pub use courier::ChatRows;
pub use external_mcp::PATH as EXTERNAL_MCP_PATH;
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
    external: external_mcp::ExternalServer,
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
            external: Default::default(),
            inbox: Default::default(),
            returned: Default::default(),
            tender_resumes: Default::default(),
        }
    }
}

pub fn register(f: &mut Features) {
    agent_attachment::register(f);
    agent_catalog::register(f);
    agent_credential::register(f);
    agent_inbox::register(f);
    agent_msg::register(f);
    agent_peek::register(f);
    agent_skills::register(f);
    agent_tools::register(f);
    approval_rules::register(f);
    attn_stack::register(f);
    chat_accounts::register(f);
    chat_agents::register(f);
    chat_place::register(f);
    chat_switch::register(f);
    chat_talk::register(f);
    chat_watch::register(f);
    commands_agent::register(f);
    courier::register(f);
    external_mcp::register(f);
    inbox_delivery::register(f);
    ws_session_message::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
