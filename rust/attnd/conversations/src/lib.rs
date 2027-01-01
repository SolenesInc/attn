mod agent_close;
mod agent_close_compact;
mod agent_peek;
mod awaited;
mod commands_session;
mod commands_session_tree;
mod conversation_keep;
mod conversation_ledger;
mod home_reports;
mod prelude;
mod reporter;
mod said;
mod session_ledger;
mod session_reopen;
mod session_reopen_machine;
mod session_reopen_resolver;
mod session_transcript;
mod session_wait;
mod supervisor_close_notification;

use crate::prelude::*;
use crate::session_reopen::runtime;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    agent_close::register(f);
    agent_close_compact::register(f);
    agent_peek::register(f);
    commands_session::register(f);
    conversation_keep::register(f);
    conversation_ledger::register(f);
    reporter::register(f);
    said::register(f);
    session_ledger::register(f);
    runtime::register(f);
    session_reopen_machine::register(f);
    session_transcript::register(f);
    session_wait::register(f);
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::conversations::ConversationsInterfaceTable =
    attnd_api::provide_conversations!();
