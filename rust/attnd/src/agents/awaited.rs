use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::who::{Address, MemberKey, Party};
use attn_garden::garden::Seed;
use attn_garden::inbox;
use attn_harness::Error;
use attn_harness::chatlog::Log;
use attn_harness::harness::{AgentTools, Compaction, TurnUse};
use attn_protocol::{InboxRingRecord, PeerTurn, Session};
use attn_rt::golang::text::equal_fold;
use attn_store::SeedWait;

use crate::daemon::{COMMANDS_INSTEAD, Daemon};

/// Whether inbox items are typed into the session.
pub fn reads_inbox_doorbells(session: &Session) -> bool {
    !equal_fold(session.agent.trim(), AGENT_SHELL)
}

/// Whom a mailbox belongs to: the session that reads it, and the crew member.
#[derive(Default)]
pub struct Recipient {
    pub holder: Option<Session>,
    pub member: Option<MemberKey>,
}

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
        let session = self.store.session(of.as_session()?).await?;
        Some(session.id.to_string())
    }

    /// Delivers what waits in the mailbox. No delivery is converted, so it waits for the Go daemon.
    pub fn kick_inbox(&self, _: &Address) {}

    /// Installs attn's skills for the agents of this machine. None can be launched yet.
    pub async fn ensure_available_agent_skills(&self) {}

    /// The log of the chats. None is open yet.
    pub fn chat_log(&self) -> Option<Arc<Log>> {
        None
    }

    /// Whom the mailbox belongs to now. No crew member runs yet.
    pub async fn inbox_recipient(&self, of: &Address) -> Result<Recipient, HandlerError> {
        let seed = match of.as_tender_of() {
            Some(seed) => Some(self.read_seed(seed).await?),
            None => None,
        };
        let of = match seed {
            Some(seed) => match seed.tender {
                Some(tender) => tender.address(),
                None => return Ok(Recipient::default()),
            },
            None => of.clone(),
        };
        let holder = match of.as_session() {
            Some(session) => self.store.session(session).await,
            None => None,
        };
        let member = of.as_member().cloned();
        Ok(Recipient { holder, member })
    }

    /// Why the closed tender of a seed does not come back for its mail, or the empty string. Nothing resumes one yet.
    pub async fn tender_resume_blocked_by(&self, _: &str, wait: &SeedWait) -> String {
        wait.resume_blocked.clone()
    }
}

/// What attn's own agents and mailboxes add to a harness. None of it is converted.
impl Daemon {
    pub async fn tools_of_server(&self, _: &str) -> Option<AgentTools> {
        None
    }

    pub async fn tools_of_terminal(&self, _: &str) -> Option<AgentTools> {
        None
    }

    pub async fn tools_of_chat(&self, _: &str) -> Option<AgentTools> {
        None
    }

    /// Refuses when attn has no key to run its own agent with.
    pub async fn check_agent_key(&self) -> Result<(), Error> {
        Err(format!("attn's own agent is not converted: {COMMANDS_INSTEAD}").into())
    }

    pub async fn compaction_reported(&self, _: &str, _: Compaction) {}

    /// Takes back an input that a harness could not place.
    pub async fn return_input(&self, _: &str, _: &str, _: &str, _: TurnUse) {}

    pub async fn place_returned(&self, _: &str) {}

    pub async fn inbox_ring_settled(
        &self,
        _delivery: &str,
        _: InboxRingRecord,
        _placed: bool,
        _taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) {
        done();
    }

    /// Tells the home that a session's channel came or went, or why its first poll was missed.
    pub async fn report_channel_reach(&self, _: &str, _missed: Option<&String>) {}
}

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

    pub async fn kick_session_inbox(&self, _: &str, _: &str) {}

    pub async fn kick_session_inbox_addresses(&self, _: &str) {}
}
