//! The pushes that tell a phone of a wait or an ask, and that take the notification back once it is over. A push goes out
//! once, waits while the user is at a computer, and survives a restart while it waits.

use std::collections::{HashMap, HashSet};
use std::future;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::setting::PHONE_HOLD_AT_COMPUTER;
use attn_network::cloudlink::{Link, MAX_PUSH_PLAINTEXT_BYTES, PushError};
use attn_protocol::Session;
use attn_protocol::SessionState;
use attn_rt::bus::Event;
use attn_rt::golang::duration_string;
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_session_monitor::RuntimeCore;
use attn_store::{
    HeldPhonePush, PhonePairing, PhonePushBell, SentPhonePush, effective_phone_push_bell,
};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::home_gateway::PUSH_CLEAR_API;
use crate::pairing::cloudlink_pairing;
use crate::phone_push_fit::Fitted;
use crate::phone_push_note::{FRESH_FOR, PhoneNote};
use crate::prelude::*;
use attnd_base::daemon::facts::{
    ASK_AMENDED, ASK_CLOSED, ASK_OPENED, ASK_PASSED, SESSION_CLOSED, SESSION_STATE_CHANGED,
    SESSION_TERMINATED, SESSION_UNREGISTERED, WORKTREE_SESSIONS_REMOVED,
};
use attnd_base::pausepoints::PHONE_PUSH_SENT;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::phone_push::{PhonePushes, PushFact};

pub const PHONE_PUSH_CONSUMER: &str = "phone_push";

const LINK_WAIT_TIMER: &str = "phone-push-link-wait";

const RELEASE_TIMER: &str = "phone-push-release";

/// How long a sent push whose clear never came stays in the store. The row of an active one goes with its clear, its
/// pairing or its profile. 30 days covers a long absence, and what Apple and Google keep of a push, 28 to 30 days.
const SENT_KEPT_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);

pub const PHONE_PUSH_FACTS: [&str; 9] = [
    SESSION_STATE_CHANGED,
    ASK_OPENED,
    ASK_PASSED,
    ASK_AMENDED,
    ASK_CLOSED,
    SESSION_CLOSED,
    SESSION_UNREGISTERED,
    SESSION_TERMINATED,
    WORKTREE_SESSIONS_REMOVED,
];

/// What only the task that pushes keeps, so that a push, a hold and a release never meet.
pub struct Pushing {
    pub(super) d: Arc<Daemon>,
    link: Arc<Link>,
    pushes: Arc<PhonePushes>,
    facts: mpsc::Receiver<PushFact>,
    held: Vec<HeldPhonePush>,
    /// When this run read the held pushes of the run before it.
    restored_at: Option<SystemTime>,
    /// By session, the wait that a phone was told of last, and the turn of the agent's that it was told of last.
    pub(super) pushed_episode: HashMap<String, String>,
    pub(super) pushed_agent_turn: HashMap<String, String>,
}

/// When the held pushes are looked at again, if nothing else happens before.
enum Wake {
    Never,
    At(SystemTime),
    Connected(CancellationToken),
    Recovered,
}

enum Waited {
    Connected,
    Expired,
}

#[derive(Serialize)]
struct Clear<'a> {
    v: i64,
    #[serde(rename = "type")]
    kind: &'static str,
    home_id: &'a str,
    profile_id: &'a str,
    ids: [&'a str; 1],
    time: i64,
}

fn unix_millis(at: SystemTime) -> i64 {
    let since = at.duration_since(SystemTime::UNIX_EPOCH);
    i64::try_from(since.unwrap_or_default().as_millis()).unwrap_or(i64::MAX)
}

fn collapse_id(profile: &str, id: &str) -> String {
    let digest = Sha256::digest(format!("{profile}\n{id}"));
    digest[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn level_allows(level: &str, attention: bool) -> bool {
    match level {
        "none" => false,
        "attention" => attention,
        _ => true,
    }
}

/// Why this phone is not told. None when it is.
fn suppressed(
    phone: &PhonePairing,
    bells: &[PhonePushBell],
    rule_allows: bool,
    note: &PhoneNote,
) -> Option<String> {
    if phone.push_paused {
        return Some("paused".into());
    }
    if let Some(bell) = effective_phone_push_bell(bells, &phone.phone_id) {
        let of = match bell.device_id.is_empty() {
            true => "bell_session",
            false => "bell_phone",
        };
        let allows = level_allows(&bell.level, note.attention);
        return (!allows).then(|| format!("{of}={}", bell.level));
    }
    if !rule_allows {
        return Some("profile_roles".into());
    }
    if note.automations_queue && phone.push_default == "all" {
        return (!note.attention && !note.user_stop).then(|| "automations_queue".into());
    }
    let allows = level_allows(&phone.push_default, note.attention);
    (!allows).then(|| format!("default={}", phone.push_default))
}

pub fn register(f: &mut Features) {
    f.setting_changed([&PHONE_HOLD_AT_COMPUTER], |d, _| async move {
        d.phone_hold_changed();
    });
}

#[methods]
impl PhonePushes {
    pub fn new(d: &Arc<Daemon>, link: &Arc<Link>) -> (Arc<PhonePushes>, Pushing) {
        let (hand, facts) = mpsc::channel(1);
        let pushes = Arc::new(PhonePushes {
            facts: hand,
            hold_changed: Notify::new(),
        });
        let pushing = Pushing {
            d: d.clone(),
            link: link.clone(),
            pushes: pushes.clone(),
            facts,
            held: Vec::new(),
            restored_at: None,
            pushed_episode: HashMap::new(),
            pushed_agent_turn: HashMap::new(),
        };
        (pushes, pushing)
    }

    /// The event stays in the log when the pushing ends before it is done with it.
    pub async fn handle(&self, ctx: CancelCtx, event: Event) -> Result<(), String> {
        let (handled, done) = oneshot::channel();
        let fact = PushFact {
            ctx: ctx.clone(),
            event,
            handled,
        };
        let taken = ctx.wait(self.facts.send(fact)).await;
        if matches!(taken, Ok(Ok(())))
            && let Ok(done) = done.await
        {
            return done;
        }
        Err(ctx.done().await.to_string())
    }

    /// Looks again at whether the held pushes are due.
    pub fn hold_changed(&self) {
        self.hold_changed.notify_one();
    }
}

impl Pushing {
    pub async fn run(mut self, ctx: CancelCtx) {
        let cutoff = unix_millis(self.d.clock.wall() - SENT_KEPT_FOR);
        if let Err(err) = self.d.store.prune_sent_phone_pushes_before(cutoff).await {
            self.d
                .logf(&format!("phone push: pruning sent pushes: {err}"));
        }
        match self.d.store.held_phone_pushes().await {
            Ok(held) if held.is_empty() => {}
            Ok(held) => {
                self.held = held;
                self.restored_at = Some(self.d.clock.wall());
            }
            Err(err) => self
                .d
                .logf(&format!("phone push: reading held pushes: {err}")),
        }
        loop {
            let wake = self.release_due(&ctx).await;
            let due = wake.waited(&self.d);
            tokio::select! {
                Some(fact) = self.facts.recv() => {
                    if fact.ctx.err().is_some() {
                        continue;
                    }
                    let done = self.push_within(&ctx, &fact).await;
                    let _ = fact.handled.send(done);
                }
                () = self.pushes.hold_changed.notified() => {}
                () = due => {}
                _ = ctx.done() => return,
            }
        }
    }

    /// Handles the event under a context that ends with the event's and with the link.
    async fn push_within(&mut self, link: &CancelCtx, fact: &PushFact) -> Result<(), String> {
        let (ctx, cancel) = fact.ctx.with_cancel();
        let link_ended = async {
            link.done().await;
            cancel.cancel();
            future::pending().await
        };
        tokio::select! {
            done = self.handle_fact(&ctx, &fact.event) => done,
            done = link_ended => done,
        }
    }

    async fn handle_fact(&mut self, ctx: &CancelCtx, event: &Event) -> Result<(), String> {
        let now = self.d.clock.wall();
        let subject = &event.subject;
        let session_push = format!("s:{subject}");
        match &event.name[..] {
            ASK_CLOSED => {
                self.forget(ASK_OPENED, subject).await;
                self.forget(ASK_PASSED, subject).await;
                self.clear(ctx, &format!("a:{subject}"), now, |_| true)
                    .await
            }
            ASK_AMENDED => {
                self.clear(ctx, &format!("a:{subject}"), now, |sent| sent.inline_reply)
                    .await
            }
            SESSION_CLOSED | SESSION_UNREGISTERED | SESSION_TERMINATED => {
                self.forget_pushed(subject);
                self.forget(SESSION_STATE_CHANGED, subject).await;
                self.clear(ctx, &session_push, now, |_| true).await
            }
            WORKTREE_SESSIONS_REMOVED => self.sweep_removed_sessions(ctx, now).await,
            SESSION_STATE_CHANGED => {
                let (session, view) = self.d.phone_push_session_for_event(event).await;
                if let Some(at) = self.held_at(SESSION_STATE_CHANGED, subject) {
                    let held = &self.held[at];
                    let valid = |session| {
                        let view = view.as_ref();
                        view.is_none_or(|view| self.d.held_session_valid(held, session, view))
                    };
                    if !session.as_ref().is_some_and(valid) {
                        self.forget(SESSION_STATE_CHANGED, subject).await;
                    }
                }
                let owed = |session: &&Session| session.turn_owed == Some(true);
                let owing = session.as_ref().filter(owed);
                if owing.is_some_and(|session| !self.runs_again(session, view.as_ref())) {
                    return self.push(ctx, event).await;
                }
                if owing.is_none() {
                    self.forget_pushed(subject);
                }
                self.clear(ctx, &session_push, now, |_| true).await
            }
            ASK_OPENED | ASK_PASSED => self.push(ctx, event).await,
            _ => Ok(()),
        }
    }

    /// Whether the session went on after the user answered it, so that what a phone was told is over.
    fn runs_again(&self, session: &Session, core: Option<&RuntimeCore>) -> bool {
        matches!(
            session.state,
            attn_protocol::SessionState::Working
                | attn_protocol::SessionState::Launching
                | attn_protocol::SessionState::Scheduled
        ) && (self.pushed_approval(session.id.as_str()) || core.is_some_and(|core| core.user_run))
    }

    fn pushed_approval(&self, session: &str) -> bool {
        let pushed = self.pushed_episode.get(session);
        let state = pushed.and_then(|pushed| pushed.split_once('@'));
        state.is_some_and(|(state, _)| state == SessionState::PendingApproval.as_str())
    }

    fn forget_pushed(&mut self, session: &str) {
        self.pushed_episode.remove(session);
        self.pushed_agent_turn.remove(session);
    }

    async fn sweep_removed_sessions(
        &mut self,
        ctx: &CancelCtx,
        now: SystemTime,
    ) -> Result<(), String> {
        for held in self.held.clone() {
            if held.fact == SESSION_STATE_CHANGED
                && self
                    .d
                    .store
                    .across_profiles(
                        "phone push sweeper drops held events for closed sessions across profiles",
                    )
                    .session(&held.subject)
                    .await
                    .is_none()
            {
                self.forget(&held.fact, &held.subject).await;
            }
        }
        let sent = match self.d.store.sent_session_phone_pushes().await {
            Ok(sent) => sent,
            Err(err) => {
                self.d
                    .logf(&format!("phone push: reading sent session pushes: {err}"));
                return Ok(());
            }
        };
        let mut seen = HashSet::new();
        for push in sent {
            if !seen.insert(push.id.clone())
                || self
                    .d
                    .store
                    .across_profiles(
                        "phone push sweeper clears pushes for closed sessions across profiles",
                    )
                    .session(&push.session_id)
                    .await
                    .is_some()
            {
                continue;
            }
            self.forget_pushed(&push.session_id);
            self.clear(ctx, &push.id, now, |_| true).await?;
        }
        Ok(())
    }

    /// Takes back the notifications that a phone may still show.
    async fn clear(
        &self,
        ctx: &CancelCtx,
        id: &str,
        at: SystemTime,
        wanted: fn(&SentPhonePush) -> bool,
    ) -> Result<(), String> {
        let d = &self.d;
        let until = d.clock.wall() + FRESH_FOR;
        loop {
            let mut sent = match d.store.sent_phone_pushes_for_id(id).await {
                Ok(sent) => sent,
                Err(err) => {
                    d.logf(&format!("phone push: reading sent ledger for {id}: {err}"));
                    return Ok(());
                }
            };
            sent.retain(wanted);
            if sent.is_empty() {
                return Ok(());
            }
            let connected = self.link.next_connect();
            let Err(down) = self.send_clear(id, &sent, unix_millis(at)).await else {
                return Ok(());
            };
            d.logf(&format!(
                "phone push: waiting up to {} for the link to clear {id}: {down}",
                self.left(until)
            ));
            if let Waited::Expired = self.await_connect(ctx, connected, until).await? {
                d.logf(&format!("phone push: dropped clear {id}: the link stayed down past the {} freshness limit: {down}", duration_string(FRESH_FOR)));
                self.forget_sent(&sent).await;
                return Ok(());
            }
        }
    }

    pub fn left(&self, until: SystemTime) -> String {
        let left = until.duration_since(self.d.clock.wall());
        duration_string(left.unwrap_or_default())
    }

    async fn await_connect(
        &self,
        ctx: &CancelCtx,
        connected: CancellationToken,
        until: SystemTime,
    ) -> Result<Waited, String> {
        let mut expires = self.d.clock.new_timer_at(LINK_WAIT_TIMER, until);
        tokio::select! {
            () = connected.cancelled() => Ok(Waited::Connected),
            _ = expires.fired() => Ok(Waited::Expired),
            err = ctx.done() => Err(err.to_string()),
        }
    }

    /// When what is held goes out. None while nothing is to be held.
    fn release_at(&self) -> Option<SystemTime> {
        if !self.d.on(&PHONE_HOLD_AT_COMPUTER) {
            return None;
        }
        let restored = self.restored_at.map(|at| at + self.d.presence_idle_limit());
        self.d.present_until().max(restored)
    }

    pub fn holds(&self, fact: &str, subject: &str) -> bool {
        let now = Some(self.d.clock.wall());
        now < self.release_at()
            && (now < self.d.present_until() || self.held_at(fact, subject).is_some())
    }

    async fn release_due(&mut self, ctx: &CancelCtx) -> Wake {
        if self.held.is_empty() {
            self.restored_at = None;
            return Wake::Never;
        }
        if let Some(at) = self.release_at().filter(|at| self.d.clock.wall() < *at) {
            return Wake::At(at);
        }
        if self.d.is_recovering() {
            return Wake::Recovered;
        }
        while let Some(held) = self.held.first().cloned() {
            let HeldPhonePush {
                fact,
                subject,
                kind,
                ..
            } = &held;
            let connected = self.link.next_connect();
            match self.held_note(ctx, &held).await {
                None => self.d.logf(&format!(
                    "phone push: dropped held {kind} {subject}: it no longer needs a push"
                )),
                Some(note) => {
                    if let Err(down) = self.send_note(&note, &mut HashSet::new()).await {
                        self.d.logf(&format!(
                            "phone push: held {kind} {subject} waits for the link: {down}"
                        ));
                        return Wake::Connected(connected);
                    }
                    self.sent(&note);
                }
            }
            self.forget(fact, subject).await;
        }
        Wake::Never
    }

    async fn push(&mut self, ctx: &CancelCtx, event: &Event) -> Result<(), String> {
        let Event { name, subject, .. } = event;
        let mut reached = HashSet::new();
        let mut waited = false;
        loop {
            let connected = self.link.next_connect();
            let Some(note) = self.phone_note(ctx, event).await else {
                if waited {
                    self.d.logf(&format!("phone push: dropped {name} {subject} after waiting for the link: it no longer needs a push"));
                }
                return Ok(());
            };
            if self.holds(name, subject) {
                return self.hold(event, &note).await;
            }
            let Err(down) = self.send_note(&note, &mut reached).await else {
                self.sent(&note);
                self.forget(name, subject).await;
                pausepoint::at(PHONE_PUSH_SENT).await;
                return Ok(());
            };
            let (kind, session) = (&note.wire.kind, &note.wire.session_id);
            let until = note.fresh_until.unwrap_or(SystemTime::UNIX_EPOCH);
            self.d.logf(&format!(
                "phone push: waiting up to {} for the link to send {kind} {session}: {down}",
                self.left(until)
            ));
            if let Waited::Expired = self.await_connect(ctx, connected, until).await? {
                self.d.logf(&format!("phone push: dropped {kind} {session}: the link stayed down past the {} freshness limit: {down}", duration_string(FRESH_FOR)));
                return Ok(());
            }
            waited = true;
        }
    }

    pub async fn hold(&mut self, event: &Event, note: &PhoneNote) -> Result<(), String> {
        let kind = &note.wire.kind;
        let held = HeldPhonePush {
            fact: event.name.clone(),
            subject: event.subject.clone(),
            kind: kind.clone(),
            episode: note.episode.clone(),
            turn_opened_at: note.turn_opened_at,
            state_since: note.state_since,
        };
        let at = self.held_at(&event.name, &event.subject);
        if at.is_some_and(|at| self.held[at] == held) {
            return Ok(());
        }
        let kept = self.d.store.hold_phone_push(held.clone()).await;
        kept.map_err(|err| err.to_string())?;
        match at {
            Some(at) => self.held[at] = held,
            None => self.held.push(held),
        }
        self.d.logf(&format!(
            "phone push: held {kind} {} while you are at the computer",
            event.subject
        ));
        Ok(())
    }

    pub fn held_at(&self, fact: &str, subject: &str) -> Option<usize> {
        let mut held = self.held.iter();
        held.position(|held| held.fact == fact && held.subject == subject)
    }

    pub async fn forget(&mut self, fact: &str, subject: &str) {
        let Some(at) = self.held_at(fact, subject) else {
            return;
        };
        if let Err(err) = self.d.store.forget_held_phone_push(fact, subject).await {
            self.d.logf(&format!(
                "phone push: forgetting held {fact} {subject}: {err}"
            ));
        }
        self.held.remove(at);
    }

    pub fn sent(&mut self, note: &PhoneNote) {
        let session = &note.wire.session_id;
        if !note.episode.is_empty() {
            self.pushed_episode
                .insert(session.clone(), note.episode.clone());
        }
        if !note.agent_turn.is_empty() {
            self.pushed_agent_turn
                .insert(session.clone(), note.agent_turn.clone());
        }
    }

    /// An error means that the link is down. `reached` holds the phones that need nothing more when it is tried again.
    async fn send_note(
        &self,
        note: &PhoneNote,
        reached: &mut HashSet<String>,
    ) -> Result<(), PushError> {
        let d = &self.d;
        let of = &note.wire;
        let (kind, session, profile) = (&of.kind, &of.session_id, &of.profile_id);
        let store = d.store.for_profile(profile);
        let pairings = match store.active_phone_pairings(d.clock.now()).await {
            Ok(pairings) => pairings,
            Err(err) => {
                d.logf(&format!("phone push: reading pairings: {err}"));
                return Ok(());
            }
        };
        let mut bells = Vec::new();
        if !session.is_empty() {
            let live = store.live_session_phone_push_bells(session, d.clock.now());
            bells = live.await.unwrap_or_else(|err| {
                d.logf(&format!(
                    "phone push: reading push bells for {session}: {err}"
                ));
                Vec::new()
            });
        }
        let rule_allows = d.phone_push_rules_allow(profile, session, kind).await;
        let time = unix_millis(d.clock.wall());
        let mut fitted: Option<Fitted> = None;
        for stored in pairings {
            let phone = stored.phone_id.clone();
            if stored.profile_id != *profile || reached.contains(&phone) {
                continue;
            }
            if let Some(reason) = suppressed(&stored, &bells, rule_allows, note) {
                d.logf(&format!(
                    "phone push: suppressed {kind} {session} for phone {phone} reason={reason}"
                ));
                reached.insert(phone);
                continue;
            }
            let pairing = cloudlink_pairing(stored);
            if pairing.push_key.is_none() {
                d.logf(&format!("phone push: {kind} {session} for phone {phone}: phone {phone} has no push key yet; it gets one when it next connects"));
                reached.insert(phone);
                continue;
            }
            let push = match &mut fitted {
                Some(fitted) => fitted,
                none => match self.fitted(note, time).await {
                    Ok(push) => none.insert(push),
                    Err(err) => {
                        d.logf(&format!("phone push: encoding the note: {err}"));
                        return Ok(());
                    }
                },
            };
            let (connected, _) = self.link.push_capabilities();
            if !connected {
                return Err(PushError::LinkDown(None));
            }
            let sent = SentPhonePush {
                id: of.id.clone(),
                profile_id: profile.clone(),
                session_id: session.clone(),
                phone_id: phone.clone(),
                sent_at_ms: time,
                inline_reply: push.inline_reply,
            };
            if let Err(err) = d.store.record_sent_phone_push(sent).await {
                d.logf(&format!(
                    "phone push: recording sent push {} for phone {phone}: {err}",
                    of.id
                ));
            }
            let collapse = collapse_id(profile, &of.id);
            match self.link.push(&pairing, &push.plaintext, &collapse).await {
                Err(down @ PushError::LinkDown(_)) => return Err(down),
                Err(err) => d.logf(&format!("phone push: {kind} {session} for phone {phone}: {err}")),
                Ok(()) => d.logf(&format!(
                    "phone push: sent {kind} {session} to phone {phone} bytes={} truncated={} inline_reply={}",
                    push.plaintext.len(),
                    push.truncated,
                    push.inline_reply
                )),
            }
            reached.insert(phone);
        }
        Ok(())
    }

    async fn fitted(&self, note: &PhoneNote, time: i64) -> Result<Fitted, String> {
        let mut wire = note.wire.clone();
        (wire.v, wire.kind_of_push, wire.time) = (1, "note", time);
        wire.home_id = self.link.status().home_id;
        wire.home_name = self.link.home_name().into();
        if let Ok(profile) = self.d.store.get_profile(&wire.profile_id).await {
            wire.profile_name = profile.name;
        }
        wire.fit(MAX_PUSH_PLAINTEXT_BYTES)
    }

    /// An error means that the link is down.
    async fn send_clear(
        &self,
        id: &str,
        sent: &[SentPhonePush],
        time: i64,
    ) -> Result<(), PushError> {
        let d = &self.d;
        let (connected, silent) = self.link.push_capabilities();
        if !connected {
            return Err(PushError::LinkDown(None));
        }
        if !silent {
            d.logf(&format!("phone push: skipped silent clear {id}: the Cloud Relay does not advertise push_silent"));
            self.forget_sent(sent).await;
            return Ok(());
        }
        let stored = match d
            .store
            .across_profiles("phone push silent clear loads pairings across profiles")
            .phone_pairings()
            .await
        {
            Ok(stored) => stored,
            Err(err) => {
                d.logf(&format!(
                    "phone push: reading pairings for clear {id}: {err}"
                ));
                return Ok(());
            }
        };
        let home_id = self.link.status().home_id;
        for (at, push) in sent.iter().enumerate() {
            let SentPhonePush {
                profile_id,
                phone_id,
                ..
            } = push;
            let mut of = stored.iter();
            let of =
                of.find(|phone| phone.profile_id == *profile_id && phone.phone_id == *phone_id);
            let Some(pairing) = of.filter(|of| of.push_key.is_some() && of.api >= PUSH_CLEAR_API)
            else {
                self.forget_sent(std::slice::from_ref(push)).await;
                continue;
            };
            let clear = Clear {
                v: 1,
                kind: "clear",
                home_id: &home_id,
                profile_id,
                ids: [id],
                time,
            };
            let clear = golang::json(&clear).map_err(|err| PushError::Failed(err.to_string()));
            let collapse = collapse_id(profile_id, &format!("clear:{id}"));
            let pairing = cloudlink_pairing(pairing.clone());
            let told = match &clear {
                Ok(clear) => {
                    self.link
                        .push_silent(&pairing, clear.as_bytes(), &collapse)
                        .await
                }
                Err(err) => Err(err.clone()),
            };
            match told {
                Err(down @ PushError::LinkDown(_)) => return Err(down),
                Err(PushError::SilentUnsupported) => {
                    d.logf(&format!("phone push: skipped silent clear {id}: the Cloud Relay does not advertise push_silent"));
                    self.forget_sent(&sent[at..]).await;
                    return Ok(());
                }
                Err(err) => d.logf(&format!(
                    "phone push: clear {id} for phone {phone_id}: {err}"
                )),
                Ok(()) => d.logf(&format!(
                    "phone push: sent silent clear {id} to phone {phone_id}"
                )),
            }
            self.forget_sent(std::slice::from_ref(push)).await;
        }
        Ok(())
    }

    async fn forget_sent(&self, sent: &[SentPhonePush]) {
        for SentPhonePush {
            id,
            profile_id,
            phone_id,
            ..
        } in sent
        {
            if let Err(err) = self
                .d
                .store
                .delete_sent_phone_push(id, profile_id, phone_id)
                .await
            {
                self.d.logf(&format!(
                    "phone push: deleting sent ledger row {id} for phone {phone_id}: {err}"
                ));
            }
        }
    }
}

impl Wake {
    async fn waited(self, d: &Daemon) {
        match self {
            Wake::Never => std::future::pending().await,
            Wake::At(at) => {
                d.clock.new_timer_at(RELEASE_TIMER, at).fired().await;
            }
            Wake::Connected(connected) => connected.cancelled().await,
            Wake::Recovered => d.recovery_settled().await,
        }
    }
}
