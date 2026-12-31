use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::sync::Arc;

use attn_asks::automation;
use attn_foundation::command::{CommandError, HandlerError, RefusalCode};
use attn_foundation::protocol::RefusedError;
use attn_foundation::who::{Address, MemberKey, Party};
use attn_garden::garden::{Seed, closed};
use attn_git::prreadiness::{
    Mode, REASON_CLOSED, REASON_MERGED, STATE_CLOSED, STATE_MERGED, validate_config,
};
use attn_protocol::{
    PullRequestCreatedMessage, PullRequestLinkKind, PullRequestLinkMessage, PullRequestLinkResult,
    PullRequestWatchMode, Session, SessionID, SessionPullRequest,
};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::golang::quote;
use attn_rt::receive::{Denied, Recovery, SocketCaller, within_profile};
use attn_store::pull_request_refresh::{CLOSED, MERGED, OPEN};
use attn_store::{PullRequestWatch, SessionPullRequestRecord, StoreError};
use serde::Serialize;
use serde_json::Value;

use crate::outcome;
use crate::prelude::*;
use attnd_base::repositories::session_pull_requests::SESSION_PULL_REQUEST_CHANGED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub type WatchesByPr = BTreeMap<String, Vec<PullRequestWatch>>;

pub fn register(f: &mut Features) {
    f.commands.socket(
        Daemon::pull_request_created,
        within_profile(|d: &Daemon, profile, m: &PullRequestCreatedMessage| {
            Box::pin(async move {
                let terminal = m
                    .terminal_id
                    .as_ref()
                    .map_or("", attn_protocol::TerminalID::as_str);
                let session = d.require_session_in_profile(profile, m.id.as_str()).await;
                let both = match session {
                    Ok(()) => d.require_terminal_in_profile(profile, terminal).await,
                    refused => refused,
                };
                both.map_err(|_| Denied {
                    reason: format!("unknown session {}", m.id.as_str().trim()),
                    refusal: None,
                })
            })
        }),
        Recovery::Served,
    );
}

fn addresses_of(session: &Session) -> Vec<Address> {
    let member = session.crew_member.as_deref().unwrap_or_default();
    let member = MemberKey::parse(member).map(|key| Party::member(key).address());
    let own = Address::session(session.id.as_str().to_owned());
    std::iter::once(own).chain(member.ok()).collect()
}

pub fn watches_by_pr(watches: Vec<PullRequestWatch>) -> WatchesByPr {
    let mut by_pr = WatchesByPr::new();
    for watch in watches {
        by_pr.entry(watch.pr_id.clone()).or_default().push(watch);
    }
    by_pr
}

/// The record of the pull request that a URL names, for a session that the caller may see.
pub fn record_of_url(session: &SessionID, url: &str) -> Result<SessionPullRequestRecord, String> {
    let url = url.trim();
    let (of, number) = automation::parse_pull_request_url(url)
        .map_err(|err| format!("pull request url {}: {err}", quote(url)))?;
    let repository = format!("{}/{}/{}", of.host, of.owner, of.name);
    Ok(SessionPullRequestRecord {
        session_id: session.clone(),
        pr_id: format!("{}:{}/{}#{number}", of.host, of.owner, of.name),
        repository,
        number,
        url: url.to_string(),
        ..SessionPullRequestRecord::default()
    })
}

/// The pull requests of a session: its own, and those that one of its addresses watches from any session.
pub fn records_of_session(
    session: &SessionID,
    addresses: &[Address],
    by_session: &HashMap<SessionID, Vec<SessionPullRequestRecord>>,
    by_pr: &WatchesByPr,
) -> Vec<SessionPullRequestRecord> {
    let mut records = by_session.get(session).cloned().unwrap_or_default();
    let watched = by_pr
        .values()
        .flatten()
        .filter(|watch| addresses.contains(&watch.to));
    for watch in watched {
        let held = by_session.get(&watch.session_id).into_iter().flatten();
        for rec in held.filter(|rec| rec.pr_id == watch.pr_id) {
            let rec = SessionPullRequestRecord {
                session_id: session.clone(),
                ..rec.clone()
            };
            match records.iter_mut().find(|own| own.pr_id == rec.pr_id) {
                Some(own) => *own = rec,
                None => records.push(rec),
            }
        }
    }
    records
}

/// What a client is shown of the records, with the watches of the addresses.
pub fn wire_pull_requests(
    records: &[SessionPullRequestRecord],
    addresses: &[Address],
    by_pr: &WatchesByPr,
) -> Vec<SessionPullRequest> {
    let wire = |rec: &SessionPullRequestRecord| {
        let status = &rec.status;
        let mut entry = SessionPullRequest {
            repository: rec.repository.clone(),
            number: rec.number,
            url: rec.url.clone(),
            created_at: rec.created_at.clone(),
            state: shown_state(rec).to_string(),
            title: field(&status.title),
            ci_status: Some(status.ci_status.clone()).filter(|text| !text.is_empty()),
            review_status: Some(status.review_status.clone()).filter(|text| !text.is_empty()),
            mergeable_state: field(&status.mergeable_state),
            status_fetched_at: field(&rec.status_fetched_at),
            ..SessionPullRequest::default()
        };
        let watches = by_pr.get(&rec.pr_id).into_iter().flatten();
        for watch in watches.filter(|watch| addresses.contains(&watch.to)) {
            show_watch(&mut entry, watch);
        }
        if entry.watching.is_none() {
            show_ended(&mut entry, &status.state);
        }
        entry
    };
    records.iter().map(wire).collect()
}

fn show_watch(entry: &mut SessionPullRequest, watch: &PullRequestWatch) {
    let (health, error) = watch.health();
    entry.watching = Some(true);
    entry.watch_mode = Some(PullRequestWatchMode::from_wire(watch.mode.as_str()));
    entry.watch_reviewer = field(&watch.reviewer);
    entry.readiness_state = field(&watch.readiness_state);
    entry.readiness_reason = field(&watch.readiness_reason);
    entry.settling_until = field(&watch.settling_until);
    entry.watch_health = field(health);
    entry.watch_error = field(&error);
    entry.watch_last_checked_at = field(&watch.last_checked_at);
}

fn show_ended(entry: &mut SessionPullRequest, state: &str) {
    let (state, reason) = match state {
        MERGED => (STATE_MERGED, REASON_MERGED),
        CLOSED => (STATE_CLOSED, REASON_CLOSED),
        _ => return,
    };
    entry.readiness_state = Some(state.to_string());
    entry.readiness_reason = Some(reason.to_string());
}

fn shown_state(rec: &SessionPullRequestRecord) -> &str {
    if rec.status.draft && rec.status.state == OPEN {
        return "draft";
    }
    &rec.status.state
}

fn field(value: &str) -> Option<String> {
    (!value.trim().is_empty()).then(|| value.to_string())
}

#[derive(Default, Serialize)]
struct ChangedPullRequest<'a> {
    pr_id: &'a str,
}

fn changed_fact(session: &str, pr_id: &str) -> Event {
    let changed = ChangedPullRequest { pr_id };
    Event::with_payload(SESSION_PULL_REQUEST_CHANGED, session, &changed)
}

fn failed(doing: String) -> impl FnOnce(StoreError) -> HandlerError {
    move |err| err.context(doing).into()
}

fn store_failed(doing: String) -> impl FnOnce(StoreError) -> CommandError {
    move |err| CommandError::internal("", err.context(doing))
}

#[methods]
impl Daemon {
    /// The pull requests of a session, or those that a seed watches.
    pub async fn list_pull_requests(
        &self,
        caller: &SessionID,
        session: &SessionID,
        seed: &str,
    ) -> Result<Vec<SessionPullRequest>, CommandError> {
        if !self
            .session_known_to(caller.as_str(), session.as_str())
            .await
        {
            return Err(CommandError::internal(
                "",
                io::Error::other(format!("unknown session {session}")),
            ));
        }
        if seed.is_empty() {
            let addresses = self.inbox_role_addresses(session.as_str()).await;
            return Ok(self.session_pull_requests_to(session, &addresses).await);
        }
        let seed = self
            .seed_of_session_profile(session.as_str(), seed)
            .await?
            .id;
        let address = Address::tender_of(&*seed);
        let watched = self.store.pull_request_watches_to(address.clone()).await;
        let watched = watched.map_err(store_failed(format!(
            "pull requests watched for seed {seed}"
        )))?;
        let (watches, records): (Vec<_>, Vec<_>) =
            watched.into_iter().map(|w| (w.watch, w.record)).unzip();
        Ok(wire_pull_requests(
            &records,
            &[address],
            &watches_by_pr(watches),
        ))
    }

    async fn session_known_to(&self, caller: &str, id: &str) -> bool {
        let profile = self.store.session_profile_id(id).await;
        if !self.session_is_live(id).await && !self.store.session_closed(id).await {
            return false;
        }
        let caller = caller.trim();
        if caller.is_empty() || caller == id {
            return true;
        }
        match (self.store.session_profile_id(caller).await, profile) {
            (Ok(own), Ok(profile)) => own == profile,
            _ => false,
        }
    }

    async fn seed_of_session_profile(
        &self,
        session: &str,
        seed: &str,
    ) -> Result<Seed, CommandError> {
        let profile = self.store.session_profile_id(session).await;
        let known = match profile {
            Ok(profile) => {
                self.store
                    .for_profile(profile.as_str())
                    .session(session)
                    .await
            }
            Err(_) => None,
        };
        let session = known.ok_or_else(|| {
            CommandError::internal("", io::Error::other(format!("unknown session {session}")))
        })?;
        let (seed, _) = self.read_seed(seed).await?;
        if seed.profile_id != session.profile_id.as_str() {
            let id = &seed.id;
            return Err(RefusedError::new(
                RefusalCode::NotFound.as_str(),
                format!("no seed {id} is planted here; `{{attn seed ls}}` lists the garden"),
            )
            .into());
        }
        Ok(seed)
    }

    pub async fn watch_session_pull_request(
        &self,
        rec: &SessionPullRequestRecord,
        seed: &str,
        mode: &Mode,
        reviewer: &str,
    ) -> Result<(), CommandError> {
        validate_config(mode, reviewer).map_err(|err| CommandError::usage(err.to_string()))?;
        let address = self.pull_request_watch_address(rec, seed).await?;
        let (mode, now, pr_id) = (mode.clone(), self.clock.now(), &rec.pr_id);
        let watching = self.store.watch_pull_request(
            rec.clone(),
            address.clone(),
            mode,
            reviewer,
            now,
            vec![changed_fact(rec.session_id.as_str(), pr_id)],
        );
        let watching = watching.await;
        let (recorded, changed) =
            watching.map_err(store_failed(format!("watch pull request {pr_id}")))?;
        if changed {
            self.kick_inbox(&address);
            self.publish_membership_changed(pr_id, &rec.session_id)
                .await;
            self.publish_wait_view_changed(&address).await;
            self.schedule_pull_request_look(pr_id, None).await;
        } else if recorded {
            self.announce_committed().await;
        }
        Ok(())
    }

    async fn pull_request_watch_address(
        &self,
        rec: &SessionPullRequestRecord,
        seed: &str,
    ) -> Result<Address, CommandError> {
        if !seed.is_empty() {
            let seed = self
                .seed_of_session_profile(rec.session_id.as_str(), seed)
                .await?;
            if closed(&seed.status) {
                let (id, status) = (seed.id, seed.status);
                return Err(CommandError::internal(
                    "",
                    io::Error::other(format!(
                        "seed {id} is {status}; a closed seed cannot watch a pull request"
                    )),
                ));
            }
            return Ok(Address::tender_of(seed.id));
        }
        for held in self.inbox_role_addresses(rec.session_id.as_str()).await {
            if self
                .store
                .pull_request_watch(held.clone(), &rec.pr_id)
                .await
                .is_some()
            {
                return Ok(held);
            }
        }
        Ok(self.inbox_address_of(rec.session_id.as_str()).await)
    }

    pub async fn unwatch_seed_pull_request(
        &self,
        rec: &SessionPullRequestRecord,
        seed: &str,
    ) -> Result<(), CommandError> {
        let (seed, pr_id) = (
            self.seed_of_session_profile(rec.session_id.as_str(), seed)
                .await?
                .id,
            &rec.pr_id,
        );
        let stopped = self
            .stop_pull_request_watch(&Address::tender_of(&*seed), pr_id)
            .await;
        if !stopped.map_err(store_failed(format!("unwatch pull request {pr_id}")))? {
            return Err(CommandError::internal(
                "",
                io::Error::other(format!("seed {seed} is not watching pull request {pr_id}")),
            ));
        }
        Ok(())
    }

    /// Ends every watch of a seed that closes.
    pub async fn stop_seed_pull_request_watches(&self, seed: &str) -> Result<(), HandlerError> {
        let address = Address::tender_of(seed);
        for watched in self.store.pull_request_watches_to(address.clone()).await? {
            let pr_id = &watched.watch.pr_id;
            let stopped = self.stop_pull_request_watch(&address, pr_id).await;
            stopped.map_err(failed(format!("stop watching pull request {pr_id}")))?;
        }
        Ok(())
    }

    async fn stop_pull_request_watch(
        &self,
        address: &Address,
        pr_id: &str,
    ) -> Result<bool, StoreError> {
        let Some(watch) = self.store.pull_request_watch(address.clone(), pr_id).await else {
            return Ok(false);
        };
        if !self
            .store
            .stop_pull_request_watch(address.clone(), pr_id)
            .await?
        {
            return Ok(false);
        }
        self.kick_inbox(address);
        self.publish_membership_changed(pr_id, &watch.session_id)
            .await;
        self.publish_wait_view_changed(address).await;
        Ok(true)
    }

    pub async fn unwatch_session_pull_request(
        &self,
        rec: &SessionPullRequestRecord,
    ) -> Result<(), CommandError> {
        let (session, pr_id) = (&rec.session_id, &rec.pr_id);
        let addresses = self.inbox_role_addresses(session.as_str()).await;
        let mut changed = false;
        for address in &addresses {
            let stopped = self
                .store
                .stop_pull_request_watch(address.clone(), pr_id)
                .await;
            changed |= stopped.map_err(store_failed(format!("unwatch pull request {pr_id}")))?;
        }
        if !changed {
            return Err(CommandError::internal(
                "",
                io::Error::other(format!(
                    "session {session} is not watching pull request {pr_id}"
                )),
            ));
        }
        addresses
            .iter()
            .for_each(|address| self.kick_inbox(address));
        self.publish_membership_changed(pr_id, session).await;
        Ok(())
    }

    /// Tells of the pull request's change to every session that has it, and to this one.
    pub async fn publish_membership_changed(&self, pr_id: &str, session: &SessionID) {
        let listed = self.store.session_pull_request_session_ids(pr_id).await;
        let mut sessions = listed.unwrap_or_else(|err| {
            self.logf(&format!(
                "session pull requests: list sessions for {pr_id} membership change: {err}"
            ));
            Vec::new()
        });
        sessions.push(session.to_string());
        let mut seen = HashSet::new();
        sessions.retain(|id| !id.is_empty() && seen.insert(id.clone()));
        let facts = sessions.iter().map(|id| changed_fact(id, pr_id));
        #[expect(
            clippy::disallowed_methods,
            reason = "the sessions are read back after the write"
        )]
        self.publish_facts(facts.collect()).await;
    }

    /// Has the monitor of the session keep or forget the pull request, on the session's machine. False when it did not.
    async fn link_pull_request(
        self: &Arc<Self>,
        link: PullRequestLinkMessage,
    ) -> Result<bool, CommandError> {
        let ctx = CancelCtx::background();
        #[expect(
            clippy::disallowed_methods,
            reason = "calls legacy interface attnd_api::daemon::route::call"
        )]
        let linked: PullRequestLinkResult = self
            .call(&ctx, link)
            .await
            .map_err(|err| CommandError::from_legacy("link pull request", err))?;
        Ok(linked.applied)
    }

    pub async fn record_session_pull_request(
        self: &Arc<Self>,
        rec: &SessionPullRequestRecord,
    ) -> Result<(), CommandError> {
        let link = PullRequestLinkMessage {
            session_id: rec.session_id.clone(),
            kind: PullRequestLinkKind::Record,
            pr_id: rec.pr_id.clone(),
            repository: Some(rec.repository.clone()),
            number: Some(rec.number),
            url: Some(rec.url.clone()),
            ..PullRequestLinkMessage::default()
        };
        if !self.link_pull_request(link).await? {
            let pr_id = &rec.pr_id;
            return Err(CommandError::internal(
                "",
                io::Error::other(format!(
                    "record pull request {pr_id}: monitor view was not applied"
                )),
            ));
        }
        Ok(())
    }

    async fn forget_monitor_pull_request(
        self: &Arc<Self>,
        session: &SessionID,
        pr_id: &str,
    ) -> Result<(), CommandError> {
        let link = PullRequestLinkMessage {
            session_id: session.clone(),
            kind: PullRequestLinkKind::Forget,
            pr_id: pr_id.to_string(),
            ..PullRequestLinkMessage::default()
        };
        if !self.link_pull_request(link).await? {
            return Err(CommandError::internal(
                "",
                io::Error::other(format!(
                    "forget pull request {pr_id}: the session's monitor could not save it"
                )),
            ));
        }
        Ok(())
    }

    pub async fn forget_session_pull_request(
        self: &Arc<Self>,
        rec: &SessionPullRequestRecord,
    ) -> Result<(), CommandError> {
        let (session, pr_id) = (&rec.session_id, &rec.pr_id);
        self.forget_monitor_pull_request(session, pr_id).await?;
        let addresses = self.inbox_role_addresses(session.as_str()).await;
        let mut forgotten = false;
        for address in &addresses {
            let removed = self
                .store
                .forget_session_pull_request(session.as_str(), address, pr_id)
                .await;
            let removed = removed.map_err(store_failed(format!("forget pull request {pr_id}")))?;
            forgotten |= removed.is_some();
            for other in removed.unwrap_or_default() {
                if other != *session && self.session_is_live(other.as_str()).await {
                    self.forget_monitor_pull_request(&other, pr_id).await?;
                }
            }
        }
        if !forgotten {
            return Err(CommandError::internal(
                "",
                io::Error::other(format!(
                    "session {session} has no pull request {pr_id} recorded"
                )),
            ));
        }
        addresses
            .iter()
            .for_each(|address| self.kick_inbox(address));
        self.publish_membership_changed(pr_id, session).await;
        Ok(())
    }

    async fn session_is_live(&self, id: &str) -> bool {
        match self.store.session_profile_id(id).await {
            Ok(profile) => self
                .store
                .for_profile(profile.as_str())
                .session(id)
                .await
                .is_some(),
            Err(_) => false,
        }
    }

    pub async fn session_pull_request_identity(
        &self,
        caller: &SessionID,
        session: &SessionID,
        url: &str,
    ) -> Result<SessionPullRequestRecord, CommandError> {
        let session = SessionID::new(session.as_str().trim());
        if session.is_empty() {
            return Err(CommandError::internal(
                "",
                io::Error::other("pull request report needs a session id"),
            ));
        }
        if !self
            .session_known_to(caller.as_str(), session.as_str())
            .await
        {
            return Err(CommandError::internal(
                "",
                io::Error::other(format!("unknown session {session}")),
            ));
        }
        record_of_url(&session, url)
            .map_err(|err| CommandError::internal("", io::Error::other(err)))
    }

    async fn pull_request_created(
        self: Arc<Self>,
        from: SocketCaller,
        m: PullRequestCreatedMessage,
    ) -> Value {
        let session = match &m.terminal_id {
            Some(terminal) => SessionID::new(self.session_in_terminal(terminal.as_str()).await),
            None => m.id.clone(),
        };
        let caller = SessionID::new(&from.session);
        let recorded = async {
            let rec = self
                .session_pull_request_identity(&caller, &session, &m.url)
                .await?;
            self.record_session_pull_request(&rec).await
        };
        outcome(recorded.await.map_err(|err| err.to_string()))
    }

    /// Adds to each session what a client is shown of its pull requests.
    pub async fn show_pull_requests(&self, sessions: &mut [Session]) {
        let by_pr = watches_by_pr(self.store.pull_request_watches().await);
        let holders = by_pr.values().flatten().map(|watch| &watch.session_id);
        let shown = sessions.iter().map(|session| &session.id);
        let ids = shown.chain(holders).cloned().collect();
        let by_session = self.store.session_pull_requests_of(ids).await;
        for session in sessions {
            let addresses = addresses_of(session);
            let records = records_of_session(&session.id, &addresses, &by_session, &by_pr);
            let shown = wire_pull_requests(&records, &addresses, &by_pr);
            session.pull_requests = Some(shown).filter(|shown| !shown.is_empty());
        }
    }

    pub async fn session_pull_requests_to(
        &self,
        session: &SessionID,
        addresses: &[Address],
    ) -> Vec<SessionPullRequest> {
        let by_pr = watches_by_pr(self.store.pull_request_watches().await);
        let holders = by_pr
            .values()
            .flatten()
            .map(|watch| watch.session_id.clone());
        let ids = std::iter::once(session.clone()).chain(holders).collect();
        let by_session = self.store.session_pull_requests_of(ids).await;
        let records = records_of_session(session, addresses, &by_session, &by_pr);
        wire_pull_requests(&records, addresses, &by_pr)
    }
}
