use std::sync::Arc;

use attn_foundation::who::Address;
use attn_harness::chatlog::Log;

use crate::daemon::Daemon;

impl Daemon {
    /// The mailboxes that a session reads. No session is a crew member yet, so it is only its own.
    pub async fn inbox_role_addresses(&self, session: &str) -> Vec<Address> {
        vec![Address::session(session)]
    }

    pub async fn inbox_address_of(&self, session: &str) -> Address {
        Address::session(session)
    }

    /// The session that reads the mailbox now.
    pub async fn inbox_holder(&self, of: &Address) -> Option<String> {
        of.as_session().map(str::to_string)
    }

    /// Delivers what waits in the mailbox. No delivery is converted, so it waits for the Go daemon.
    pub fn kick_inbox(&self, _: &Address) {}

    /// Installs attn's skills for the agents of this machine. None can be launched yet.
    pub async fn ensure_available_agent_skills(&self) {}

    /// The log of the chats. None is open yet.
    pub fn chat_log(&self) -> Option<Arc<Log>> {
        None
    }
}
