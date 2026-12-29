mod agent_attachment;
mod agent_catalog;
mod agent_credential;
mod agent_inbox;
mod agent_msg;
mod agent_peek;
mod agent_script;
mod agent_skills;
mod agent_tools;
mod agent_turn;
mod approval_rules;
mod attn_stack;
mod chat_accounts;
pub mod chat_agents;
mod chat_go_back;
mod chat_place;
mod chat_switch;
mod chat_talk;
mod chat_watch;
mod commands_agent;
mod courier;
mod external_mcp;
mod inbox;
mod inbox_delivery;
mod inbox_from;
mod inbox_paste;
mod inbox_start_cause;
mod prelude;
mod react;
mod returned_input;
mod say;
mod tender_resume;
mod worker_reopen;
mod ws_session_message;

use std::sync::Weak;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::agents::Agents;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

#[methods]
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
    chat_go_back::register(f);
    chat_place::register(f);
    chat_switch::register(f);
    chat_talk::register(f);
    chat_watch::register(f);
    commands_agent::register(f);
    courier::register(f);
    external_mcp::register(f);
    inbox_delivery::register(f);
    react::register(f);
    say::register(f);
    ws_session_message::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::agents::AgentsInterfaceTable =
    attnd_api::provide_agents!();
