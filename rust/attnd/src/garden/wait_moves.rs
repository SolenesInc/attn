//! Setting a seed's wait, waking its tender and ending the wait.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::command::{
    CODE_CLEAR_WITH_WAIT, CODE_IN_AND_AT, CODE_NEEDS_DEADLINE, CODE_NEEDS_NEXT,
    CODE_WAKE_NOW_WITH_WAIT, Caller, SeedWaitArgs, Then, refuse as refuse_command,
};
use attn_foundation::setting::GARDEN_V2_ENABLED;
use attn_foundation::who::{Actor, Address};
use attn_garden::garden::{
    Moment, Note, Seed, WAIT_END_ANSWER, WAIT_END_CANCELED, WAIT_END_CONDITION, WAIT_END_DEADLINE,
    WAIT_END_MESSAGE, WAIT_END_NEW_TENDER, WAIT_END_NEWS, WAIT_END_SEED_CLOSED, WAIT_END_WAKE_NOW,
    WAIT_WAKE_KEY, Wait, WaitEnd, WaitRequest, closed, parent_of, parse_wait, trim_reason,
};
use attn_garden::inbox::{
    ARTIFACT_COMMENTS, ASK_ANSWER, Item, NOTICE, PEER_MESSAGE, SEED_UPDATE, SURFACE_ANSWERS,
};
use attn_git::prreadiness::Mode;
use attn_protocol::go_values::{
    NOTE_KIND_NOTE, REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND,
    REFUSAL_WRONG_STATE, STATUS_GROWING,
};
use attn_protocol::{SeedWaitEndMessage, SeedWaitEndResultMessage, SeedWaitResult, Session};
use attn_rt::receive::From;
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::{InboxDelivery, PullRequestWatch, SeedWait, SessionPullRequestRecord};
use uuid::Uuid;

use super::commands::Answer;
use super::error::{Error, Result, failure, refuse};
use super::log::{LogEntry, SeedChange};
use super::parties::wait_of;
use super::scope::Scope;
use super::waits::Scrutiny;
use crate::daemon::Daemon;
use crate::pausepoints::{SEED_WAIT_READ, SEED_WAIT_SAVING};

pub const DEADLINE_SOURCE: &str = "seed-wait-deadline";
const DEADLINE_HINT: &str = "wait deadline";
pub const WAKE_NOW_SOURCE: &str = "seed-wait-wake-now";
const WAKE_NOW_HINT: &str = "wake now";
const CONDITION_SOURCE: &str = "seed-wait-condition";
const CONDITION_HINT: &str = "wait condition";
const PULL_REQUEST_WATCH_HINT: &str = "pull request update";
const ASK_DEFAULT_SOURCE: &str = "ask-default";
const ASK_WITHDRAWN_SOURCE: &str = "ask-withdrawn";
/// Go's SupervisorNoticeKindDelegateCheck.
const DELEGATE_CHECK_NOTICE: &str = "delegate_check";
const ATTEMPTS: usize = 3;
const STANDING_ACTION: &str = "set, wake or clear its wait";
pub const SEED_WAIT_VIEW_CHANGED: &str = "seed.wait_view.changed";

/// What `seed wait` asks for a seed that it names by id.
#[derive(Default)]
pub struct WaitAsked {
    pub seed: String,
    pub session: String,
    pub wait: WaitRequest,
    pub pull_request_urls: Vec<String>,
    pub stay: bool,
    pub clear: bool,
    pub wake_now: bool,
}

/// The close of its own session that a wait asks for once it is written.
pub struct CloseSelf {
    pub session: String,
    pub reason: String,
    pub compact: bool,
}

fn item_id(parts: &[&str]) -> String {
    Uuid::new_v5(&Uuid::NAMESPACE_URL, parts.join("\0").as_bytes()).to_string()
}

fn deadline_text(wait: &Wait) -> String {
    golang::rfc3339(wait.deadline.0)
}

fn set_at_text(wait: &Wait) -> String {
    golang::rfc3339_nano(wait.set_at.0)
}

fn wake_now_item_id(seed: &str, wait: &Wait) -> String {
    item_id(&[WAKE_NOW_SOURCE, seed, &set_at_text(wait)])
}

fn deadline_item_id(seed: &str, wait: &Wait) -> String {
    item_id(&[
        DEADLINE_SOURCE,
        seed,
        &set_at_text(wait),
        &deadline_text(wait),
    ])
}

fn wake_now_item(seed: &Seed, wait: &Wait, by: Option<&str>) -> Item {
    Item {
        id: wake_now_item_id(&seed.id, wait),
        to: Address::tender_of(&seed.id[..]),
        kind: NOTICE.into(),
        text: format!(
            "{} woke the wait on seed {} {} now, before its deadline, {}. Its note:\n{}",
            by.filter(|by| !by.is_empty()).unwrap_or("The user"),
            seed.id,
            golang::quote(&seed.title),
            deadline_text(wait),
            wait.note
        ),
        hint: WAKE_NOW_HINT.into(),
        source: WAKE_NOW_SOURCE.into(),
        key: WAIT_WAKE_KEY.into(),
        notice: None,
    }
}

fn deadline_item(seed: &Seed, wait: &Wait, set_by: &str) -> Item {
    let mut text = format!(
        "The wait on seed {} {} reached its deadline, {}",
        seed.id,
        golang::quote(&seed.title),
        deadline_text(wait)
    );
    if !set_by.is_empty() {
        text += &format!(", set by {set_by}");
    }
    text += ".";
    let awaited = wait.seeds_awaited();
    if !awaited.is_empty() {
        text += &format!(" {} did not close before it.", awaited.join(" and "));
    }
    text += &format!(
        " Nothing else ended the wait first. Its note:\n{}",
        wait.note
    );
    Item {
        id: deadline_item_id(&seed.id, wait),
        to: Address::tender_of(&seed.id[..]),
        kind: NOTICE.into(),
        text,
        hint: DEADLINE_HINT.into(),
        source: DEADLINE_SOURCE.into(),
        key: WAIT_WAKE_KEY.into(),
        notice: None,
    }
}

fn awaited_seeds_clause(wait: &Wait) -> String {
    match wait.seeds_awaited() {
        awaited if awaited.is_empty() => String::new(),
        awaited => format!(", or until {} closes", awaited.join(" or ")),
    }
}

impl Daemon {
    /// The seed's wait while it holds.
    pub async fn open_wait_of(&self, seed: &Seed) -> Result<Option<SeedWait>> {
        let row = self.store.seed_wait(&seed.id).await?;
        Ok(row.filter(|row| wait_of(seed, row).is_some()))
    }

    pub async fn seed_wait(
        self: &Arc<Self>,
        asked: WaitAsked,
        setter: Option<&Actor>,
    ) -> Result<(SeedWaitResult, Option<CloseSelf>)> {
        let id = asked.seed.trim();
        if asked.clear {
            return Ok((self.write_seed_wait(id, None, setter, &[]).await?, None));
        }
        if asked.wake_now {
            return Ok((self.wake_seed_wait_now(id, setter).await?, None));
        }
        let (seed, _) = self.read_seed(id).await?;
        let mut request = asked.wait;
        for target in &mut request.seed_closes {
            *target = self.resolve_seed_ref(target, &seed.profile_id).await?;
            self.require_seed_in_profile(target, &seed.profile_id, false)
                .await?;
        }
        let caller = self.store.session(asked.session.trim()).await;
        let caller = caller.filter(|caller| caller.profile_id == seed.profile_id);
        let watched = self
            .wait_pull_requests(caller.as_ref(), &asked.pull_request_urls)
            .await?;
        let watched_ids = watched.iter().map(|record| record.pr_id.clone());
        request.pull_requests.extend(watched_ids);
        let wait = parse_wait(id, &request, setter.cloned(), self.clock.now())?;
        for awaited in wait.seeds_awaited() {
            let (target, _) = self.read_seed(awaited).await?;
            if closed(&target.status) {
                return refuse(
                    REFUSAL_WRONG_STATE,
                    format!(
                        "{id} is already {}, so --seed-closes {id} would never end the wait",
                        target.status,
                        id = target.id
                    ),
                );
            }
        }
        if seed.tender.is_none() {
            return refuse(
                REFUSAL_WRONG_STATE,
                format!(
                    "nobody tends {id}, so nobody could wake when its wait ends; tend it first: {{attn seed tend {id}}}",
                    id = seed.id
                ),
            );
        }
        let closing = match &caller {
            Some(caller) if !asked.stay && self.may_close_to_wait(&seed, caller).await => {
                self.check_closing_to_wait(caller, &seed, &wait, &watched)
                    .await?;
                Some(caller)
            }
            _ => None,
        };
        self.refuse_wait_that_cannot_wake(&seed, closing).await?;
        let written = self.write_seed_wait(id, Some(&wait), setter, &watched);
        let written = written.await?;
        let Some(caller) = closing else {
            return Ok((written, None));
        };
        let reason = trim_reason(&format!(
            "Waiting on {} until {}: {}",
            seed.id,
            deadline_text(&wait),
            wait.note
        ));
        let close = CloseSelf {
            session: caller.id.to_string(),
            reason,
            compact: self.can_compact(&caller.id).await,
        };
        Ok((written, Some(close)))
    }

    async fn may_close_to_wait(&self, seed: &Seed, caller: &Session) -> bool {
        seed.tender == Some(self.party_of_session(&caller.id).await)
            && self.session_close_error(&caller.id).await.is_ok()
    }

    async fn check_closing_to_wait(
        &self,
        caller: &Session,
        seed: &Seed,
        wait: &Wait,
        watched: &[SessionPullRequestRecord],
    ) -> Result<()> {
        self.refuse_unread_wakes(caller, Some((&seed.id, wait, watched)))
            .await?;
        self.refuse_closing_wait_with_held_asks(&caller.id, &seed.id)
            .await?;
        if self.is_on(&GARDEN_V2_ENABLED) {
            self.refuse_growing_seeds_self_close(caller, &seed.id)
                .await?;
        }
        Ok(())
    }

    async fn refuse_wait_that_cannot_wake(
        self: &Arc<Self>,
        seed: &Seed,
        closing: Option<&Session>,
    ) -> Result<()> {
        let parties = self.parties_now().await;
        let closing = closing.map(|session| session.id.as_str());
        let risk = self.tender_wake_risk(seed, &parties, closing, Scrutiny::VerifyReturn);
        let Some(reason) = risk.await else {
            return Ok(());
        };
        refuse(
            REFUSAL_WRONG_STATE,
            format!(
                "attn could not wake the tender of {id} when this wait ends: {reason}. Fix that first, or hand the seed to an agent that can wake: {{attn delegate --seed {id} --handover -m \"<what comes next>\"}}",
                id = seed.id
            ),
        )
    }

    async fn wait_pull_requests(
        &self,
        caller: Option<&Session>,
        urls: &[String],
    ) -> Result<Vec<SessionPullRequestRecord>> {
        if urls.is_empty() {
            return Ok(Vec::new());
        }
        let Some(caller) = caller else {
            return refuse(
                REFUSAL_INVALID_INPUT,
                "--pr watches the pull request from the session that sets the wait; run it inside an attn session",
            );
        };
        let mut records = Vec::with_capacity(urls.len());
        for url in urls {
            let record = self.session_pull_request_identity(&caller.id, &caller.id, url);
            match record.await {
                Ok(record) => records.push(record),
                Err(err) => {
                    return refuse(REFUSAL_INVALID_INPUT, format!("--pr {url}: {err}"));
                }
            }
        }
        Ok(records)
    }

    /// Sets the wait, or ends the one that is there without waking anybody.
    async fn write_seed_wait(
        self: &Arc<Self>,
        id: &str,
        wait: Option<&Wait>,
        setter: Option<&Actor>,
        watched: &[SessionPullRequestRecord],
    ) -> Result<SeedWaitResult> {
        if wait.is_some() {
            pausepoint::at(SEED_WAIT_SAVING).await;
        }
        for _ in 0..ATTEMPTS {
            let (seed, stamp) = self.read_seed(id).await?;
            let current = self.open_wait_of(&seed).await?;
            if wait.is_none() && current.is_none() {
                return Ok(SeedWaitResult {
                    seed: self.seed_wire(&seed, stamp).await,
                    ..SeedWaitResult::default()
                });
            }
            if wait.is_some() && seed.status != STATUS_GROWING {
                return refuse(
                    REFUSAL_WRONG_STATE,
                    format!(
                        "{} is {}; only a growing seed waits, because a wait keeps its tender's claim",
                        seed.id, seed.status
                    ),
                );
            }
            self.check_seed_standing(&seed, setter, STANDING_ACTION)
                .await?;
            let cause = match setter {
                Some(setter) => self.session_of_actor(setter).await.unwrap_or_default(),
                None => Default::default(),
            };
            let (body, end) = match wait {
                Some(wait) => (
                    format!(
                        "Waiting until {}{}. The tender wakes then, or sooner on a message to the seed, an answer to an ask about it, an update from a pull request watch addressed to it, or news about the seed or a direct child, with this note:\n{}",
                        deadline_text(wait),
                        awaited_seeds_clause(wait),
                        wait.note
                    ),
                    None,
                ),
                None => {
                    let by = self.parties_now().await.actor(setter).name;
                    let end = WaitEnd {
                        at: Moment(self.clock.now()),
                        cause: WAIT_END_CANCELED.into(),
                        detail: format!("cleared by {by}"),
                        woke: None,
                    };
                    (
                        "Ended the wait without waking anyone.".to_string(),
                        Some(end),
                    )
                }
            };
            let change = SeedChange {
                author: setter.cloned(),
                cause: cause.clone(),
                wait: wait.cloned(),
                end,
                entries: vec![LogEntry {
                    note: Note {
                        seed: seed.id.clone(),
                        kind: NOTE_KIND_NOTE.into(),
                        body,
                        author: setter.cloned(),
                        ..Note::default()
                    },
                    attention_requested: false,
                    cause,
                }],
                ..SeedChange::default()
            };
            let roles = self.lock_garden_roles().await;
            let written = self.write_seed_change(&seed, stamp.rev, &change).await;
            drop(roles);
            let written = match written {
                Err(err) if err.is_conflict() => continue,
                written => written?,
            };
            for record in watched {
                let watching = self.watch_pull_request_for_seed(record, &seed.id).await;
                watching.map_err(|err| {
                    format!(
                        "{} waits, but its pull request {} is not watched for it: {err}",
                        seed.id, record.url
                    )
                })?;
            }
            self.unblock_tender_resume(&seed.id).await;
            if let Some(wait) = wait {
                self.post_awaited_seeds_already_closed(wait).await;
            }
            return Ok(SeedWaitResult {
                seed: self.seed_wire(&seed, written.stamp).await,
                changed: true,
                close: None,
            });
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{id} was rewritten under all {ATTEMPTS} attempts to save its wait; read it again with `{{attn seed show {id}}}`"
            ),
        )
    }

    async fn watch_pull_request_for_seed(
        &self,
        record: &SessionPullRequestRecord,
        seed: &str,
    ) -> Result<()> {
        let mail = Address::tender_of(seed);
        let Some(held) = self.held_pull_request_watch(record).await else {
            let watch = self.store.pull_request_watch(mail, &record.pr_id).await;
            return match watch {
                Some(_) => Ok(()),
                None => {
                    let watching = self.watch_session_pull_request(record, seed, &Mode::Green, "");
                    Ok(watching.await?)
                }
            };
        };
        let (from, to) = (held.to.clone(), mail.clone());
        let moving = self.store.move_pull_request_watch(from, to, &record.pr_id);
        if !moving.await? {
            return Ok(());
        }
        self.kick_inbox(&held.to);
        self.kick_inbox(&mail);
        self.publish_membership_changed(&record.pr_id, &record.session_id)
            .await;
        self.publish_wait_view_changed(&mail).await;
        Ok(())
    }

    /// The watch that the session of a pull request already holds under one of its own addresses.
    async fn held_pull_request_watch(
        &self,
        record: &SessionPullRequestRecord,
    ) -> Option<PullRequestWatch> {
        for address in self.inbox_role_addresses(&record.session_id).await {
            let watch = self.store.pull_request_watch(address, &record.pr_id).await;
            if watch.is_some() {
                return watch;
            }
        }
        None
    }

    async fn end_seed_wait(&self, id: &str, set_at: Moment, end: WaitEnd) {
        let failed = |err: &dyn std::fmt::Display| {
            self.logf(&format!("seed wait: end the wait of {id}: {err}"));
        };
        for _ in 0..ATTEMPTS {
            let (seed, stamp) = match self.read_seed(id).await {
                Ok(read) => read,
                Err(err) if err.is_undeclared() => return failed(&err),
                Err(_) => return,
            };
            let row = self.store.seed_wait(id).await.ok().flatten();
            if !row.is_some_and(|row| row.open() && row.wait.set_at == set_at) {
                return;
            }
            let change = SeedChange {
                author: Some(Actor::ATTN),
                end: Some(end.clone()),
                ..SeedChange::default()
            };
            let roles = self.lock_garden_roles().await;
            let written = self.write_seed_change(&seed, stamp.rev, &change).await;
            drop(roles);
            match written {
                Err(err) if err.is_conflict() => {}
                Err(err) => return failed(&err),
                Ok(_) => return,
            }
        }
    }

    /// Ends the waits that somebody's reading of these items answered.
    pub async fn end_waits_on_read(&self, read: impl IntoIterator<Item = &Item>) {
        let mut ended = HashSet::new();
        for item in read {
            let Some(id) = item.to.as_tender_of().filter(|id| !ended.contains(*id)) else {
                continue;
            };
            let Ok((seed, _)) = self.read_seed(id).await else {
                continue;
            };
            let Ok(Some(row)) = self.open_wait_of(&seed).await else {
                continue;
            };
            let end = match self.wait_end_of(&seed, &row.wait, item).await {
                Ok(Some(end)) => end,
                Ok(None) => continue,
                Err(err) => {
                    self.logf(&format!(
                        "seed wait: read what {id}'s mail means for its wait: {err}"
                    ));
                    continue;
                }
            };
            ended.insert(id.to_string());
            let end = WaitEnd {
                woke: seed.tender.clone(),
                ..end
            };
            self.end_seed_wait(id, row.wait.set_at, end).await;
        }
    }

    pub async fn end_waits_on_read_deliveries(&self, read: &[InboxDelivery]) {
        let read: Vec<&Item> = read.iter().map(|delivery| &delivery.item.item).collect();
        self.end_waits_on_read(read).await;
    }

    pub async fn end_waits_on_read_items(&self, ids: Vec<String>) {
        match self.store.inbox_items_by_id(ids).await {
            Ok(items) => self.end_waits_on_read(&items).await,
            Err(err) => self.logf(&format!("seed wait: read the items a ring typed: {err}")),
        }
    }

    /// How an item ends the wait once its tender reads it, or None for an item that does not.
    pub async fn wait_end_of(
        &self,
        seed: &Seed,
        wait: &Wait,
        item: &Item,
    ) -> Result<Option<WaitEnd>> {
        let notice = item.kind == NOTICE;
        let notice_kind = item.notice.as_ref().map(|notice| &notice.kind[..]);
        let source = &item.source[..];
        let (cause, detail) = match &item.kind[..] {
            _ if notice && source == DEADLINE_SOURCE => {
                if item.id != deadline_item_id(&seed.id, wait) {
                    return Ok(None);
                }
                (WAIT_END_DEADLINE, String::new())
            }
            _ if notice && source == WAKE_NOW_SOURCE => {
                if item.id != wake_now_item_id(&seed.id, wait) {
                    return Ok(None);
                }
                (WAIT_END_WAKE_NOW, String::new())
            }
            _ if notice && item.hint == CONDITION_HINT => {
                if !wait.seeds_awaited().contains(&source) {
                    return Ok(None);
                }
                (WAIT_END_CONDITION, format!("{source} closed"))
            }
            _ if notice && item.hint == PULL_REQUEST_WATCH_HINT => {
                (WAIT_END_CONDITION, "a pull request watch update".into())
            }
            PEER_MESSAGE => (WAIT_END_MESSAGE, String::new()),
            ASK_ANSWER => (WAIT_END_ANSWER, format!("the answer to {source}")),
            _ if notice && source == ASK_DEFAULT_SOURCE => {
                (WAIT_END_ANSWER, "the default of an ask".into())
            }
            _ if notice && source == ASK_WITHDRAWN_SOURCE => {
                (WAIT_END_ANSWER, format!("ask {} withdrawn", item.key))
            }
            SURFACE_ANSWERS => (WAIT_END_ANSWER, format!("the answers to {source}")),
            ARTIFACT_COMMENTS => (WAIT_END_ANSWER, format!("the comments on {source}")),
            _ if notice && notice_kind == Some(DELEGATE_CHECK_NOTICE) => (
                WAIT_END_MESSAGE,
                "the supervisor's check on a delegate".into(),
            ),
            SEED_UPDATE => {
                if !self.is_seed_or_child(&seed.id, source).await? {
                    return Ok(None);
                }
                let detail = format!("{source} {}", item.hint);
                (WAIT_END_NEWS, detail.trim().into())
            }
            _ => return Ok(None),
        };
        Ok(Some(WaitEnd {
            at: Moment(self.clock.now()),
            cause: cause.into(),
            detail,
            woke: None,
        }))
    }

    async fn is_seed_or_child(&self, id: &str, about: &str) -> Result<bool> {
        if about == id {
            return Ok(true);
        }
        match self.read_seed(about).await {
            Ok((child, _)) => Ok(parent_of(&child) == Some(id)),
            Err(Error::Refused(refused)) if refused.refusal() == REFUSAL_NOT_FOUND => Ok(false),
            Err(err) => Err(err),
        }
    }

    /// Refuses to close a session while mail that it has not read would end one of its waits, with the wait that it
    /// is about to set.
    pub async fn refuse_unread_wakes(
        &self,
        session: &Session,
        next: Option<(&str, &Wait, &[SessionPullRequestRecord])>,
    ) -> Result<()> {
        let tender = self.party_of_session(&session.id).await;
        let waiting = self
            .store
            .open_waits_tended_by(&session.profile_id, &tender);
        let waiting = waiting.await?;
        let next_seed = next.map(|(seed, ..)| seed);
        let others = waiting.iter().filter(|id| Some(&id[..]) != next_seed);
        for id in next_seed.into_iter().chain(others.map(|id| &id[..])) {
            let of_next = next.filter(|(seed, ..)| *seed == id);
            let (wait, watched) = match of_next {
                Some((_, wait, watched)) => (Some(wait), watched),
                None => (None, &[][..]),
            };
            let unread = self.unread_wakes(id, wait, watched).await?;
            if unread > 0 {
                return refuse(
                    REFUSAL_WRONG_STATE,
                    format!(
                        "{id} has {unread} unread item(s) in its mailbox that would end its wait at once, and a session never closes on mail it has not read; read them with `{{attn agent inbox}}`, then wait"
                    ),
                );
            }
        }
        Ok(())
    }

    /// How many unread items would end the seed's next wait, or the one that it has.
    async fn unread_wakes(
        &self,
        id: &str,
        next: Option<&Wait>,
        watched: &[SessionPullRequestRecord],
    ) -> Result<usize> {
        let (seed, _) = self.read_seed(id).await?;
        let wait = match next {
            Some(wait) => wait.clone(),
            None => match self.open_wait_of(&seed).await? {
                Some(row) => row.wait,
                None => return Ok(0),
            },
        };
        let mail = Address::tender_of(id);
        let mut unread = 0;
        for delivery in self
            .store
            .unread_inbox_deliveries(vec![mail.clone()])
            .await?
        {
            let end = self.wait_end_of(&seed, &wait, &delivery.item.item).await?;
            unread += usize::from(end.is_some());
        }
        let mut moving: HashMap<String, (Address, HashSet<&str>)> = HashMap::new();
        for record in watched {
            let held = self.held_pull_request_watch(record).await;
            if let Some(held) = held.filter(|held| held.to != mail) {
                let entry = moving.entry(held.to.to_string());
                let (_, ids) = entry.or_insert_with(|| (held.to, HashSet::new()));
                ids.insert(&record.pr_id);
            }
        }
        for (from, ids) in moving.into_values() {
            for delivery in self.store.unread_inbox_deliveries(vec![from]).await? {
                let item = &delivery.item.item;
                if item.kind == NOTICE && ids.contains(&item.source[..]) {
                    let end = self.wait_end_of(&seed, &wait, item).await?;
                    unread += usize::from(end.is_some());
                }
            }
        }
        Ok(unread)
    }

    /// Tells the tender of each wait that is past its deadline.
    pub async fn post_due_seed_wait_deadlines(&self, now: SystemTime) {
        if self.is_recovering() {
            return;
        }
        let Some(_held) = self.life.hold("postDueSeedWaitDeadlines") else {
            return;
        };
        let due = match self.store.due_seed_waits(now).await {
            Ok(due) => due,
            Err(err) => {
                return self.logf(&format!(
                    "seed waits: list the waits past their deadline: {err}"
                ));
            }
        };
        for id in due {
            if let Err(err) = self.post_seed_wait_deadline(&id).await {
                self.logf(&format!("seed waits: post the deadline of {id}: {err}"));
            }
        }
    }

    async fn post_seed_wait_deadline(&self, id: &str) -> Result<()> {
        let (seed, _) = self.read_seed(id).await?;
        let Some(row) = self.store.seed_wait(id).await?.filter(SeedWait::open) else {
            return Ok(());
        };
        pausepoint::at(SEED_WAIT_READ).await;
        let wait = &row.wait;
        if wait_of(&seed, &row).is_none() {
            let cause = match seed.status == STATUS_GROWING {
                true => WAIT_END_NEW_TENDER,
                false => WAIT_END_SEED_CLOSED,
            };
            let end = WaitEnd {
                at: Moment(self.clock.now()),
                cause: cause.into(),
                ..WaitEnd::default()
            };
            self.end_seed_wait(id, wait.set_at, end).await;
            return Ok(());
        }
        let parties = self.parties_now().await;
        let item = deadline_item(&seed, wait, &parties.actor(wait.set_by.as_ref()).name);
        let woken = wake_now_item_id(&seed.id, wait);
        let posting = self.post_wait_wake(id, wait.set_at, item, false, &woken);
        posting.await.map(|_| ())
    }

    pub async fn wake_seed_wait_now(
        self: &Arc<Self>,
        id: &str,
        setter: Option<&Actor>,
    ) -> Result<SeedWaitResult> {
        let (seed, stamp) = self.read_seed(id).await?;
        self.check_seed_standing(&seed, setter, STANDING_ACTION)
            .await?;
        let Some(row) = self.open_wait_of(&seed).await? else {
            return refuse(REFUSAL_WRONG_STATE, format!("{} no longer waits", seed.id));
        };
        let by = match setter.filter(|setter| setter.party().is_some()) {
            Some(setter) => Some(self.parties_now().await.actor(Some(setter)).name),
            None => None,
        };
        self.unblock_tender_resume(&seed.id).await;
        let item = wake_now_item(&seed, &row.wait, by.as_deref());
        let posted = self
            .post_wait_wake(&seed.id, row.wait.set_at, item, true, "")
            .await?;
        let (seed, stamp) = match self.read_seed(&seed.id).await {
            Ok(updated) => updated,
            Err(_) => (seed, stamp),
        };
        Ok(SeedWaitResult {
            seed: self.seed_wire(&seed, stamp).await,
            changed: posted,
            close: None,
        })
    }

    async fn post_wait_wake(
        &self,
        seed: &str,
        set_at: Moment,
        item: Item,
        replace: bool,
        existing_wake: &str,
    ) -> Result<bool> {
        let before_save = self.clock.now();
        let (to, id) = (item.to.clone(), item.id.clone());
        let at = self.clock.wall();
        let posting = self
            .store
            .post_wait_wake(item, seed, set_at.0, at, replace, existing_wake);
        let posted = posting.await?;
        if posted {
            self.deliver_saved_inbox(&to, &id, before_save).await;
        }
        Ok(posted)
    }

    /// Tells the open waits of the seeds that closed while the daemon could not tell them.
    pub async fn settle_seed_waits(&self) {
        let waits = match self.store.seed_waits(self.clock.now()).await {
            Ok(waits) => waits,
            Err(err) => {
                return self.logf(&format!("seed waits: list the open waits: {err}"));
            }
        };
        for row in waits.values().filter(|row| row.open()) {
            self.post_awaited_seeds_already_closed(&row.wait).await;
        }
    }

    async fn post_awaited_seeds_already_closed(&self, wait: &Wait) {
        for awaited in wait.seeds_awaited() {
            match self.read_seed(awaited).await {
                Ok((seed, _)) => self.post_awaited_seed_closed(&seed).await,
                Err(err) => self.logf(&format!("seed waits: look whether {awaited} closed: {err}")),
            }
        }
    }

    /// Tells the waits that name a seed that it closed.
    pub async fn post_awaited_seed_closed(&self, seed: &Seed) {
        if !closed(&seed.status) {
            return;
        }
        let waiting = match self.store.waits_naming(&seed.id).await {
            Ok(waiting) => waiting,
            Err(err) => {
                return self.logf(&format!(
                    "seed waits: list the waits on {} closing: {err}",
                    seed.id
                ));
            }
        };
        for id in waiting {
            let row = self.store.seed_wait(&id).await.ok().flatten();
            let Some(row) = row.filter(SeedWait::open) else {
                continue;
            };
            let mut text = format!(
                "{} {} was {}, which the wait on seed {id} waited for.",
                seed.id,
                golang::quote(&seed.title),
                seed.status
            );
            let reason = seed.reason.trim();
            if !reason.is_empty() {
                text += &format!(" Its reason: {reason}");
            }
            let to = Address::tender_of(&id[..]);
            let item = Item {
                id: item_id(&[CONDITION_SOURCE, &id, &set_at_text(&row.wait), &seed.id]),
                to: to.clone(),
                kind: NOTICE.into(),
                text,
                hint: CONDITION_HINT.into(),
                source: seed.id.clone(),
                key: String::new(),
                notice: None,
            };
            match self.store.put_inbox(item, self.clock.wall()).await {
                Ok(_) => self.kick_inbox(&to),
                Err(err) => self.logf(&format!(
                    "seed waits: tell {id} that {} closed: {err}",
                    seed.id
                )),
            }
        }
    }

    pub async fn publish_wait_view_changed(&self, of: &Address) {
        if let Some(seed) = of.as_tender_of() {
            #[expect(
                clippy::disallowed_methods,
                reason = "the view is derived, and what it is derived from told its own facts"
            )]
            self.publish_fact(SEED_WAIT_VIEW_CHANGED, seed).await;
        }
    }

    /// Sends the garden again when something changed that a wait's wake check looks at.
    pub async fn project_wake_checks(self: &Arc<Self>) {
        match self.store.any_open_seed_wait().await {
            Ok(true) => self.project_garden_seeds().await,
            Ok(false) => {}
            Err(err) => self.logf(&format!(
                "seed wait: look for open waits to refresh their wake checks: {err}"
            )),
        }
    }

    pub async fn project_wait_view_changed(self: &Arc<Self>, id: &str) {
        match self.store.seed_wait(id).await {
            Ok(row) if row.as_ref().is_some_and(SeedWait::open) => {
                self.project_garden_seeds().await;
            }
            Ok(_) => {}
            Err(err) => self.logf(&format!(
                "seed wait: read the wait of {id} to refresh the garden: {err}"
            )),
        }
    }

    pub async fn seed_wait_end_from_app(self: Arc<Self>, from: From<Self>, m: SeedWaitEndMessage) {
        let Some(m) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let user = Some(&Actor::USER);
        let ended = match &m.action[..] {
            "wake_now" => self.wake_seed_wait_now(&m.seed_id, user).await,
            "cancel" => self.write_seed_wait(&m.seed_id, None, user, &[]).await,
            action => refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "{} is not a way to end a wait; wake_now or cancel",
                    golang::quote(action)
                ),
            ),
        };
        let error = ended.as_ref().err().map(Error::to_string);
        let reply = SeedWaitEndResultMessage {
            event: "seed_wait_end_result".into(),
            request_id: m.request_id,
            success: error.is_none(),
            seed: ended.ok().map(|ended| ended.seed),
            error,
        };
        self.send_to_client(&from.client, &reply);
    }

    pub async fn seed_wait_command(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: SeedWaitArgs,
    ) -> Answer {
        let note = args.next.trim();
        let (clear, wake_now) = (args.clear, args.wake_now);
        let (within, at) = (!args.in_.is_empty(), !args.at.is_empty());
        let conditions = !args.seed_closes.is_empty() || !args.pull_requests.is_empty();
        let waits = !note.is_empty() || args.stay || within || at || conditions;
        let refused = if clear && (wake_now || waits) {
            Some((
                CODE_CLEAR_WITH_WAIT,
                "{clear} takes no {wake_now}, note, deadline, condition or {stay}",
            ))
        } else if wake_now && waits {
            Some((
                CODE_WAKE_NOW_WITH_WAIT,
                "{wake_now} takes no note, deadline, condition or {stay}",
            ))
        } else if within && at {
            Some((CODE_IN_AND_AT, "pass {in} or {at}, not both"))
        } else if !clear && !wake_now && !within && !at {
            Some((
                CODE_NEEDS_DEADLINE,
                "every wait has a deadline: pass {in} or {at}",
            ))
        } else if !clear && !wake_now && note.is_empty() {
            Some((CODE_NEEDS_NEXT, "{next} says what to do when the wait ends"))
        } else {
            None
        };
        if let Some((code, text)) = refused {
            return Err(refuse_command(code, text).into());
        }
        let asked = Scope {
            seed: args.seed.clone(),
            ..Scope::default()
        };
        let scope = self.command_scope(&caller, asked).await?;
        let asked = WaitAsked {
            seed: scope.seed,
            session: scope.session,
            wait: WaitRequest {
                note: note.into(),
                at: args.at,
                within: args.in_,
                seed_closes: args.seed_closes,
                pull_requests: Vec::new(),
            },
            pull_request_urls: args.pull_requests,
            stay: args.stay,
            clear,
            wake_now,
        };
        let setter = self.session_or_owner(&caller.session).await;
        let waiting = self.seed_wait(asked, setter.as_ref()).await;
        let (mut result, close) = waiting.map_err(failure("wait"))?;
        let Some(close) = close else {
            return Then::answer(&result);
        };
        let (closed, finish) = match self.begin_agent_close(close).await {
            Ok(closing) => closing,
            Err(refused) => {
                let id = &result.seed.id;
                let text = format!("{id} waits, but the session did not close: {refused}");
                return Err(text.into());
            }
        };
        let compacts = closed.pending_compact.unwrap_or_default();
        result.close = Some(closed);
        Ok(Then {
            after: finish.filter(|_| !compacts),
            ..Then::answer(&result)?
        })
    }
}
