use attn_garden::garden::Seed;
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::setting;
use attn_foundation::who::{Address, MemberKey, Party};
use attn_garden::inbox::{Item, Receipt};
use attn_harness::chatlog::Log;
use attn_protocol::{ChatPlaceMessage, Session};
use attn_rt::golang::text::equal_fold;
use attn_store::SeedWait;

use crate::daemon::Daemon;

/// The source of the notice that tells an agent how a command block of its ask ended.
pub const ASK_COMMAND_SOURCE: &str = "ask-command/";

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
    /// Go's deliverSavedInbox, for an item that was saved after `before_save`.
    pub async fn deliver_saved_inbox(
        &self,
        to: &Address,
        item: &str,
        _before_save: SystemTime,
    ) -> Receipt {
        self.kick_inbox(to);
        Receipt {
            item_id: item.into(),
            outstanding: true,
            detail: "queued: attn cannot ring yet".into(),
            rang: false,
        }
    }

    /// Whether the reader of a mailbox has attn as tools. No agent runs here yet, so none has.
    pub async fn address_carries_agent_tools(&self, _address: &Address) -> bool {
        false
    }

    /// Rings whoever reads the mailbox. Nothing rings yet.
    pub fn kick_inbox(&self, _: &Address) {}

    /// Installs attn's skills for the agents of this machine. None can be launched yet.
    pub async fn ensure_available_agent_skills(&self) {}

    /// Refreshes the workflow skill for the agents of this machine, once the user has installed it. None can be launched yet.
    pub async fn ensure_enabled_workflow_skills(&self) {}

    /// The installed harnesses that take a delegation. None is looked up yet.
    pub async fn available_delegation_harnesses(&self) -> Vec<String> {
        Vec::new()
    }

    /// The log of the chats. None is open yet.
    pub fn chat_log(&self) -> Option<Arc<Log>> {
        None
    }

    /// Whom the mailbox belongs to now. No crew member runs yet.
    pub async fn inbox_recipient(&self, of: &Address) -> Result<Recipient, HandlerError> {
        let seed = match of.as_tender_of() {
            Some(seed) => Some(self.read_seed(seed).await?.0),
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

    /// The addresses that a session reads as itself and as the crew member it runs.
    pub async fn inbox_role_addresses(&self, session: &str) -> Vec<Address> {
        let mut addresses = vec![Address::session(session)];
        let member = self.crew_member_bound_to_session(session).await;
        let key = member.and_then(|member| member.key);
        addresses.extend(key.map(|key| Party::member(key).address()));
        addresses
    }

    /// The mailbox that a session is written to at: the one of the crew member it is, else its own.
    pub async fn inbox_address_of(&self, session: &str) -> Address {
        let member = self.crew_member_bound_to_session(session).await;
        let key = member.and_then(|member| member.key);
        key.map_or_else(
            || Address::session(session),
            |key| Party::member(key).address(),
        )
    }

    /// Every address that a session reads: its own, its crew member's, and those of the seeds that it tends.
    pub async fn inbox_addresses_of(&self, session: &str) -> Result<Vec<Address>, HandlerError> {
        let mut addresses = self.inbox_role_addresses(session).await;
        let member = addresses
            .iter()
            .find_map(|address| address.as_member().cloned());
        for address in self.store.pending_seed_inbox_addresses().await? {
            let id = address.as_tender_of().unwrap_or_default();
            let seed = match self.read_seed(id).await {
                Ok((seed, _)) => seed,
                Err(err) => {
                    self.logf(&format!(
                        "inbox: skip pending seed {id} for session {session}: {err}"
                    ));
                    continue;
                }
            };
            let Some(tender) = &seed.tender else {
                continue;
            };
            let reads = tender.as_session() == Some(session)
                || match (tender.as_member(), &member) {
                    (Some(key), Some(member)) if key == member => {
                        self.crew_profile_id(key).await == seed.profile_id
                    }
                    _ => false,
                };
            if reads {
                addresses.push(address);
            }
        }
        Ok(addresses)
    }

    /// The live session that reads a mailbox.
    pub async fn inbox_holder(&self, of: &Address) -> Option<Session> {
        self.inbox_recipient(of).await.ok()?.holder
    }

    /// Whoever reads the mailbox, by name. None when no session and no crew member does.
    pub async fn addressee_name(&self, of: &Address) -> Option<String> {
        if let Some(holder) = self.inbox_holder(of).await {
            let party = self.party_of_session(&holder.id).await;
            return Some(self.parties_now().await.view(&party).name);
        }
        let member = match of.as_tender_of() {
            Some(seed) => {
                let (seed, _) = self.read_seed(seed).await.ok()?;
                seed.tender.as_ref().and_then(Party::as_member).cloned()
            }
            None => of.as_member().cloned(),
        };
        Some(self.party_name(&Party::member(member?)).await)
    }

    /// Go's tenderResumes.forget.
    pub fn forget_tender_resume(&self, _seed: &str) {}

    /// Lets the tender of a seed come back again after something blocked it.
    pub async fn unblock_tender_resume(&self, seed: &str) {
        match self.store.unblock_seed_wait_resume(seed).await {
            Ok(true) => {
                self.publish_wait_view_changed(&Address::tender_of(seed))
                    .await;
            }
            Ok(false) => {}
            Err(err) => self.logf(&format!(
                "tender resume: clearing the recorded block on {seed} failed: {err}"
            )),
        }
    }

    /// Why the tender's resume is blocked until the daemon stops, or the empty string.
    pub fn resume_blocked_until_stop(&self, _seed: &str) -> String {
        String::new()
    }

    /// Saves an item for an address and rings whoever reads it.
    pub async fn send_to_inbox(&self, mut item: Item) -> Result<Receipt, HandlerError> {
        if item.id.is_empty() {
            item.id = uuid::Uuid::new_v4().to_string();
        }
        let before_save = self.clock.wall();
        let to = item.to.clone();
        let id = self.store.put_inbox(item, before_save).await?;
        Ok(self.deliver_saved_inbox(&to, &id, before_save).await)
    }

    /// Puts a card in a chat. No chat runs yet, so there is none to put it in.
    pub async fn place_chat_card(&self, _card: ChatPlaceMessage) -> Result<(), HandlerError> {
        Err("no chat runs in this daemon yet".into())
    }

    /// The user wrote in the chat of a session. No chat runs yet.
    pub async fn user_acted_in_chat(&self, _session: &str) {}

    /// Where work for a session goes: to the tender of the seed that it was dispatched on, while it tends it.
    pub async fn work_mail_of(&self, session: &str) -> Option<Address> {
        if let Some(stake) = self.tended_stake_of(session).await {
            return Some(Address::tender_of(stake.id));
        }
        self.store.session(session).await?;
        Some(self.inbox_address_of(session).await)
    }

    /// The seed that a session was dispatched on, while it tends it.
    pub async fn tended_stake_of(&self, session: &str) -> Option<Seed> {
        let stake = self.dispatch_crown(session).await?;
        let (seed, _) = self.read_seed(&stake).await.ok()?;
        let party = self.party_of_session(session).await;
        (seed.tender.as_ref() == Some(&party)).then_some(seed)
    }
}

impl Daemon {
    /// Puts the skills of the Attn Stack where the agents of this machine find them, or takes them away. The answer is what
    /// the user has to know. Neither is done yet.
    pub async fn sync_attn_stack(&self, _: bool) -> Result<Option<String>, String> {
        Err(format!(
            "{} is not converted: this daemon does not change it",
            setting::ATTN_STACK_ENABLED
        ))
    }

    /// Follows the setting that the home sent. No home sends one yet.
    pub async fn follow_attn_stack_setting(&self) {}

    /// The harness of a new chat: the chosen one, or the first that is installed. None is looked up yet.
    pub async fn new_chat_harness(&self) -> String {
        self.setting(&setting::NEW_CHAT_HARNESS).trim().into()
    }
}

impl Daemon {
    /// Whether the session was given attn's tools at its launch. No agent is launched yet.
    pub async fn session_carries_agent_tools(&self, _: &str) -> bool {
        false
    }
}
