use attn_foundation::who::{Address, Party};
use attn_garden::garden::Seed;
use attn_garden::inbox;
use attn_harness::Error;

use crate::daemon::Daemon;

/// The inbox and the agents' tools. Nothing is delivered yet.
impl Daemon {
    pub async fn session_carries_agent_tools(&self, _: &str) -> bool {
        false
    }

    pub async fn tended_stake_of(&self, _: &str) -> Option<Seed> {
        None
    }

    pub async fn party_of_session(&self, session: &str) -> Party {
        Party::session(session)
    }

    pub async fn work_mail_of(&self, session: &str) -> Option<Address> {
        Some(Address::session(session))
    }

    pub async fn send_to_inbox(&self, _: inbox::Item) -> Result<(), Error> {
        Err(crate::daemon::not_converted("the inbox"))
    }

    pub async fn place_returned(&self, _: &str) {}

    pub async fn kick_session_inbox(&self, _: &str, _: &str) {}

    pub async fn kick_session_inbox_addresses(&self, _: &str) {}
}
