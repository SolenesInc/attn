//! Rings a session when mail waits for it, and starts the agent whose mail nobody reads.

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::command::HandlerError;
use attn_foundation::sessionref;
use attn_foundation::who::{Address, MemberKey, Party};
use attn_garden::garden::events;
use attn_garden::inbox::{ATTEMPT_DELAY, MAX_ATTEMPTS, QUICK_CAPTURE, Receipt, due};
use attn_harness::harness::Voice;
use attn_protocol::go_values::CREW_KEY_REF_PREFIX;
use attn_protocol::{
    InboxRingOutcome, InboxRingRecord, InboxRingSettleMessage, ProfileID,
    QuickCaptureUnreadMessage, Session, SessionID,
};
use attn_rt::bus::Event;
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::session_lifecycle::SessionPhase;
use attn_session_monitor::{
    Attempt, Delivery, InputError, Placement, Stage, phase_allows, prompt_ready, runs_in, turn_use,
};
use attn_store::{InboxAttempt, inbox_ring_stamp};
use attn_transcript::prompts::render_text;
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use crate::agent_msg::{
    NO_PROMPT_READER, NOT_TAKING_INPUT, RING_OUTSTANDING, TURN_LAPSED_SUFFIX, queued_detail,
    session_display_name,
};
use crate::inbox::{DELIVERY_DEFERRED, member_address};
use crate::inbox_paste::{InboxPaste, Taking};
use crate::prelude::*;
use crate::tender_resume::Tripwire;
use crate::worker_reopen::worker_is_back;
use attnd_base::agents::agent_msg::reads_inbox_doorbells;
use attnd_base::agents::inbox_delivery::{Recipient, Result};
use attnd_base::crew::CannotStart;
use attnd_base::crew::crew_start::CrewStartRequest;
use attnd_base::daemon::facts::{
    CREW_BOUND, CREW_RELEASED, CREW_UPDATED, INBOX_RING_RETURNED, QUICK_CAPTURE_READ,
    SEED_AUTHORIZATION_TYPED, SESSION_CLOSED, SESSION_LAUNCH_CHANGED, SESSION_PTY_EXITED,
    SESSION_REGISTERED, SESSION_UNREGISTERED,
};
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::agents::inbox_delivery::{Armed, Doorbell, InboxRing, MailboxWake, Opening};
use attnd_state::agents::inbox_gate::{Gate, Turn};
use attnd_state::agents::tender_resume::TenderResume;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const DIRECT: &str = "direct";

const SEED_HOLDER_CHANGES: [&str; 5] = [
    events::TENDED.definition.name,
    events::PARKED.definition.name,
    events::HARVESTED.definition.name,
    events::WITHERED.definition.name,
    events::REPLANTED.definition.name,
];

const CREW_CHANGES: [&str; 3] = [CREW_BOUND, CREW_RELEASED, CREW_UPDATED];

const SESSION_CHANGES: [&str; 5] = [
    SESSION_REGISTERED,
    SESSION_LAUNCH_CHANGED,
    SESSION_UNREGISTERED,
    SESSION_CLOSED,
    SESSION_PTY_EXITED,
];

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::settle_inbox_ring);
    f.projections
        .on([INBOX_RING_RETURNED], |d, event| async move {
            d.project_returned_ring(&event).await;
        });
    for changes in [&SEED_HOLDER_CHANGES[..], &CREW_CHANGES, &SESSION_CHANGES] {
        for change in changes {
            f.reactions.on([*change], |d, event| async move {
                d.inbox_holder_changed(&event);
            });
        }
    }
    f.step(Step::PauseInbox, |d, _| async move {
        d.pause_inbox().await;
        Ok(())
    });
    f.step(Step::RecoverInbox, |d, _| async move {
        d.recover_inbox().await;
        Ok(())
    });
    f.step(Step::RecoverInboxAfterRestart, |d, _| async move {
        let roles = d.lock_garden_roles().await;
        let reconciled = d.discard_all_ineligible_bells(&roles).await;
        drop(roles);
        match reconciled {
            Ok(()) => d.recover_inbox().await,
            Err(err) => d.logf(&format!("Garden seed mailbox startup reconciliation failed; queued updates remain undelivered: {err}")),
        }
        Ok(())
    });
}

#[methods]
impl Doorbell {
    fn is_idle(&self) -> bool {
        self.timer.is_none()
            && self.stop_hold.is_none()
            && self.pending.is_none()
            && self.opening.is_none()
            && self.held_resume.is_empty()
    }

    pub fn opens(&mut self, opening: Opening) {
        self.opening = Some(opening);
    }

    pub fn opens_no_more(&mut self) {
        self.opening = None;
    }

    pub fn resumed_for(&self) -> Option<(&Address, &TenderResume)> {
        let opening = self.opening.as_ref()?;
        Some((&opening.address, opening.tender_resume.as_ref()?))
    }

    fn opens_worker(&self) -> bool {
        let opening = self.opening.as_ref();
        opening.is_some_and(|of| of.member.is_none() && of.tender_resume.is_none())
    }

    fn opening_member(&self) -> Option<&MemberKey> {
        self.opening.as_ref()?.member.as_ref()
    }
}

fn is_armed(timer: &Option<Armed>, id: u64) -> bool {
    timer.as_ref().is_some_and(|timer| timer.id == id)
}

#[methods]
impl InboxRing {
    fn record(&self) -> InboxRingRecord {
        self.message.ring.clone().unwrap_or_default()
    }

    fn opened(&self) -> Result<Option<Address>> {
        if !self.finishing_start {
            return Ok(None);
        }
        let recorded = match self.opened.is_empty() {
            true => &self.record().address,
            false => &self.opened,
        };
        Ok(Some(Address::parse(recorded)?))
    }

    /// The run of a plugin's agent that must take it, or the empty string.
    fn expected_run(&self) -> &str {
        self.message.expected_driver_run.as_deref().unwrap_or("")
    }

    fn expected_conversation(&self) -> &str {
        self.message.expected_conversation.as_deref().unwrap_or("")
    }
}

/// What a ring did not do yet, in the words of the receipt.
fn queued(detail: impl Into<String>) -> Receipt {
    Receipt {
        detail: detail.into(),
        ..Receipt::default()
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct InboxRingReturned {
    profile_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    captures: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    authorized_seeds: Vec<String>,
}

#[derive(Serialize)]
struct ReadPayload<'a> {
    profile_id: &'a str,
    read_at: &'a str,
}

/// What a session that is rung looks like at that moment.
struct Rung {
    holder: Session,
    addresses: Vec<Address>,
    attempt: InboxAttempt,
    outstanding: bool,
    bell_held_until: Option<SystemTime>,
    state: attn_protocol::SessionState,
    reason: String,
}

/// When mail with no reader has its next try, after one that failed.
#[derive(Clone, Copy, PartialEq)]
enum Retry {
    AtOnce,
    WhenDue,
}

/// How a ring went, with the ring as it was sent.
pub struct Placing {
    ring: InboxRing,
    addresses: Vec<Address>,
    opened: Option<Address>,
    attempt: Attempt,
    /// Whether the machine of the session gave no answer.
    unanswered: bool,
    /// Whether the ring was made for this attempt.
    fresh: bool,
}

/// Everything was read while the member was about to start.
#[derive(Debug)]
struct NoUnread;

impl std::fmt::Display for NoUnread {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str("agent inbox has no unread items to start a session for")
    }
}

impl std::error::Error for NoUnread {}

fn some(values: Vec<String>) -> Option<Vec<String>> {
    Some(values).filter(|values| !values.is_empty())
}

#[methods]
impl Daemon {
    pub async fn lock_mailbox_wake(&self, ctx: &CancelCtx, of: &Address) -> Turn<MailboxWake> {
        self.agents.inbox.wakes.lock(ctx, of).await
    }

    pub async fn lock_doorbell(&self, ctx: &CancelCtx, session: &SessionID) -> Turn<Doorbell> {
        self.agents.inbox.bells.lock(ctx, session).await
    }

    pub fn forget_idle_doorbell(&self, session: &SessionID, bell: &Turn<Doorbell>) {
        if bell.is_idle() {
            self.agents.inbox.bells.forget(session, bell);
        }
    }

    async fn clear_pending_doorbell(&self, session: &SessionID, bell: &mut Doorbell) -> Result<()> {
        let pending = bell.pending.as_ref();
        if pending.is_some_and(|pending| !pending.expected_run().is_empty()) {
            self.store.clear_pending_doorbell_input(session).await?;
        }
        bell.pending = None;
        Ok(())
    }

    async fn save_pending_doorbell(&self, session: &SessionID, pending: &InboxRing) -> Result<()> {
        let raw = serde_json::to_string(pending)?;
        Ok(self
            .store
            .save_pending_doorbell_input(session, &raw)
            .await?)
    }

    async fn pending_target_matches(&self, pending: &InboxRing, session: &str) -> bool {
        if pending.message.session_id.as_str() != session {
            return false;
        }
        let run = pending.expected_run();
        if run.is_empty() {
            return true;
        }
        let expected = pending.expected_conversation();
        self.store.agent_driver_run(session).await.run_id == run
            && (expected.is_empty()
                || self
                    .store
                    .across_profiles(
                        "inbox delivery verifies the session's bound conversation for a pending ring",
                    )
                    .session_conversation(session)
                    .await
                    .native_id
                    == expected)
    }

    /// Rings whoever reads the mailbox.
    pub fn kick_inbox(&self, of: &Address) {
        self.kick_inbox_retrying(of, Retry::AtOnce);
    }

    fn kick_inbox_retrying(&self, of: &Address, retry: Retry) {
        let of = of.clone();
        self.spawn_inbox_delivery(move |d, ctx| async move {
            if let Err(err) = d.deliver_inbox(&ctx, &of, retry).await {
                d.logf(&format!("inbox: {of}: {err}"));
            }
        });
    }

    fn kick_doorbell(&self, session: &str) {
        let session = SessionID::new(session);
        self.spawn_inbox_delivery(move |d, ctx| async move {
            if let Err(err) = d.ring_session(&ctx, &session, true).await {
                d.logf(&format!("inbox: session {session}: {err}"));
            }
        });
    }

    fn spawn_inbox_delivery<F: Future<Output = ()> + Send + 'static>(
        &self,
        deliver: impl FnOnce(Arc<Daemon>, CancelCtx) -> F + Send + 'static,
    ) {
        let Some(d) = self.agents.daemon.upgrade() else {
            return;
        };
        let (ctx, held) = self.clock.hold_under(&CancelCtx::background());
        self.spawn_at_home("inbox", move |home| async move {
            let _held = held;
            let settled = home.wait(d.recovery_settled()).await;
            if settled.is_ok() && home.err().is_none() {
                deliver(d, ctx).await;
            }
        });
    }

    /// The session that reads a mailbox, and the crew member that would.
    pub async fn inbox_recipient(&self, of: &Address) -> Result<Recipient> {
        let mut session = of.as_session().map(SessionID::new);
        let mut member = of.as_member().cloned();
        if let Some(seed) = of.as_tender_of() {
            let (seed, _) = self.read_seed(seed).await?;
            session = seed
                .tender
                .as_ref()
                .and_then(Party::as_session)
                .map(SessionID::new);
            if let Some(key) = seed.tender.as_ref().and_then(Party::as_member) {
                let named = format!("{CREW_KEY_REF_PREFIX}{key}");
                let Some(tender) = self.crew_member_in(&seed.profile_id, &named).await? else {
                    return Ok(Recipient::default());
                };
                member = tender.key;
            }
        }
        if let Some(member) = &member {
            session = self.crew_session_bound_to(member.as_str()).await?;
        }
        let holder = match session {
            Some(session) => {
                self.store
                    .across_profiles("inbox delivery resolves the recipient session by id")
                    .session(session.as_str())
                    .await
            }
            None => None,
        };
        Ok(Recipient { holder, member })
    }

    async fn inbox_start_requester(&self, of: &Address) -> String {
        let deliveries = self.store.unread_inbox_deliveries(vec![of.clone()]).await;
        let deliveries = deliveries.unwrap_or_default();
        match deliveries.first() {
            Some(first) if first.item.item.kind == QUICK_CAPTURE => "a quick capture".into(),
            Some(first) => match &first.peer {
                Some(peer) => self.peer_sender_name(peer.sender.as_ref()).await,
                None => String::new(),
            },
            None => String::new(),
        }
    }

    /// Delivers to a mailbox for a caller that waits for the receipt.
    pub async fn deliver_inbox_now(&self, to: &Address) -> Result<Receipt> {
        match self.agents.daemon.upgrade() {
            Some(d) => {
                let ctx = CancelCtx::background();
                d.deliver_inbox(&ctx, to, Retry::AtOnce).await
            }
            None => Ok(Receipt::default()),
        }
    }

    async fn deliver_inbox(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        to: &Address,
        retry: Retry,
    ) -> Result<Receipt> {
        if let Some(refusal) = self.role.refusal("not running as home") {
            return Ok(queued(refusal));
        }
        if self.is_recovering() {
            self.kick_inbox_retrying(to, retry);
            return Ok(queued("queued until daemon recovery completes"));
        }
        let mut wake = self.lock_mailbox_wake(ctx, to).await;
        let retry_ahead = retry == Retry::WhenDue && wake.timer.is_some();
        if retry_ahead && self.inbox_recipient(to).await?.holder.is_none() {
            return Ok(Receipt::default());
        }
        self.deliver_mailbox(ctx, to, &mut wake).await
    }

    async fn deliver_mailbox(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        to: &Address,
        wake: &mut Turn<MailboxWake>,
    ) -> Result<Receipt> {
        let waking = self.wake_mailbox(ctx, to, wake).boxed();
        let delivered = waking.await;
        if wake.timer.is_none() {
            self.agents.inbox.wakes.forget(to, wake);
        }
        delivered
    }

    async fn wake_mailbox(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        to: &Address,
        wake: &mut Turn<MailboxWake>,
    ) -> Result<Receipt> {
        wake.timer = None;
        if self.life.ended() || !self.role.active() {
            return Ok(Receipt::default());
        }
        let mut recipient = self.inbox_recipient(to).await?;
        while let Some(holder) = &recipient.holder {
            if let Some(mut bell) = self.lock_open_doorbell(ctx, &holder.id).await {
                let outstanding = recipient.member.is_none();
                return self
                    .ring_session_locked(ctx, &holder.id, &mut bell, outstanding)
                    .await;
            }
            recipient = self.inbox_recipient(to).await?;
        }
        self.discard_ineligible_bells_of(std::slice::from_ref(to))
            .await?;
        let attempt = self.store.inbox_attempt(to).await?;
        if attempt.unread == 0 || attempt.live == 0 {
            return Ok(Receipt::default());
        }
        let now = self.clock.now();
        let seed = to.as_tender_of();
        let again = due(attempt.last, now);
        if again > now && (attempt.typed == 0 || seed.is_some()) {
            self.arm_mailbox_wake(to, wake, since(again, now));
            return Ok(queued(match wake.refusal.is_empty() {
                true => RING_OUTSTANDING,
                false => &wake.refusal,
            }));
        }
        if let Some(seed) = seed {
            self.await_tender_harness(ctx, seed).await;
            if self.life.ended() {
                return Ok(Receipt::default());
            }
            let waking = match self.seed_mail_wake(to, seed).await? {
                Ok(waking) => waking,
                Err(held) => return Ok(queued(held)),
            };
            return match recipient.member {
                Some(member) => self.start_member_for_mail(to, wake, member, now).await,
                None => self.resume_waiting_tender(to, waking, wake, now).await,
            };
        }
        match recipient.member {
            Some(member) => self.start_member_for_mail(to, wake, member, now).await,
            None => {
                let reopened = self.reopen_worker_for_mail(to, wake, now).await?;
                Ok(reopened.unwrap_or_else(|| {
                    queued("queued (recipient is gone; waits for it to return)")
                }))
            }
        }
    }

    async fn discard_ineligible_bells_of(&self, addresses: &[Address]) -> Result<()> {
        let roles = self.lock_garden_roles().await;
        for address in addresses {
            self.discard_ineligible_bells(&roles, address).await?;
        }
        Ok(())
    }

    async fn start_member_for_mail(
        self: &Arc<Self>,
        to: &Address,
        wake: &mut Turn<MailboxWake>,
        member: MemberKey,
        now: SystemTime,
    ) -> Result<Receipt> {
        if self
            .revive_members_interrupted_session(member.as_str())
            .await
        {
            self.kick_inbox(to);
            return Ok(Receipt::default());
        }
        let cause = self.inbox_start_cause(to).await?;
        let session = SessionID::new(Uuid::new_v4().to_string());
        let mut bell = self.lock_doorbell(&CancelCtx::background(), &session).await;
        let started = self
            .open_member_for_mail(to, wake, &member, &session, &mut bell, cause, now)
            .await;
        self.forget_idle_doorbell(&session, &bell);
        started
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
    async fn open_member_for_mail(
        self: &Arc<Self>,
        to: &Address,
        wake: &mut Turn<MailboxWake>,
        member: &MemberKey,
        session: &SessionID,
        bell: &mut Turn<Doorbell>,
        cause: String,
        now: SystemTime,
    ) -> Result<Receipt> {
        bell.opens(Opening {
            address: to.clone(),
            member: Some(member.clone()),
            tender_resume: None,
        });
        let request = CrewStartRequest {
            requested_by: self.inbox_start_requester(to).await,
            cause,
            session_id: session.clone(),
            ..CrewStartRequest::default()
        };
        let (d, of, key, id) = (self.clone(), to.clone(), member.clone(), session.clone());
        let admit = Box::pin(async move { d.admit_mail_start(&of, &key, &id, now).await });
        let started = self
            .crew_start_session(member.as_str(), "", Some(admit), request)
            .await;
        if !matches!(&started, Ok(started) if !started.already_in_session) {
            bell.opens_no_more();
            self.store.forget_doorbell(session).await?;
        }
        let started = match started {
            Ok(started) => started,
            Err(err) if err.is::<NoUnread>() => return Ok(Receipt::default()),
            Err(err) if err.is::<CannotStart>() => return Ok(queued(err.to_string())),
            Err(ref err) if let Some(tripwire) = err.downcast_ref::<Tripwire>() => {
                let (seed, _) = self
                    .read_seed(to.as_tender_of().unwrap_or_default())
                    .await?;
                let paused = self.pause_tender_resume(to, &seed, tripwire).await;
                let reopens = since(tripwire.reopens_at, self.clock.now());
                self.arm_mailbox_wake(to, wake, reopens);
                return Ok(queued(paused));
            }
            Err(err) => {
                self.logf(&format!("inbox: mail start for {to} refused: {err}"));
                return Ok(queued(self.retry_refused_start(to, wake, err.to_string())));
            }
        };
        if started.already_in_session {
            self.kick_inbox(to);
            return Ok(Receipt::default());
        }
        if let Some(seed) = to.as_tender_of() {
            let resume = self.member_tender_resume(seed, session.as_str()).await?;
            if let Some(opening) = &mut bell.opening {
                opening.tender_resume = resume;
            }
        }
        Ok(queued(
            self.member_start_queued(member, session.as_str()).await,
        ))
    }

    /// Counts the start for a mailbox, once the member is about to start.
    async fn admit_mail_start(
        &self,
        to: &Address,
        member: &MemberKey,
        session: &SessionID,
        now: SystemTime,
    ) -> std::result::Result<(), HandlerError> {
        let resumes = &self.agents.tender_resumes;
        if let Some(seed) = to.as_tender_of()
            && let Some(tripped) = resumes.tripped(seed, self.clock.now())
        {
            return Err(tripped.into());
        }
        if !self.store.stamp_inbox_wake(to, session, now).await? {
            return Err(NoUnread.into());
        }
        self.log_inbox_exhaustion(to).await;
        if let Some(seed) = to.as_tender_of() {
            let count = resumes.charge(seed, self.clock.now());
            self.unblock_tender_resume(seed).await;
            let member = self.party_name(&Party::member(member.clone())).await;
            let cause = self.seed_mail_cause(to).await;
            let started = format!("started {member} for {cause}");
            self.log_tender_resume(seed, &started, count);
        }
        Ok(())
    }

    async fn ring_session(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &SessionID,
        outstanding: bool,
    ) -> Result<Receipt> {
        loop {
            if let Some(mut bell) = self.lock_open_doorbell(ctx, session).await {
                return self
                    .ring_session_locked(ctx, session, &mut bell, outstanding)
                    .await;
            }
        }
    }

    /// The doorbell of a session that no close has. None once a close that had it has settled, or when one began while
    /// the doorbell was awaited: the caller looks again.
    async fn lock_open_doorbell(
        &self,
        ctx: &CancelCtx,
        session: &SessionID,
    ) -> Option<Turn<Doorbell>> {
        if self.outlast_session_close(session.as_str()).await {
            return None;
        }
        let bell = self.lock_doorbell(ctx, session).await;
        (!self.session_close_under_way(session.as_str())).then_some(bell)
    }

    async fn ring_session_locked(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &SessionID,
        bell: &mut Turn<Doorbell>,
        outstanding: bool,
    ) -> Result<Receipt> {
        let rung = self.ring_when_ready(ctx, session, bell, outstanding).await;
        self.forget_idle_doorbell(session, bell);
        rung
    }

    async fn ring_when_ready(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &SessionID,
        bell: &mut Turn<Doorbell>,
        outstanding: bool,
    ) -> Result<Receipt> {
        bell.timer = None;
        bell.stop_hold = None;
        if self.life.ended() || !self.role.active() {
            return Ok(Receipt::default());
        }
        let Some(holder) = self
            .store
            .across_profiles("inbox delivery checks whether the target session is open")
            .session(session.as_str())
            .await
        else {
            bell.opening = None;
            bell.held_resume.clear();
            self.clear_pending_doorbell(session, bell).await?;
            return Ok(Receipt::default());
        };
        let addresses = self.inbox_addresses_of(session.as_str()).await?;
        self.discard_ineligible_bells_of(&addresses).await?;
        let attempt = self.store.session_inbox(session, addresses.clone()).await?;
        if bell.pending.is_none() {
            let raw = self.store.pending_doorbell_input(session).await?;
            if !raw.is_empty() {
                bell.pending = Some(serde_json::from_str(&raw)?);
            }
        }
        if attempt.unread == 0 {
            bell.opening = None;
            self.clear_pending_doorbell(session, bell).await?;
            return Ok(Receipt::default());
        }
        if let Some(waiting) = self.unready(&holder, bell).await {
            return Ok(queued(waiting));
        }
        let mut bell_held_until = None;
        if bell.opening.is_none() {
            if attempt.live == 0 && attempt.typed == 0 {
                return Ok(Receipt::default());
            }
            let now = self.clock.now();
            let again = due(attempt.last, now);
            if again > now && attempt.typed > 0 {
                bell_held_until = Some(again);
            } else if again > now {
                return Ok(self.ring_again_at(session, bell, again, outstanding));
            }
        }
        if let Some(waiting) = self.cannot_be_rung(&holder, bell).await {
            return Ok(queued(waiting));
        }
        if let Some(pending) = &bell.pending
            && (!self.pending_target_matches(pending, session.as_str()).await
                || bell.opening.is_some() && !pending.finishing_start)
        {
            self.clear_pending_doorbell(session, bell).await?;
        }
        let (state, reason) = self.live_state_with_reason(&holder).await;
        let rung = Rung {
            holder,
            addresses,
            attempt,
            outstanding,
            bell_held_until,
            state,
            reason,
        };
        match self.place_ring(ctx, bell, &rung).await? {
            Ok(placing) if placing.attempt.stage == Stage::Placed => {
                self.ring_placed(bell, &rung, placing).await
            }
            Ok(placing) => self.ring_not_placed(bell, &rung, placing).await,
            Err(receipt) => Ok(receipt),
        }
    }

    /// Why a session that has mail is not ready to be rung.
    async fn unready(&self, holder: &Session, bell: &Doorbell) -> Option<String> {
        let name = session_display_name(holder);
        match self.session_lifecycle_phase(holder.id.as_str()).await {
            SessionPhase::Closing => return Some(format!("queued ({name} is closing)")),
            SessionPhase::Launching => {
                return Some(match bell.opening_member() {
                    Some(member) => self.member_start_queued(member, holder.id.as_str()).await,
                    None if bell.opens_worker() => worker_is_back(holder.id.as_str()),
                    None => format!("queued ({name} is launching; lands once it starts)"),
                });
            }
            _ => {}
        }
        if let Some(host) = self.unreachable_session_host(holder.id.as_str()).await {
            let host = self.outpost_name(&host).await;
            return Some(format!(
                "queued: {} is on {host}, which is unreachable; it rings when {host} is back",
                holder.label
            ));
        }
        let held = !bell.held_resume.is_empty();
        held.then(|| {
            format!("queued: {name} takes its mail after the note that attn resumed it for")
        })
    }

    /// Why nothing can be typed at a session that is due.
    async fn cannot_be_rung(self: &Arc<Self>, holder: &Session, bell: &Doorbell) -> Option<String> {
        if !reads_inbox_doorbells(holder) {
            return Some(NO_PROMPT_READER.into());
        }
        if !self.harness_has_channel(&holder.agent, &holder.kind) {
            return None;
        }
        let reach = self.channel_reach(holder.id.as_str()).await;
        if reach.up {
            return None;
        }
        Some(match bell.opening_member() {
            Some(member) => self.member_start_queued(member, holder.id.as_str()).await,
            None if bell.opens_worker() => worker_is_back(holder.id.as_str()),
            None => format!(
                "queued ({}: {}; lands once it connects)",
                session_display_name(holder),
                reach.reason
            ),
        })
    }

    fn ring_again_at(
        self: &Arc<Self>,
        session: &SessionID,
        bell: &mut Turn<Doorbell>,
        at: SystemTime,
        outstanding: bool,
    ) -> Receipt {
        self.arm_doorbell(session, bell, since(at, self.clock.now()));
        Receipt {
            outstanding,
            ..queued(RING_OUTSTANDING)
        }
    }

    /// Sends the ring that is pending, or else a new one. The receipt when there is nothing to type now.
    async fn place_ring(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        bell: &mut Turn<Doorbell>,
        rung: &Rung,
    ) -> Result<std::result::Result<Placing, Receipt>> {
        let session = &rung.holder.id;
        let mut working = runs_in(&rung.state);
        let mut retried = false;
        loop {
            let fresh = bell.pending.is_none();
            if fresh {
                match self.new_ring(bell, rung, working, retried).await? {
                    Ok(ring) => bell.pending = Some(ring),
                    Err(receipt) => return Ok(Err(receipt)),
                }
            }
            let Some(mut ring) = bell.pending.clone() else {
                return Ok(Err(Receipt::default()));
            };
            if !ring.expected_run().is_empty() && ring.expected_conversation().is_empty() {
                let native = self
                    .store
                    .across_profiles(
                        "inbox delivery reads the session's bound conversation for a pending ring",
                    )
                    .session_conversation(session.as_str())
                    .await
                    .native_id;
                if !native.is_empty() {
                    ring.message.expected_conversation = Some(native);
                    bell.pending = Some(ring.clone());
                    self.save_pending_doorbell(session, &ring).await?;
                }
            }
            let addresses = self.held_ring_addresses(&ring.record()).await?;
            let opened = ring.opened()?;
            if let Some(record) = &mut ring.message.ring {
                let asks = self.has_unanswered_asks(session.as_str()).await;
                record.keep_turn = asks.then_some(true);
            }
            bell.pending = Some(ring.clone());
            let delivery = Delivery::from_message(ring.message.clone());
            let attempt = self.place_delivery(ctx, session.as_str(), &delivery).await;
            let unanswered = matches!(attempt.err, Some(InputError::CallFailed(_)));
            let runs_a_turn = !unanswered
                && attempt
                    .err
                    .as_ref()
                    .is_some_and(InputError::is_target_running_turn);
            let lapsed = !ring.lapsed_turns.is_empty();
            if !retried && lapsed && attempt.stage == Stage::Deferred && runs_a_turn {
                self.clear_pending_doorbell(session, bell).await?;
                working = true;
                retried = true;
                continue;
            }
            if lapsed && !attempt.uncertain && !unanswered && !runs_a_turn {
                let lapsed = ring.lapsed_turns.clone();
                self.store.drop_peer_turn(lapsed, "").await?;
            }
            return Ok(Ok(Placing {
                ring,
                addresses,
                opened,
                attempt,
                unanswered,
                fresh,
            }));
        }
    }

    async fn new_ring(
        self: &Arc<Self>,
        bell: &mut Turn<Doorbell>,
        rung: &Rung,
        working: bool,
        retried: bool,
    ) -> Result<std::result::Result<InboxRing, Receipt>> {
        let session = &rung.holder.id;
        let bell_waits_for_prompt =
            rung.attempt.typed > 0 && (retried || !prompt_ready(&rung.state, &rung.reason));
        let tools = self.session_carries_agent_tools(session.as_str()).await;
        let taking = Taking {
            bell: rung.bell_held_until.is_none() && !bell_waits_for_prompt,
            working,
            tools,
        };
        let addresses = rung.addresses.clone();
        let profile = &rung.holder.profile_id;
        let mut paste = self
            .inbox_paste(addresses, profile.as_str(), taking)
            .await?;
        if paste.text.is_empty() {
            if !paste.lapsed_turns.is_empty() {
                self.store.drop_peer_turn(paste.lapsed_turns, "").await?;
            }
            if let Some(until) = rung.bell_held_until {
                return Ok(Err(self.ring_again_at(
                    session,
                    bell,
                    until,
                    rung.outstanding,
                )));
            }
            return Ok(Err(queued(match bell.opening_member() {
                Some(member) => self.member_start_queued(member, session.as_str()).await,
                None => NOT_TAKING_INPUT.into(),
            })));
        }
        let mut opened = String::new();
        let mut resumes = false;
        if let Some(opening) = &bell.opening {
            paste.notice = None;
            opened = opening.address.to_string();
            if let Some(resume) = &opening.tender_resume {
                resumes = true;
                paste = self.paste_with_resume(resume, paste, tools).await;
            }
        }
        if paste.voice() == Voice::Attn && self.is_bots_session(session).await {
            paste.text = render_text("session", "inbox-note", &[("text", &paste.text)]);
        }
        let key = Uuid::new_v4().to_string();
        let mut input = Delivery::inbox_ring(&key, &paste.text, paste.when(), paste.voice());
        input.bypass_initial_gate = bell.opening_member().is_none();
        input.turn = turn_use(paste.turn.as_ref());
        input.from = paste.from;
        input.ask = paste.ask;
        input.shown = paste.shown;
        let at = self.clock.now();
        let recorded = rung.addresses.iter().map(ToString::to_string).collect();
        input.ring = Some(InboxRingRecord {
            address: Address::session(session.as_str()).to_string(),
            addresses: some(recorded),
            session_id: Some(session.clone()),
            profile_id: profile.clone(),
            stamp: inbox_ring_stamp(at),
            typed: some(paste.typed),
            notified: paste.notified,
            captures: some(paste.captures),
            authorized_seeds: some(paste.authorized_seeds),
            turn: paste.turn,
            notice: paste.notice,
            keep_turn: self
                .has_unanswered_asks(session.as_str())
                .await
                .then_some(true),
        });
        let run = self.store.agent_driver_run(session.as_str()).await;
        if run.route == DIRECT && !run.run_id.is_empty() {
            input.expected_driver_run = run.run_id;
            let conversation = self
                .store
                .across_profiles(
                    "inbox delivery reads the session's bound conversation for a new ring",
                )
                .session_conversation(session.as_str())
                .await;
            input.expected_conversation = conversation.native_id;
        }
        let ring = InboxRing {
            message: input.message(session.as_str()),
            finishing_start: bell.opening.is_some(),
            opened,
            bell_waits_for_prompt,
            resumes,
            held_until: rung.bell_held_until,
            at: Some(at),
            lapsed_turns: paste.lapsed_turns,
        };
        if !ring.expected_run().is_empty() {
            self.save_pending_doorbell(session, &ring).await?;
        }
        Ok(Ok(ring))
    }

    /// Puts the note of the wait in front. The user's own words come after it, in a ring of their own.
    async fn paste_with_resume(
        &self,
        resume: &TenderResume,
        paste: InboxPaste,
        tools: bool,
    ) -> InboxPaste {
        let note = resume.text(tools);
        let from = Some(self.seed_as_from(&resume.seed).await);
        if paste.typed.is_empty() {
            return InboxPaste {
                text: format!("{note}\n\n{}", paste.text),
                from,
                ..paste
            };
        }
        InboxPaste {
            text: note,
            prompt_ready: true,
            lapsed_turns: paste.lapsed_turns,
            from,
            ..InboxPaste::default()
        }
    }

    async fn is_bots_session(&self, session: &SessionID) -> bool {
        match self.store.bot_of_session(session).await {
            Ok(bot) => bot.is_some(),
            Err(err) => {
                self.logf(&format!("bots: read the bot of session {session}: {err}"));
                false
            }
        }
    }

    async fn ring_placed(
        self: &Arc<Self>,
        bell: &mut Turn<Doorbell>,
        rung: &Rung,
        placing: Placing,
    ) -> Result<Receipt> {
        let Placing {
            ring,
            addresses,
            opened,
            attempt,
            ..
        } = placing;
        let session = &rung.holder.id;
        let record = ring.record();
        let typed = record.typed.unwrap_or_default();
        let at = ring.at.unwrap_or_else(attn_rt::golang::zero_time);
        let profile_id = rung.holder.profile_id.clone();
        let captures = record.captures.unwrap_or_default();
        let seeds = record.authorized_seeds.unwrap_or_default();
        let facts = move |read_at: &str| {
            let payload = ReadPayload {
                profile_id: profile_id.as_str(),
                read_at,
            };
            let captures = captures
                .iter()
                .map(|id| Event::with_payload(QUICK_CAPTURE_READ, id, &payload));
            let seeds = seeds
                .iter()
                .map(|id| Event::with_payload(SEED_AUTHORIZATION_TYPED, id, &payload));
            captures.chain(seeds).collect()
        };
        let read_at = self
            .store
            .ring_session(
                session,
                addresses.clone(),
                opened.clone(),
                typed.clone(),
                attempt.held,
                record.notified,
                at,
                facts,
            )
            .await;
        let failed = read_at.as_ref().err().map(ToString::to_string);
        pausepoint::done(pausepoints::INBOX_RING_RECORDED, failed.as_deref()).await;
        read_at?;
        bell.pending = None;
        if let Some(opening) = &mut bell.opening {
            opening.tender_resume = None;
        }
        if ring.resumes && attempt.held {
            bell.held_resume = ring.message.delivery_id.clone();
        }
        let own = Address::session(session.as_str());
        if let Some(opened) =
            opened.filter(|opened| opened.as_tender_of().is_some() || *opened == own)
        {
            self.store.end_inbox_wake(&opened).await?;
        }
        self.announce_committed().await;
        if !attempt.held && !typed.is_empty() {
            self.end_waits_on_read_items(typed.clone()).await;
        }
        if !ring.bell_waits_for_prompt {
            bell.opening = None;
        }
        if !ring.finishing_start {
            self.log_doorbell_exhaustion(session, addresses).await;
        }
        if record.notified {
            self.arm_doorbell(session, bell, ATTEMPT_DELAY);
        } else if let Some(until) = ring.held_until {
            self.arm_doorbell(session, bell, since(until, self.clock.now()));
        }
        let remaining = self.store.session_inbox(session, rung.addresses.clone());
        if remaining.await.is_ok_and(|remaining| remaining.typed > 0) {
            self.kick_doorbell(session.as_str());
        }
        let mut detail = format!("notified {}", session_display_name(&rung.holder));
        if let Some(taken_as) = &attempt.taken_as
            && let Err(err) = self.store.deliver_peer_as(typed, taken_as).await
        {
            self.logf(&format!(
                "inbox: session {session} took its mail as {taken_as}; recording that failed: {err}"
            ));
            detail = DELIVERY_DEFERRED.into();
        }
        Ok(Receipt {
            rang: true,
            ..queued(detail)
        })
    }

    async fn ring_not_placed(
        self: &Arc<Self>,
        bell: &mut Turn<Doorbell>,
        rung: &Rung,
        placing: Placing,
    ) -> Result<Receipt> {
        let Placing {
            ring,
            attempt,
            unanswered,
            fresh,
            ..
        } = placing;
        let session = &rung.holder.id;
        let record = ring.record();
        let refusal = attempt.err.as_ref();
        let stopped = matches!(refusal, Some(InputError::SessionStopped(_)));
        let failed = attempt.stage == Stage::Failed;
        if record.turn.is_some() && (failed || stopped) {
            let detail = match stopped {
                true => queued_detail(refusal),
                false => {
                    let refusal = refusal.map(ToString::to_string).unwrap_or_default();
                    format!("queued ({refusal}{TURN_LAPSED_SUFFIX}")
                }
            };
            let typed = record.typed.unwrap_or_default();
            self.store.drop_peer_turn(typed, &detail).await?;
            self.clear_pending_doorbell(session, bell).await?;
            self.kick_doorbell(session.as_str());
            return Ok(queued(detail));
        }
        let known = !unanswered && !attempt.uncertain;
        if failed || known && (fresh || ring.expected_run().is_empty()) {
            self.clear_pending_doorbell(session, bell).await?;
        }
        let mut detail = queued_detail(refusal);
        if let (Some(turn), Some(InputError::BlockedByApproval)) = (&record.turn, refusal) {
            detail = format!(
                "queued (target is waiting on an approval; your {turn} reaches its turn once the question closes, or waits for the turn to end)"
            );
        }
        if detail == NOT_TAKING_INPUT && ring.finishing_start {
            detail = match bell.opening_member() {
                Some(member) => self.member_start_queued(member, session.as_str()).await,
                None if bell.opens_worker() => worker_is_back(session.as_str()),
                None => detail,
            };
        }
        match refusal.and_then(InputError::retry_delay) {
            Some(delay) if stopped => self.ring_after_stop_hold(session, bell, delay),
            Some(delay) => self.arm_doorbell(session, bell, delay),
            None => {}
        }
        Ok(queued(detail))
    }

    /// Learns what became of a ring that a session held back.
    async fn settle_inbox_ring(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: InboxRingSettleMessage,
    ) -> std::result::Result<Nothing, PartError> {
        let settled = self.settle_ring(&ctx, m).await;
        let failed = settled.as_ref().err().map(ToString::to_string);
        pausepoint::done(pausepoints::INBOX_RING_SETTLED, failed.as_deref()).await;
        settled.map(|()| Nothing {})
    }

    async fn settle_ring(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: InboxRingSettleMessage,
    ) -> Result<()> {
        let about = |err: HandlerError| format!("inbox ring {}: {err}", m.delivery_id);
        let addresses = self.held_ring_addresses(&m.ring).await.map_err(about)?;
        let session = match m.ring.session_id.clone() {
            Some(session) => session,
            None => match addresses.first() {
                Some(first) => {
                    let holder = self.inbox_holder(first).await;
                    holder.map(|holder| holder.id).unwrap_or_default()
                }
                None => SessionID::default(),
            },
        };
        let mut bell = self.lock_doorbell(ctx, &session).await;
        let settled = self
            .settle_held_ring(&session, &mut bell, addresses, m)
            .await;
        self.forget_idle_doorbell(&session, &bell);
        settled
    }

    async fn settle_held_ring(
        self: &Arc<Self>,
        session: &SessionID,
        bell: &mut Turn<Doorbell>,
        addresses: Vec<Address>,
        m: InboxRingSettleMessage,
    ) -> Result<()> {
        let id = &m.delivery_id;
        let ring = m.ring;
        let typed = ring.typed.unwrap_or_default();
        let resume_settled = !bell.held_resume.is_empty() && bell.held_resume == *id;
        if resume_settled {
            bell.held_resume.clear();
        }
        if m.outcome == InboxRingOutcome::Placed {
            let placed =
                self.store
                    .place_held_ring(addresses, typed.clone(), &ring.stamp, m.taken_as);
            placed
                .await
                .map_err(|err| format!("inbox ring {id}: {err}"))?;
            if !typed.is_empty() {
                self.end_waits_on_read_items(typed).await;
            }
            if resume_settled {
                self.kick_doorbell(session.as_str());
            }
            return Ok(());
        }
        if ring.turn.is_some() {
            let dropped = self.store.drop_peer_turn(typed.clone(), "").await;
            dropped.map_err(|err| format!("inbox ring {id}: {err}"))?;
        }
        let pending = bell.pending.as_ref();
        if pending.is_some_and(|pending| pending.message.delivery_id == *id) {
            self.clear_pending_doorbell(session, bell).await?;
        }
        let subject = Address::session(session.as_str()).to_string();
        let fact = InboxRingReturned {
            profile_id: ring.profile_id.into_inner(),
            captures: ring.captures.unwrap_or_default(),
            authorized_seeds: ring.authorized_seeds.unwrap_or_default(),
        };
        let facts = vec![Event::with_payload(INBOX_RING_RETURNED, &subject, &fact)];
        let returned = self.store.return_inbox_ring(
            session,
            addresses,
            typed,
            ring.notified,
            &ring.stamp,
            facts,
        );
        returned
            .await
            .map_err(|err| format!("return ring to {session}: {err}"))?;
        self.announce_committed().await;
        self.kick_doorbell(session.as_str());
        Ok(())
    }

    async fn held_ring_addresses(&self, ring: &InboxRingRecord) -> Result<Vec<Address>> {
        let one = std::slice::from_ref(&ring.address);
        let recorded = ring.addresses.as_deref().filter(|all| !all.is_empty());
        let mut addresses = Vec::new();
        for recorded in recorded.unwrap_or(one) {
            addresses.push(match recorded.strip_prefix("chief:") {
                Some(profile) => self.migrated_chief_mailbox(profile).await?,
                None => Address::parse(recorded)?,
            });
        }
        Ok(addresses)
    }

    /// Where the mail of a profile's Chief is, for a ring from before the Chief was a crew member.
    async fn migrated_chief_mailbox(&self, profile: &str) -> Result<Address> {
        let chiefs = self.store.profile_chief_members().await?;
        let chief = chiefs.get(profile).map(String::as_str).unwrap_or_default();
        let key = MemberKey::parse(chief);
        let key = key.map_err(|err| format!("profile {profile} has no Chief member: {err}"))?;
        Ok(member_address(key))
    }

    async fn project_returned_ring(self: &Arc<Self>, event: &Event) {
        let Some(returned) = self.decode_fact::<InboxRingReturned>(event) else {
            return;
        };
        if !returned.authorized_seeds.is_empty() {
            self.project_garden_seeds().await;
        }
        for id in returned.captures {
            let record = self
                .store
                .for_profile(&returned.profile_id)
                .quick_capture(&id)
                .await;
            match record {
                Err(err) => self.logf(&format!(
                    "returned ring projection: quick capture {id}: {err}"
                )),
                Ok(record) if record.read_at.is_some() => {}
                Ok(_) => {
                    let unread = QuickCaptureUnreadMessage {
                        profile_id: ProfileID::new(&returned.profile_id),
                        capture_id: id,
                        ..QuickCaptureUnreadMessage::default()
                    };
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "it is a projection: the fact came first"
                    )]
                    self.publish_to_app(&returned.profile_id, &json!(unread));
                }
            }
        }
    }

    async fn log_doorbell_exhaustion(&self, session: &SessionID, addresses: Vec<Address>) {
        let attempt = self.store.session_inbox(session, addresses).await;
        self.log_exhaustion(&format!("session {session}"), attempt.ok());
    }

    pub async fn log_inbox_exhaustion(&self, of: &Address) {
        let attempt = self.store.inbox_attempt(of).await;
        self.log_exhaustion(&of.to_string(), attempt.ok());
    }

    fn log_exhaustion(&self, rung: &str, attempt: Option<InboxAttempt>) {
        if let Some(attempt) = attempt
            && attempt.unread > 0
            && attempt.live == 0
        {
            self.logf(&format!(
                "inbox: stopped ringing {rung} after {MAX_ATTEMPTS} attempts (inbox.MaxAttempts={MAX_ATTEMPTS}); {} unread wait for a read or a new item",
                attempt.unread
            ));
        }
    }

    async fn member_start_queued(&self, member: &MemberKey, session: &str) -> String {
        format!(
            "started {} in session {}; notification queued until it reaches a safe prompt",
            self.party_name(&Party::member(member.clone())).await,
            sessionref::short(session)
        )
    }

    pub fn retry_refused_start(
        self: &Arc<Self>,
        of: &Address,
        wake: &mut Turn<MailboxWake>,
        refusal: String,
    ) -> String {
        wake.refusal = refusal.clone();
        self.arm_mailbox_wake(of, wake, ATTEMPT_DELAY);
        refusal
    }

    pub fn arm_mailbox_wake(
        self: &Arc<Self>,
        of: &Address,
        wake: &mut Turn<MailboxWake>,
        delay: Duration,
    ) {
        let (d, of, gate) = (self.clone(), of.clone(), wake.gate().clone());
        wake.timer = None;
        wake.timer = Some(self.arm("inbox", delay, move |id| {
            Box::pin(async move {
                let ctx = CancelCtx::background();
                let mut wake = gate.lock(&ctx).await;
                if !is_armed(&wake.timer, id) {
                    return;
                }
                if let Err(err) = d.deliver_mailbox(&ctx, &of, &mut wake).await {
                    d.logf(&format!("inbox: {of}: {err}"));
                }
            })
        }));
    }

    fn arm_doorbell(
        self: &Arc<Self>,
        session: &SessionID,
        bell: &mut Turn<Doorbell>,
        delay: Duration,
    ) {
        bell.timer = None;
        bell.timer = Some(self.arm_ring("inbox", session, bell, delay, |bell| &bell.timer));
    }

    fn ring_after_stop_hold(
        self: &Arc<Self>,
        session: &SessionID,
        bell: &mut Turn<Doorbell>,
        delay: Duration,
    ) {
        let hold = self.arm_ring("inbox-stop-hold", session, bell, delay, |bell| {
            &bell.stop_hold
        });
        bell.stop_hold = Some(hold);
    }

    fn arm_ring(
        self: &Arc<Self>,
        name: &str,
        session: &SessionID,
        bell: &Turn<Doorbell>,
        delay: Duration,
        timer: fn(&Doorbell) -> &Option<Armed>,
    ) -> Armed {
        let (d, session, gate) = (self.clone(), session.clone(), bell.gate().clone());
        self.arm(name, delay, move |id| {
            Box::pin(async move {
                let ctx = CancelCtx::background();
                let gate: Arc<Gate<Doorbell>> = gate;
                let mut bell = loop {
                    d.outlast_session_close(session.as_str()).await;
                    let bell = gate.lock(&ctx).await;
                    if !d.session_close_under_way(session.as_str()) {
                        break bell;
                    }
                };
                if !is_armed(timer(&bell), id) {
                    return;
                }
                let rung = d.ring_session_locked(&ctx, &session, &mut bell, true);
                if let Err(err) = rung.await {
                    d.logf(&format!("inbox: session {session}: {err}"));
                }
            })
        })
    }

    async fn recover_inbox(&self) {
        match self.store.unread_inbox_addresses().await {
            Ok(addresses) => self.kick_inboxes(&addresses),
            Err(err) => self.logf(&format!("inbox: recover: {err}")),
        }
    }

    /// Rings a session that reached a state in which it may take its mail.
    pub fn kick_session_inbox(&self, session: &str, state: &attn_protocol::SessionState) {
        if phase_allows(Placement::WhenWorkingOrPromptReady, state) {
            self.kick_doorbell(session);
        }
    }

    fn kick_inboxes_when_due(&self, addresses: &[Address]) {
        for address in addresses {
            self.kick_inbox_retrying(address, Retry::WhenDue);
        }
    }

    async fn kick_seed_inboxes(&self) {
        match self.store.unread_inbox_addresses().await {
            Ok(mut addresses) => {
                addresses.retain(|address| address.as_tender_of().is_some());
                self.kick_inboxes_when_due(&addresses);
            }
            Err(err) => self.logf(&format!("inbox: seed holder change: {err}")),
        }
    }

    /// Rings the mail of whoever got a reader.
    fn inbox_holder_changed(self: &Arc<Self>, event: &Event) {
        if !self.role.active() {
            return;
        }
        let name = &event.name[..];
        let subject = event.subject.clone();
        let d = self.clone();
        if SEED_HOLDER_CHANGES.contains(&name) {
            return self.kick_inbox(&Address::tender_of(subject));
        }
        if CREW_CHANGES.contains(&name) {
            match MemberKey::parse(&subject) {
                Ok(key) => self.kick_inbox(&member_address(key)),
                Err(err) => self.logf(&format!(
                    "inbox: crew fact for {}: {err}",
                    attn_rt::golang::quote(&subject)
                )),
            }
            return self.spawn_held("inbox-seed-holder-change", move |_| async move {
                d.kick_seed_inboxes().await;
            });
        }
        let launched = name == SESSION_LAUNCH_CHANGED;
        self.spawn_held("inbox-holder-change", move |_| async move {
            if launched && d.is_session_launching(&subject).await {
                return;
            }
            match d.inbox_addresses_of(&subject).await {
                Ok(addresses) => d.kick_inboxes_when_due(&addresses),
                Err(err) => d.logf(&format!("inbox: addresses of {subject}: {err}")),
            }
            d.kick_seed_inboxes().await;
        });
    }

    async fn pause_inbox(&self) {
        let ctx = CancelCtx::background();
        for gate in self.agents.inbox.wakes.all() {
            gate.lock(&ctx).await.timer = None;
        }
        for gate in self.agents.inbox.bells.all() {
            let mut bell = gate.lock(&ctx).await;
            bell.timer = None;
            bell.stop_hold = None;
        }
    }
}

pub fn since(at: SystemTime, now: SystemTime) -> Duration {
    at.duration_since(now).unwrap_or_default()
}
