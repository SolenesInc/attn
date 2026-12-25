mod agent_attachment;
mod agent_catalog;
mod agent_peek;
mod agent_skills;
mod approval_rules;
mod attn_stack;
pub mod awaited;
mod chat_accounts;
mod chat_agents;
mod chat_place;
mod chat_switch;
mod chat_talk;
mod chat_watch;
mod commands_agent;
mod courier;
mod unconverted;

pub use awaited::reads_inbox_doorbells;
pub use chat_agents::{ChatAgents, chats};
pub use chat_watch::ChatWatches;

use crate::daemon::Features;

pub fn register(f: &mut Features) {
    agent_attachment::register(f);
    agent_catalog::register(f);
    agent_peek::register(f);
    approval_rules::register(f);
    chat_accounts::register(f);
    chat_agents::register(f);
    chat_place::register(f);
    chat_switch::register(f);
    chat_talk::register(f);
    chat_watch::register(f);
    commands_agent::register(f);
    courier::register(f);
    f.left_out(&unconverted::UNCONVERTED);
}
