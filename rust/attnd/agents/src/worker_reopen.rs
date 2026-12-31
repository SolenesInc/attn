//! Opens a closed worker again when its bot, or the worker above it, writes to it.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::sessionref;
use attn_foundation::who::{Actor, Address, Party};
use attn_garden::garden::Seed;
use attn_garden::inbox::{ATTEMPT_DELAY, Receipt, due};
use attn_protocol::SessionID;
use attn_protocol::SessionLedgerEntry;
use attn_rt::CancelCtx;
use attn_rt::golang::{duration_string, parse_rfc3339};
use attn_store::InboxDelivery;

use crate::inbox_delivery::since;
use crate::prelude::*;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::methods;
use attnd_state::agents::inbox_delivery::{MailboxWake, Opening};
use attnd_state::agents::inbox_gate::Turn;
use attnd_state::daemon::Daemon;

type Result<T> = std::result::Result<T, HandlerError>;

fn queued(detail: String) -> Receipt {
    Receipt {
        detail,
        ..Receipt::default()
    }
}

pub fn worker_is_back(worker: &str) -> String {
    format!(
        "reopened session {}; the mail is delivered once it reads input",
        sessionref::short(worker)
    )
}

/// Attn closes a worker that is done, or that failed to open again. Whoever else closes one meant to, so only what is
/// written afterwards opens it.
fn outlasts_close(delivery: &InboxDelivery, closed: &SessionLedgerEntry) -> bool {
    let by = closed.closed_by.as_deref().unwrap_or_default();
    let by_attn = [Actor::SUPERVISOR, Actor::ATTN]
        .iter()
        .any(|attn| attn.to_string() == by);
    let closed_at = parse_rfc3339(closed.closed_at.as_deref().unwrap_or_default());
    by_attn || parse_rfc3339(&delivery.item.created_at) > closed_at
}

#[methods]
impl Daemon {
    pub async fn worker_named(&self, named: &str, profile: &str, sender: &str) -> Option<Address> {
        let found = self.resolve_session(named, profile).await.ok()?;
        self.address_of_worker(&found.id, sender).await
    }

    /// The worker that was sent to a seed that nobody tends now, open or closed. One that waits hears through its seed.
    pub async fn worker_on(&self, seed: &Seed, sender: &str) -> Option<Address> {
        if self.tender_live(seed).await || !matches!(self.open_wait_of(seed).await, Ok(None)) {
            return None;
        }
        let dispatches = self.dispatches().await;
        let sent = dispatches
            .records
            .crowns
            .iter()
            .filter(|(_, crown)| **crown == seed.id);
        let mut newest = None;
        let store = self.store.for_profile(&seed.profile_id);
        for (worker, _) in sent {
            if let Some(address) = self.address_of_worker(worker.as_str(), sender).await {
                let open = store.session(worker.as_str()).await.is_some();
                let entry = store.session_ledger_entry(worker.as_str()).await?;
                newest = newest.max(Some((open, entry.closed_at, address.to_string())));
            }
        }
        Address::parse(&newest?.2).ok()
    }

    async fn tender_live(&self, seed: &Seed) -> bool {
        let tender = seed.tender.as_ref().and_then(Party::as_session);
        match tender {
            Some(tender) => self
                .store
                .for_profile(&seed.profile_id)
                .session(tender)
                .await
                .is_some(),
            None => seed.tender.is_some(),
        }
    }

    async fn address_of_worker(&self, session: &str, sender: &str) -> Option<Address> {
        let of_sender = self.is_worker_of(session, sender).await;
        of_sender.then(|| Address::session(session))
    }

    /// Why nobody can bring the closed worker at that address back.
    pub async fn lost_worker(self: &Arc<Self>, at: &Address) -> Option<String> {
        let worker = at.as_session()?;
        if self
            .store
            .across_profiles(
                "checks whether a worker session is still open before reporting it lost",
            )
            .session(worker)
            .await
            .is_some()
        {
            return None;
        }
        self.lost_conversation(worker).await
    }

    /// None when nothing in the mailbox opens a worker again.
    pub async fn reopen_worker_for_mail(
        self: &Arc<Self>,
        to: &Address,
        wake: &mut Turn<MailboxWake>,
        now: SystemTime,
    ) -> Result<Option<Receipt>> {
        let Some(worker) = to.as_session().map(SessionID::new) else {
            return Ok(None);
        };
        if !self.has_mail_from_above(to, worker.as_str()).await? {
            return Ok(None);
        }
        let again = due(self.store.inbox_attempt(to).await?.last, now);
        if again > now {
            let refusal = wake.refusal.clone();
            self.arm_mailbox_wake(to, wake, since(again, now));
            return Ok(Some(queued(refusal)));
        }
        if let Some(host) = self.unreachable_session_host(worker.as_str()).await {
            self.arm_mailbox_wake(to, wake, ATTEMPT_DELAY);
            return Ok(Some(queued(format!(
                "queued: outpost {} is unreachable; attn tries again in {}",
                self.outpost_name(&host).await,
                duration_string(ATTEMPT_DELAY)
            ))));
        }
        let mut bell = self.lock_doorbell(&CancelCtx::background(), &worker).await;
        if !self.store.stamp_inbox_wake(to, &worker, now).await? {
            return Ok(None);
        }
        bell.opens(Opening {
            address: to.clone(),
            member: None,
            tender_resume: None,
        });
        let nowhere = Some(LaunchPlacement::nowhere());
        let reopened = self
            .reopen_session(
                worker.as_str(),
                &attn_protocol::SessionReopenAction::Reopen,
                nowhere,
            )
            .await;
        let receipt = match reopened {
            Ok(reopened) => {
                if reopened.already_running == Some(true) {
                    bell.opens_no_more();
                }
                self.kick_inbox(to);
                queued(worker_is_back(worker.as_str()))
            }
            Err(err) => {
                bell.opens_no_more();
                let err = err.to_string();
                let reason = format!("attn could not reopen it for a message from its bot: {err}");
                self.close_after_failed_reopen(&worker, reason).await;
                queued(self.retry_refused_start(to, wake, err))
            }
        };
        self.forget_idle_doorbell(&worker, &bell);
        Ok(Some(receipt))
    }

    async fn has_mail_from_above(&self, to: &Address, worker: &str) -> Result<bool> {
        let Some(closed) = self
            .store
            .across_profiles("reads the closed worker's ledger entry to check for mail from above")
            .session_ledger_entry(worker)
            .await
        else {
            return Ok(false);
        };
        let unread = self.store.unread_inbox_deliveries(vec![to.clone()]).await?;
        for delivery in unread {
            let sender = delivery.peer.as_ref().and_then(|peer| peer.sender.as_ref());
            let Some(sender) = sender.and_then(Actor::party) else {
                continue;
            };
            if let Some(sender) = sender.as_session()
                && outlasts_close(&delivery, &closed)
                && self.is_worker_of(worker, sender).await
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}
