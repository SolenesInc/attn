//! Whose mailbox is whose, and what goes into it.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::sessionref;
use attn_foundation::who::{Address, MemberKey, Party};
use attn_garden::garden::Seed;
use attn_garden::inbox::{Item, Receipt};
use attn_protocol::{Session, SessionID};
use attn_rt::golang::parse_rfc3339;
use attn_store::InboxItem;
use uuid::Uuid;

use crate::agent_msg::session_display_name;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub const DELIVERY_DEFERRED: &str = "queued (item saved; delivery deferred)";

#[methods]
impl Daemon {
    /// Saves an item for an address and rings whoever reads it.
    pub async fn send_to_inbox(&self, mut item: Item) -> Result<Receipt, HandlerError> {
        if item.id.is_empty() {
            item.id = Uuid::new_v4().to_string();
        }
        let before_save = self.clock.now();
        let to = item.to.clone();
        let id = self.store.put_inbox(item, self.clock.wall()).await?;
        Ok(self.deliver_saved_inbox(&to, &id, before_save).await)
    }

    /// Rings for an item that was saved after `before_save`.
    pub async fn deliver_saved_inbox(
        &self,
        to: &Address,
        item: &str,
        before_save: SystemTime,
    ) -> Receipt {
        let mut receipt = match self.deliver_inbox_now(to).await {
            Ok(receipt) => receipt,
            Err(err) => {
                self.logf(&format!(
                    "inbox: item {item} saved for {to}; delivery deferred: {err}"
                ));
                return Receipt {
                    item_id: item.into(),
                    detail: DELIVERY_DEFERRED.into(),
                    ..Receipt::default()
                };
            }
        };
        receipt.item_id = item.into();
        if !receipt.rang
            && let Some(rung) = self.inbox_item_rung_since(item, before_save).await
        {
            let holder = self.inbox_holder(to).await;
            if holder.is_none() && rung.read_at.is_empty() {
                return receipt;
            }
            receipt.rang = true;
            receipt.outstanding = false;
            receipt.detail = match holder {
                Some(holder) => format!("notified {}", session_display_name(&holder)),
                None => "notified".into(),
            };
        }
        receipt
    }

    async fn inbox_item_rung_since(&self, id: &str, since: SystemTime) -> Option<InboxItem> {
        let item = self.store.inbox_item(id).await.ok()??;
        let notified = parse_rfc3339(&item.notified_at)?;
        (notified >= since).then_some(item)
    }

    /// What an agent passes to answer a party.
    pub async fn reply_to(&self, party: &Party) -> String {
        match party.as_session() {
            Some(id) => sessionref::short(id).into_owned(),
            None => self.party_name(party).await,
        }
    }

    /// Whom an address reaches: the live session that holds it, else the crew member that it starts. None for the tender
    /// of a seed with neither.
    pub async fn addressee_name(&self, of: &Address) -> Option<String> {
        if let Some(holder) = self.inbox_holder(of).await {
            let party = self.party_of_session(holder.id.as_str()).await;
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

    /// The mailbox that a session is written to at: the one of the crew member it is, else its own.
    pub async fn inbox_address_of(&self, session: &str) -> Address {
        self.party_of_session(session).await.address()
    }

    /// Where work for a session goes: to the tender of the seed that it was dispatched on, while it tends it.
    pub async fn work_mail_of(&self, session: &str) -> Option<Address> {
        if let Some(stake) = self.tended_stake_of(session).await {
            return Some(Address::tender_of(stake.id));
        }
        self.store
            .across_profiles("checks whether the session is open when routing work mail")
            .session(session)
            .await?;
        Some(self.inbox_address_of(session).await)
    }

    /// The seed that a session was dispatched on, while it tends it.
    pub async fn tended_stake_of(&self, session: &str) -> Option<Seed> {
        let stake = self.dispatch_crown(session).await?;
        let (seed, _) = self.read_seed(&stake).await.ok()?;
        let party = self.party_of_session(session).await;
        (seed.tender.as_ref() == Some(&party)).then_some(seed)
    }

    /// The addresses that a session reads as itself and as the crew member it runs.
    pub async fn inbox_role_addresses(&self, session: &str) -> Vec<Address> {
        let mut addresses = vec![Address::session(session)];
        addresses.extend(self.bound_member(session).await.map(member_address));
        addresses
    }

    async fn bound_member(&self, session: &str) -> Option<MemberKey> {
        let member = self.crew_member_bound_to_session(session).await;
        member.and_then(|member| member.key)
    }

    /// `bound_member`, for a caller that must know when the roster cannot be read.
    async fn running_member(&self, session: &str) -> Result<Option<MemberKey>, HandlerError> {
        for member in self.read_crew_members().await?.members {
            if member.binding_session.as_str() == session && self.crew_binding_live(&member).await {
                return Ok(member.key);
            }
        }
        Ok(None)
    }

    /// Every address that a session reads: its own, its crew member's, and those of the seeds that it tends.
    pub async fn inbox_addresses_of(&self, session: &str) -> Result<Vec<Address>, HandlerError> {
        let mut addresses = vec![Address::session(session)];
        let member = self.running_member(session).await?;
        addresses.extend(member.clone().map(member_address));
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
            if self.reads_mail_of(session, member.as_ref(), &seed).await {
                addresses.push(address);
            }
        }
        Ok(addresses)
    }

    async fn reads_mail_of(&self, session: &str, member: Option<&MemberKey>, seed: &Seed) -> bool {
        let Some(tender) = &seed.tender else {
            return false;
        };
        if tender.as_session() == Some(session) {
            return true;
        }
        match (tender.as_member(), member) {
            (Some(key), Some(member)) if key == member => {
                self.crew_profile_id(key).await == seed.profile_id
            }
            _ => false,
        }
    }

    pub fn kick_session_inbox_addresses(self: &Arc<Self>, session: SessionID) {
        let d = self.clone();
        self.go_held("inbox-session-ready", move |_| async move {
            match d.inbox_addresses_of(session.as_str()).await {
                Ok(addresses) => d.kick_inboxes(&addresses),
                Err(err) => d.logf(&format!("inbox: addresses of {session}: {err}")),
            }
        });
    }

    pub fn kick_inboxes(&self, addresses: &[Address]) {
        for address in addresses {
            self.kick_inbox(address);
        }
    }

    /// The live session that reads a mailbox.
    pub async fn inbox_holder(&self, of: &Address) -> Option<Session> {
        self.inbox_recipient(of).await.ok()?.holder
    }
}

pub fn member_address(key: MemberKey) -> Address {
    Party::member(key).address()
}
