//! Brings back the agent that waits on a seed, when mail ends its wait.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::command::HandlerError;
use attn_foundation::sessionref;
use attn_foundation::who::{Actor, Address, Party};
use attn_garden::garden::Seed;
use attn_garden::inbox::{
    ATTEMPT_DELAY, MAX_ATTEMPTS, NOTICE, PEER_MESSAGE, Receipt, SEED_UPDATE, due,
};
use attn_protocol::SessionID;
use attn_rt::golang::{duration_string, quote, rfc3339};
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{
    InboxDelivery, InboxItem, NotificationAction, NotificationRecord, NotificationSeverity,
    SeedWait, SessionClose,
};
use attn_transcript::prompts::render_text;
use parking_lot::Mutex;

use super::inbox_delivery::{MailboxWake, Opening, since};
use super::inbox_gate::Turn;
use crate::daemon::Daemon;
use crate::daemon::facts::NOTIFICATION_CREATED;
use crate::garden::{
    DEADLINE_SOURCE, NewNote, Purpose, ResumeCause, ResumeError, SeedResumed, WAKE_NOW_SOURCE,
    WorktreeReturn,
};
use crate::pausepoints;
use crate::repositories::worktree_maintenance::CleanupProtection;
use crate::sessions::WorktreeReturnRefused;

/// Go's own number: how often attn resumes the tender of one seed in `WINDOW`, which no healthy seed reaches.
const LIMIT: usize = 48;
const WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

const NOTIFICATION_KIND: &str = "tender_resume_blocked";
const OPEN_SEED: &str = "open_seed";

type Result<T> = std::result::Result<T, HandlerError>;

/// What attn did for the tenders of seeds since the daemon started.
#[derive(Default)]
pub struct TenderResumes(Mutex<Ledger>);

#[derive(Default)]
struct Ledger {
    stamps: HashMap<String, Vec<SystemTime>>,
    blocked: HashMap<String, String>,
    unreturned: HashMap<String, String>,
}

impl Ledger {
    fn prune(&mut self, now: SystemTime) {
        let cutoff = now - WINDOW;
        self.stamps.retain(|_, stamps| {
            stamps.retain(|at| *at > cutoff);
            !stamps.is_empty()
        });
    }
}

/// Notes a reason, and says whether it is news.
fn note(reasons: &mut HashMap<String, String>, seed: &str, reason: &str) -> bool {
    let before = reasons.insert(seed.into(), reason.into());
    before.as_deref() != Some(reason)
}

impl TenderResumes {
    pub fn tripped(&self, seed: &str, now: SystemTime) -> Option<Tripwire> {
        let mut ledger = self.0.lock();
        ledger.prune(now);
        let stamps = ledger.stamps.get(seed)?;
        (stamps.len() >= LIMIT).then(|| Tripwire {
            reopens_at: stamps[0] + WINDOW,
        })
    }

    pub fn charge(&self, seed: &str, now: SystemTime) -> usize {
        let mut ledger = self.0.lock();
        ledger.prune(now);
        let stamps = ledger.stamps.entry(seed.into()).or_default();
        stamps.push(now);
        stamps.len()
    }

    fn forget(&self, seed: &str) {
        let mut ledger = self.0.lock();
        ledger.stamps.remove(seed);
        ledger.blocked.remove(seed);
        ledger.unreturned.remove(seed);
    }

    fn note_unreturned(&self, seed: &str, reason: &str) -> bool {
        note(&mut self.0.lock().unreturned, seed, reason)
    }

    fn returned(&self, seed: &str) {
        self.0.lock().unreturned.remove(seed);
    }

    fn block(&self, seed: &str, reason: &str) -> bool {
        note(&mut self.0.lock().blocked, seed, reason)
    }

    fn unblock(&self, seed: &str) -> bool {
        self.0.lock().blocked.remove(seed).is_some()
    }

    fn blocked_reason(&self, seed: &str) -> String {
        self.0.lock().blocked.get(seed).cloned().unwrap_or_default()
    }
}

/// The note of a wait that ended, for the first prompt of the session that attn resumed.
pub struct TenderResume {
    pub seed: String,
    title: String,
    note: String,
    channel: bool,
}

impl TenderResume {
    fn new(seed: &Seed, wait: &SeedWait, channel: bool) -> TenderResume {
        TenderResume {
            seed: seed.id.clone(),
            title: seed.title.clone(),
            note: wait.wait.note.clone(),
            channel,
        }
    }

    pub fn text(&self, tools: bool) -> String {
        let values = [
            ("seed_id", &self.seed[..]),
            ("seed_title", &self.title),
            ("note", &self.note),
            ("agent_tools", &tools.to_string()),
        ];
        render_text("session", "tender-resume", &values)
    }
}

/// attn resumed a tender too often.
#[derive(Debug)]
pub struct Tripwire {
    pub reopens_at: SystemTime,
}

impl std::error::Error for Tripwire {}

impl std::fmt::Display for Tripwire {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let window = duration_string(WINDOW);
        write!(
            to,
            "tender_resume_tripwire={LIMIT} per {window}; attn resumed the seed's tender {LIMIT} times in the last {window}, which no healthy seed does, so attn stopped resuming it until {}",
            rfc3339(self.reopens_at)
        )
    }
}

/// A seed whose mail may wake its tender.
pub struct Waking {
    seed: Seed,
    /// Its open wait, with the item that ends it.
    wait: Option<(SeedWait, InboxDelivery)>,
}

enum NotResumed {
    OutpostLost,
    NoUnread,
    Refused(ResumeError),
}

impl<E: Into<ResumeError>> From<E> for NotResumed {
    fn from(err: E) -> NotResumed {
        NotResumed::Refused(err.into())
    }
}

fn queued(detail: String) -> Receipt {
    Receipt {
        detail,
        ..Receipt::default()
    }
}

fn describe_inbox_item(row: &InboxItem) -> String {
    let item = &row.item;
    let hint = item.hint.trim();
    let what = match (&item.kind[..], &item.source[..]) {
        (NOTICE, DEADLINE_SOURCE) => "its wait's deadline".into(),
        (NOTICE, WAKE_NOW_SOURCE) => "Wake now".into(),
        (PEER_MESSAGE, _) => "a message".into(),
        (SEED_UPDATE, source) => format!("{source} {hint}"),
        (kind, _) if hint.is_empty() => kind.to_string(),
        _ => hint.to_string(),
    };
    format!("{what} (inbox item {})", item.id)
}

impl Daemon {
    pub fn forget_tender_resume(&self, seed: &str) {
        self.agents.tender_resumes.forget(seed);
    }

    /// Why the tender's resume is blocked until the daemon stops, or the empty string.
    pub fn resume_blocked_until_stop(&self, seed: &str) -> String {
        self.agents.tender_resumes.blocked_reason(seed)
    }

    /// Why the tender's resume is blocked, or the empty string.
    pub fn tender_resume_blocked_by(&self, seed: &str, wait: &SeedWait) -> String {
        let until_stop = self.resume_blocked_until_stop(seed);
        match until_stop.is_empty() && wait.open() {
            true => wait.resume_blocked.clone(),
            false => until_stop,
        }
    }

    /// The note for a crew member that starts because the wait on its seed ended. None when no wait is open.
    pub async fn member_tender_resume(
        &self,
        seed: &str,
        session: &str,
    ) -> Result<Option<TenderResume>> {
        let (seed, _) = self.read_seed(seed).await?;
        let Some(wait) = self.open_wait_of(&seed).await? else {
            return Ok(None);
        };
        let channel = match self.store.session(session).await {
            Some(holder) => self.harness_has_channel(&holder.agent, &holder.kind).await,
            None => self.recorded_session_has_channel(session).await,
        };
        Ok(Some(TenderResume::new(&seed, &wait, channel)))
    }

    async fn recorded_session_has_channel(&self, session: &str) -> bool {
        match self.store.session_ledger_entry(session).await {
            Some(entry) => self.harness_has_channel(&entry.agent, &entry.kind).await,
            None => false,
        }
    }

    async fn first_unread_wake(
        &self,
        of: &Address,
        seed: &Seed,
        wait: &SeedWait,
    ) -> Result<Option<InboxDelivery>> {
        for delivery in self.store.unread_inbox_deliveries(vec![of.clone()]).await? {
            if delivery.item.attempts >= MAX_ATTEMPTS as i64 {
                continue;
            }
            let ends = self.wait_end_of(seed, &wait.wait, &delivery.item.item);
            if ends.await?.is_some() {
                return Ok(Some(delivery));
            }
        }
        Ok(None)
    }

    /// What a seed's mail wakes, or why it wakes nobody.
    pub async fn seed_mail_wake(
        &self,
        of: &Address,
        seed: &str,
    ) -> Result<std::result::Result<Waking, String>> {
        let (seed, _) = self.read_seed(seed).await?;
        let Some(wait) = self.open_wait_of(&seed).await? else {
            return Ok(Ok(Waking { seed, wait: None }));
        };
        let by = self.first_unread_wake(of, &seed, &wait).await?;
        Ok(match by {
            Some(by) => Ok(Waking {
                seed,
                wait: Some((wait, by)),
            }),
            None => Err(format!(
                "queued: nothing in {}'s mailbox ends its wait, so the mail waits there until its tender wakes",
                seed.id
            )),
        })
    }

    pub async fn await_tender_harness(&self, ctx: &CancelCtx, seed: &str) {
        let Ok((seed, _)) = self.read_seed(seed).await else {
            return;
        };
        let Some(session) = seed.tender.as_ref().and_then(Party::as_session) else {
            return;
        };
        if self.outpost_of_session(session).await.is_some() {
            return;
        }
        if let Some(entry) = self.store.session_ledger_entry(session).await {
            self.await_harness_under(ctx, &entry.agent).await;
        }
    }

    pub async fn resume_waiting_tender(
        self: &Arc<Self>,
        of: &Address,
        waking: Waking,
        wake: &mut Turn<MailboxWake>,
        now: SystemTime,
    ) -> Result<Receipt> {
        let Waking { seed, wait } = waking;
        let unreachable =
            || queued("queued (seed has no reachable tender; waits for its next tender)".into());
        let session = seed.tender.as_ref().and_then(Party::as_session);
        let (Some(session), Some((wait, resuming))) = (session.map(SessionID::from), wait) else {
            return Ok(unreachable());
        };
        if !self.tender_resume_on(&seed.profile_id).await {
            return Ok(queued(format!(
                "queued: {} waits, and garden.tender_resume=off resumes no closed tender",
                seed.id
            )));
        }
        if self.unreachable_session_host(&session).await.is_some() {
            return Ok(self
                .wait_for_tenders_outpost(of, wake, &seed, &session)
                .await);
        }
        let channel = self.recorded_session_has_channel(&session).await;
        let resumes = &self.agents.tender_resumes;
        if let Some(tripped) = resumes.tripped(&seed.id, self.clock.now()) {
            let detail = self.pause_tender_resume(of, &seed, &tripped).await;
            self.arm_mailbox_wake(of, wake, since(tripped.reopens_at, self.clock.now()));
            return Ok(queued(detail));
        }
        let mut bell = self.lock_doorbell(&CancelCtx::background(), &session).await;
        bell.opens(Opening {
            address: of.clone(),
            member: None,
            tender_resume: Some(TenderResume::new(&seed, &wait, channel)),
        });
        let resumed = self.resume_tender(of, &seed, &session, now).await;
        if !matches!(&resumed, Ok((resumed, _)) if !resumed.already_running) {
            bell.opens_no_more();
        }
        let answered = match resumed {
            Ok((resumed, count)) => {
                self.unblock_tender_resume(&seed.id).await;
                let what = describe_inbox_item(&resuming.item);
                let reopened = format!("reopened session {} for {what}", resumed.session);
                self.log_tender_resume(&seed.id, &reopened, count);
                self.kick_inbox(of);
                queued(match resumed.already_running {
                    true => format!("notified the running tender of {}", seed.id),
                    false => format!(
                        "reopened session {}, the waiting tender of {}; the mail is delivered once it reads input",
                        sessionref::short(&resumed.session),
                        seed.id
                    ),
                })
            }
            Err(NotResumed::OutpostLost) => {
                self.wait_for_tenders_outpost(of, wake, &seed, &session)
                    .await
            }
            Err(NotResumed::NoUnread) => unreachable(),
            Err(NotResumed::Refused(refusal)) => {
                let refused = self.tender_not_resumed(of, wake, &seed, &session, refusal, now);
                queued(refused.await)
            }
        };
        self.forget_idle_doorbell(&session, &bell);
        Ok(answered)
    }

    async fn wait_for_tenders_outpost(
        self: &Arc<Self>,
        of: &Address,
        wake: &mut Turn<MailboxWake>,
        seed: &Seed,
        session: &str,
    ) -> Receipt {
        let host = self.outpost_of_session(session).await.unwrap_or_default();
        self.arm_mailbox_wake(of, wake, ATTEMPT_DELAY);
        queued(format!(
            "queued: {} waits, and its tender's outpost {} is unreachable; attn tries again when it is back, or in {}",
            seed.id,
            self.outpost_name(&host).await,
            duration_string(ATTEMPT_DELAY)
        ))
    }

    /// Resumes the tender, and counts how often attn did in the last day.
    async fn resume_tender(
        self: &Arc<Self>,
        of: &Address,
        seed: &Seed,
        session: &SessionID,
        now: SystemTime,
    ) -> std::result::Result<(SeedResumed, usize), NotResumed> {
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance
            .protect_from_automatic_cleanup(&CancelCtx::background())
            .await;
        let found = self.continuation(seed, Purpose::Resume).await;
        if let Some(lost) = found.as_ref().filter(|found| found.outpost_lost) {
            self.logf(&format!(
                "tender resume: seed {} waits for its tender's outpost: {}",
                seed.id, lost.resume_reason
            ));
            return Err(NotResumed::OutpostLost);
        }
        let ctx = protection.ctx();
        let admitted = self.admit_continuation(ctx, seed, found, true).await?;
        if !self.store.stamp_inbox_wake(of, session, now).await? {
            return Err(NotResumed::NoUnread);
        }
        self.log_inbox_exhaustion(of).await;
        let count = self
            .agents
            .tender_resumes
            .charge(&seed.id, self.clock.now());
        let resumed = self.resume_admitted(&protection, seed, admitted, ResumeCause::Mail);
        Ok((resumed.await?, count))
    }

    async fn tender_not_resumed(
        self: &Arc<Self>,
        of: &Address,
        wake: &mut Turn<MailboxWake>,
        seed: &Seed,
        session: &SessionID,
        refusal: ResumeError,
        now: SystemTime,
    ) -> String {
        let id = &seed.id;
        let again = duration_string(ATTEMPT_DELAY);
        match refusal {
            ResumeError::Blocked(err) => self.block_tender_resume(of, seed, &err.to_string()).await,
            ResumeError::DirectoryUnchecked(err) => {
                self.logf(&format!("tender resume: seed {id}: {err}"));
                self.charge_failed_resume(of, wake, seed, session, err.to_string(), now)
                    .await
            }
            ResumeError::Returning(back) => {
                let waits = format!(
                    "queued: {id} waits while {back}; the mail is delivered once its tender is back"
                );
                self.return_tender_worktree(of.clone(), seed.clone(), *back);
                self.arm_mailbox_wake(of, wake, ATTEMPT_DELAY);
                waits
            }
            ResumeError::NotAdmitted(err) => {
                self.logf(&format!(
                    "tender resume: seed {id}: the directory of session {session} was not admitted, retrying in {again}: {err}"
                ));
                self.arm_mailbox_wake(of, wake, ATTEMPT_DELAY);
                err.to_string()
            }
            ResumeError::Failed(err) => {
                let err = err.to_string();
                self.logf(&format!(
                    "tender resume: seed {id}: reopening session {session} failed, retrying in {again}: {err}"
                ));
                self.close_tender_after_failed_resume(session, &err).await;
                if self.is_out_of_attempts(of).await {
                    return self.block_tender_resume(of, seed, &err).await;
                }
                self.retry_refused_start(of, wake, err)
            }
        }
    }

    async fn is_out_of_attempts(&self, of: &Address) -> bool {
        let remaining = self.store.inbox_attempt(of).await;
        remaining.is_ok_and(|remaining| remaining.live == 0)
    }

    pub fn log_tender_resume(&self, seed: &str, what: &str, count: usize) {
        self.logf(&format!(
            "tender resume: seed {seed} {what} (resume {count} of {LIMIT} in {})",
            duration_string(WINDOW)
        ));
    }

    fn return_tender_worktree(self: &Arc<Self>, of: Address, seed: Seed, back: WorktreeReturn) {
        let d = self.clone();
        self.life.go("tenderWorktreeReturn", async move {
            let session = back.execution.session_id.clone();
            let id = &seed.id;
            match d.return_to_worktree(d.life.ctx(), back).await {
                Ok(_) => {
                    d.agents.tender_resumes.returned(id);
                    d.kick_inbox(&of);
                }
                Err(err) if err.is::<WorktreeReturnRefused>() => {
                    d.logf(&format!(
                        "tender resume: seed {id}: the worktree of session {session} cannot come back: {err}"
                    ));
                    let failure = err.to_string();
                    d.charge_failed_worktree_return(&of, &seed, &session, failure)
                        .await;
                }
                Err(err) => {
                    d.logf(&format!(
                        "tender resume: seed {id}: the worktree of session {session} did not come back, retrying in {}: {err}",
                        duration_string(ATTEMPT_DELAY)
                    ));
                    d.note_unreturned_worktree(&of, &seed, &err.to_string())
                        .await;
                }
            }
            pausepoint::at(pausepoints::TENDER_WORKTREE_RETURN_ENDED).await;
        });
    }

    async fn charge_failed_worktree_return(
        self: &Arc<Self>,
        of: &Address,
        seed: &Seed,
        session: &SessionID,
        failure: String,
    ) {
        let mut wake = self.lock_mailbox_wake(&CancelCtx::background(), of).await;
        if self.life.ended() {
            return;
        }
        let now = self.clock.now();
        let attempt = match self.store.inbox_attempt(of).await {
            Ok(attempt) => attempt,
            Err(err) => {
                return self.logf(&format!("tender resume: seed {}: {err}", seed.id));
            }
        };
        let already_charged_by_another_waiter = due(attempt.last, now) > now;
        if already_charged_by_another_waiter {
            return;
        }
        self.charge_failed_resume(of, &mut wake, seed, session, failure, now)
            .await;
    }

    async fn charge_failed_resume(
        self: &Arc<Self>,
        of: &Address,
        wake: &mut Turn<MailboxWake>,
        seed: &Seed,
        session: &SessionID,
        failure: String,
        now: SystemTime,
    ) -> String {
        match self.store.stamp_inbox_wake(of, session, now).await {
            Ok(true) => {}
            Ok(false) => return failure,
            Err(err) => {
                self.logf(&format!("tender resume: seed {}: {err}", seed.id));
                return failure;
            }
        }
        if self.is_out_of_attempts(of).await {
            return self.block_tender_resume(of, seed, &failure).await;
        }
        self.retry_refused_start(of, wake, failure)
    }

    async fn note_unreturned_worktree(&self, of: &Address, seed: &Seed, failure: &str) {
        let resumes = &self.agents.tender_resumes;
        if !resumes.note_unreturned(&seed.id, failure) {
            return;
        }
        let body = format!(
            "attn could not put back this seed's tender's worktree for {}: {failure}. The mail waits in the seed's mailbox, and attn tries again every {}.",
            self.seed_mail_cause(of).await,
            duration_string(ATTEMPT_DELAY)
        );
        if let Err(err) = self.note_as_attn(seed, &body, false).await {
            self.logf(&format!(
                "tender resume: note the failed worktree return on {}: {err}",
                seed.id
            ));
        }
    }

    async fn note_as_attn(&self, seed: &Seed, body: &str, attention_requested: bool) -> Result<()> {
        let tender = seed.tender.as_ref().and_then(Party::as_session);
        let note = NewNote {
            body,
            attention_requested,
            cause: tender.unwrap_or_default().into(),
            ..NewNote::default()
        };
        self.append_seed_note(&seed.id, Some(Actor::ATTN), note)
            .await?;
        Ok(())
    }

    /// Rings for the seeds whose waiting tenders ran on an outpost that is back.
    #[expect(dead_code, reason = "no bridge to an outpost is converted")]
    pub async fn kick_waiting_tenders_on(&self, host: &str) {
        let addresses = match self.store.unread_inbox_addresses().await {
            Ok(addresses) => addresses,
            Err(err) => return self.logf(&format!("inbox: outpost {host} back: {err}")),
        };
        for address in addresses {
            match self.waits_on_outpost(&address, host).await {
                Ok(true) => self.kick_inbox(&address),
                Ok(false) => {}
                Err(err) => self.logf(&format!("inbox: outpost {host} back: {err}")),
            }
        }
    }

    async fn waits_on_outpost(&self, address: &Address, host: &str) -> Result<bool> {
        let Some(id) = address.as_tender_of() else {
            return Ok(false);
        };
        let (seed, _) = self.read_seed(id).await?;
        let wait = self.open_wait_of(&seed).await?;
        let blocked = match &wait {
            Some(wait) => self.tender_resume_blocked_by(id, wait),
            None => self.resume_blocked_until_stop(id),
        };
        if !blocked.is_empty() {
            return Ok(false);
        }
        let Some(tender) = seed.tender.as_ref().and_then(Party::as_session) else {
            return Ok(false);
        };
        Ok(self.outpost_of_session(tender).await.as_deref() == Some(host))
    }

    async fn close_tender_after_failed_resume(
        self: &Arc<Self>,
        session: &SessionID,
        failure: &str,
    ) {
        let open = self.store.session(session).await.is_some();
        if !open || self.session_has_live_worker(session).await {
            return;
        }
        let close = SessionClose {
            by: Some(Actor::ATTN),
            reason: format!("attn could not resume it for seed mail: {failure}"),
            ..SessionClose::default()
        };
        match self.begin_session_close(session, close, None).await {
            Ok(closing) => self.finish_session_close(closing).await,
            Err(err) => self.logf(&format!(
                "tender resume: closing session {session} after its failed resume: {err}"
            )),
        }
    }

    pub async fn seed_mail_cause(&self, of: &Address) -> String {
        let deliveries = self.store.unread_inbox_deliveries(vec![of.clone()]).await;
        let deliveries = deliveries.unwrap_or_default();
        deliveries.first().map_or_else(
            || "seed mail".into(),
            |first| describe_inbox_item(&first.item),
        )
    }

    async fn block_tender_resume(&self, of: &Address, seed: &Seed, reason: &str) -> String {
        let blocked = self.store.block_seed_wait_resume(&seed.id, reason).await;
        let first = blocked.unwrap_or_else(|err| {
            self.logf(&format!(
                "tender resume: recording the block on {} failed, so it lasts until the daemon stops: {err}",
                seed.id
            ));
            self.agents.tender_resumes.block(&seed.id, reason)
        });
        self.announce_tender_resume_block(of, seed, reason, first)
            .await
    }

    pub async fn pause_tender_resume(
        &self,
        of: &Address,
        seed: &Seed,
        tripwire: &Tripwire,
    ) -> String {
        let reason = tripwire.to_string();
        let first = self.agents.tender_resumes.block(&seed.id, &reason);
        self.announce_tender_resume_block(of, seed, &reason, first)
            .await
    }

    async fn announce_tender_resume_block(
        &self,
        of: &Address,
        seed: &Seed,
        reason: &str,
        first: bool,
    ) -> String {
        let id = &seed.id;
        let detail = format!("queued: {id} waits, but attn cannot resume its tender: {reason}");
        if !first {
            return detail;
        }
        self.publish_wait_view_changed(&Address::tender_of(&id[..]))
            .await;
        let item = self.seed_mail_cause(of).await;
        self.logf(&format!(
            "tender resume: seed {id} blocked for {item}: {reason}"
        ));
        let body = format!(
            "attn could not resume this seed's tender for {item}: {reason}. The mail waits in the seed's mailbox, the wait stays open, and attn does not retry this resume by itself."
        );
        let member = seed.tender.as_ref().and_then(Party::as_member);
        if let Err(err) = self.note_as_attn(seed, &body, member.is_none()).await {
            self.logf(&format!("tender resume: note the block on {id}: {err}"));
        }
        let open_seed = NotificationAction {
            kind: OPEN_SEED.into(),
            label: "Open seed".into(),
            target_id: id.clone(),
        };
        let notification = NotificationRecord {
            kind: NOTIFICATION_KIND.into(),
            severity: NotificationSeverity::Critical,
            title: format!("{id} could not resume its tender"),
            body: format!(
                "{id} {} waits and got {item}, but attn could not resume its tender: {reason}",
                quote(&seed.title)
            ),
            impact: "The mail waits in the seed's mailbox until someone tends the seed.".into(),
            actions: Some(vec![open_seed]),
            source_kind: "seed".into(),
            source_id: id.clone(),
            profile_id: seed.profile_id.clone(),
            ..NotificationRecord::default()
        };
        let wall = self.clock.wall();
        let added = self
            .store
            .add_notification(notification, wall, NOTIFICATION_CREATED);
        match added.await {
            Ok(_) => self.announce_committed().await,
            Err(err) => self.logf(&format!("tender resume: notify about {id}: {err}")),
        }
        detail
    }

    /// Lets the tender of a seed come back again after something blocked it.
    pub async fn unblock_tender_resume(&self, seed: &str) {
        let in_memory = self.agents.tender_resumes.unblock(seed);
        let recorded = self.store.unblock_seed_wait_resume(seed).await;
        let recorded = recorded.unwrap_or_else(|err| {
            self.logf(&format!(
                "tender resume: clearing the recorded block on {seed} failed: {err}"
            ));
            false
        });
        if in_memory || recorded {
            self.publish_wait_view_changed(&Address::tender_of(seed))
                .await;
        }
    }

    /// Blocks the resume of a tender whose harness came up without what its first prompt goes through.
    #[expect(dead_code, reason = "no harness reports a missed mod yet")]
    pub async fn tender_resume_mod_missed(
        &self,
        ctx: &CancelCtx,
        session: &SessionID,
        reason: &str,
    ) {
        let bell = self.lock_doorbell(ctx, session).await;
        if let Some((address, resume)) = bell.resumed_for()
            && resume.channel
        {
            match self.read_seed(&resume.seed).await {
                Ok((seed, _)) => {
                    self.block_tender_resume(address, &seed, reason).await;
                }
                Err(err) => self.logf(&format!("tender resume: {}: {err}", resume.seed)),
            }
        }
        self.forget_idle_doorbell(session, &bell);
    }
}
