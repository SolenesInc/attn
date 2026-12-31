//! A seed that harvests itself when its pull request merges.

use std::sync::Arc;

use attn_foundation::protocol::RefusedError;
use attn_foundation::who::Actor;
use attn_garden::garden::events::{
    HARVEST_WHEN_CLEARED, HARVEST_WHEN_CONFIGURED, HarvestWhenPayload,
};
use attn_garden::garden::{
    Ask, COLLECTION_SEEDS, HARVEST_WHEN_PULL_REQUEST_FIELD, HarvestCondition, LinkedDocument,
    NAMESPACE, NOTE_KIND_MOVE, Note, OpenChildrenError, Outcome, Seed, Verb, check_plot_close,
    closed, current_linked_documents, default_note_body, open_children, transition, trim_reason,
    validate_harvest_condition, validate_linked_document, validate_reason,
};
use attn_protocol::go_values::{
    DOC_MAX_LIMIT, NOTE_KIND_ATTACH, REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE,
    STATUS_GROWING, STATUS_HARVESTED,
};
use attn_protocol::{SeedTransitionMessage, SessionID};
use attn_rt::docstore::{Filter, Query, Sort};
use attn_rt::{docstore, golang};
use attn_store::SessionPullRequestRecord;

use crate::log::join_detail;
use crate::prelude::*;
use attnd_base::asks::seed_asks::OpenAsksError;
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_base::garden::log::{
    LogEntry, SeedCause, SeedChange, SeedEvent, actor_text, lifecycle_occurrence,
};
use attnd_base::garden::transitions::{MoveAsked, SeedMoved};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::garden::seeds::Stamp;

const ATTEMPTS: usize = 3;

const CLEARED_NOTE: &str = "harvest-on-merge cleared";

const MERGED: &str = "merged";

const CLOSED: &str = "closed";

pub fn harvest_when_requested(msg: &SeedTransitionMessage) -> bool {
    msg.when_merged.is_some() || msg.clear_harvest_when.unwrap_or_default()
}

fn label(record: &SessionPullRequestRecord) -> String {
    let repository = &record.repository[..];
    let repository = repository
        .split_once('/')
        .map_or(repository, |(_, path)| path);
    format!("{repository}#{}", record.number)
}

fn closed_note(record: &SessionPullRequestRecord) -> String {
    format!(
        "PR #{} closed without merging; {CLEARED_NOTE}",
        record.number
    )
}

fn merged_reason(record: &SessionPullRequestRecord) -> String {
    let number = record.number;
    trim_reason(&match record.status.title.trim() {
        "" => format!("PR #{number} merged"),
        title => format!("PR #{number} merged: {title}"),
    })
}

fn refuse_closed<T>(seed: &Seed) -> Result<T> {
    refuse(
        REFUSAL_WRONG_STATE,
        format!(
            "{id} is {} and waits on nothing; replant it first: {{attn seed replant {id}}}",
            seed.status,
            id = seed.id
        ),
    )
}

/// Whether the plot still has open seeds, or an ask about the seed still waits for the user.
fn is_held_open(err: &Error) -> bool {
    let Error::Refused(refused) = err else {
        return false;
    };
    let cause = std::error::Error::source(refused as &RefusedError);
    cause.is_some_and(|cause| cause.is::<OpenChildrenError>() || cause.is::<OpenAsksError>())
}

fn harvest<'a>(id: &'a str, ask: Ask, expected: Option<i64>) -> MoveAsked<'a> {
    MoveAsked {
        id,
        verb: Verb::Harvest,
        ask,
        comment: "",
        expected,
    }
}

#[methods]
impl Daemon {
    pub async fn apply_harvest_when_request(
        self: &Arc<Self>,
        msg: &SeedTransitionMessage,
        verb: Verb,
        ask: Ask,
    ) -> Result<SeedMoved> {
        let id = msg.seed_id.trim();
        let invalid = |text: String| refuse(REFUSAL_INVALID_INPUT, text);
        if verb != Verb::Harvest {
            return invalid(format!(
                "harvest is the move that waits on a pull request: {{attn seed harvest {id} --when-merged}}"
            ));
        }
        if !msg.comment.as_deref().unwrap_or_default().trim().is_empty() {
            return invalid(format!(
                "a lifecycle comment belongs to Park; use `{{attn seed note {id} -m \"…\"}}` for {}",
                verb.as_str()
            ));
        }
        let when_merged = msg.when_merged.as_ref();
        let url = when_merged.and_then(|when| when.pull_request_url.as_deref());
        let url = url.unwrap_or_default();
        if !msg.clear_harvest_when.unwrap_or_default() {
            return self.arm_harvest_when_merged(id, url, ask).await;
        }
        if !ask.reason.trim().is_empty() {
            return invalid(format!(
                "--clear takes no reason; put it on the log with `{{attn seed note {id} -m \"…\"}}`"
            ));
        }
        if !url.trim().is_empty() {
            return invalid(format!(
                "--clear drops the condition {id} carries and takes no pull request url"
            ));
        }
        let cause = ask.cause_session.as_str();
        let cleared = self.clear_harvest_when(id, None, CLEARED_NOTE, ask.actor.as_ref(), cause);
        let (seed, stamp) = cleared.await?;
        let ring_recipients = self.seed_parties(&seed.id, cause).await?;
        Ok(SeedMoved {
            moved: true,
            ring_recipients,
            ..SeedMoved::unmoved(seed, stamp)
        })
    }

    async fn arm_harvest_when_merged(
        self: &Arc<Self>,
        id: &str,
        url: &str,
        ask: Ask,
    ) -> Result<SeedMoved> {
        let (seed, _) = self.read_seed(id).await?;
        if seed.status == STATUS_HARVESTED {
            return self.move_seed(harvest(&seed.id, ask, None)).await;
        }
        if closed(&seed.status) {
            return refuse_closed(&seed);
        }
        validate_reason(&ask.reason, &seed.id)?;
        let read = self.read_garden(&seed.profile_id).await?;
        check_plot_close(&seed, &open_children(read.seeds(), &seed.id))?;
        if ask.actor != Some(Actor::USER) {
            let then = format!("run `{{attn seed harvest {} --when-merged}}`", seed.id);
            self.refuse_release_with_open_asks(&seed.id, &then).await?;
        }
        let record = self
            .harvest_when_pull_request(&seed.id, url, ask.cause_session.as_str())
            .await?;
        if record.status.state == MERGED {
            let reason = match ask.reason.trim() {
                "" => merged_reason(&record),
                reason => reason.into(),
            };
            let now = Ask {
                actor: ask.actor,
                reason,
                force: ask.force,
                cause_session: ask.cause_session,
                ..Ask::default()
            };
            return self.move_seed(harvest(&seed.id, now, None)).await;
        }
        if record.status.state == CLOSED {
            return refuse(
                REFUSAL_WRONG_STATE,
                format!(
                    "{} closed without merging, so it never will; {} has nothing to wait for",
                    label(&record),
                    seed.id
                ),
            );
        }
        let condition = HarvestCondition {
            reason: ask.reason.trim().into(),
            pull_request: record.pr_id.clone(),
            url: record.url.clone(),
            set_at: golang::rfc3339_nano(self.clock.wall()),
            set_by: ask.actor.clone(),
        };
        validate_harvest_condition(&condition)?;
        for _ in 0..ATTEMPTS {
            match self.try_arm(&seed.id, &ask, &record, &condition).await {
                Err(err) if err.is_conflict() => {}
                armed => return armed,
            }
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{id} was rewritten under all {ATTEMPTS} attempts to arm it; read it again with `{{attn seed show {id}}}` and decide from what it says now",
                id = seed.id
            ),
        )
    }

    /// Answers with a conflict when the seed changed under it before the condition was written.
    async fn try_arm(
        self: &Arc<Self>,
        id: &str,
        ask: &Ask,
        record: &SessionPullRequestRecord,
        condition: &HarvestCondition,
    ) -> Result<SeedMoved> {
        let (seed, stamp) = self.read_seed(id).await?;
        if seed.status == STATUS_HARVESTED {
            return self.move_seed(harvest(&seed.id, ask.clone(), None)).await;
        }
        if closed(&seed.status) {
            return refuse_closed(&seed);
        }
        let cause = &ask.cause_session;
        let actor = ask.actor.as_ref();
        let mut next = seed.clone();
        next.harvest_when = Some(condition.clone());
        let mut change = SeedChange {
            author: ask.actor.clone(),
            cause: cause.clone(),
            ..SeedChange::default()
        };
        let mut detail = format!("harvests when {} merges", label(record));
        let mut displaces = false;
        if seed.status == STATUS_GROWING {
            let park = Ask {
                actor: ask.actor.clone(),
                force: ask.force,
                ..Ask::default()
            };
            let standing = self.standing_on(&seed, actor, false).await;
            let parked = transition(&next, Verb::Park, &park, &standing, &[])?;
            if let Outcome::Moved {
                seed: moved,
                by,
                displaced,
            } = parked
            {
                next = *moved;
                if let Some(displaced) = displaced {
                    let audit = self.move_audit_body(&seed, Verb::Park, actor, &displaced, by);
                    detail = join_detail(&detail, &audit.await);
                    displaces = true;
                }
            }
            next.state_changed_at = golang::rfc3339_nano(self.clock.wall());
            let parked = SeedCause {
                session: cause.clone(),
                by: actor,
                notified_session: Default::default(),
                directly_notified: None,
            };
            let parked = lifecycle_occurrence(Verb::Park, &seed.id, true, parked)?;
            change.events.push(parked.into());
        }
        let configured = HarvestWhenPayload {
            pull_request_id: condition.pull_request.clone(),
            caused_by_session_id: cause.clone(),
            caused_by: actor_text(actor),
        };
        change.events.push(SeedEvent {
            occurrence: HARVEST_WHEN_CONFIGURED.occur(&seed.id, &configured)?,
            detail,
        });
        if let Some(note) = self.pull_request_reference(&seed.id, record, actor).await {
            change.entries.push(LogEntry {
                note,
                attention_requested: false,
                cause: Default::default(),
            });
        }
        let roles = self.lock_garden_roles().await;
        let read = self.read_garden(&seed.profile_id).await?;
        check_plot_close(&seed, &open_children(read.seeds(), &seed.id))?;
        let written = self.write_seed_change(&next, stamp.rev, &change).await?;
        self.discard_all_ineligible_bells(&roles).await?;
        drop(roles);
        let armed = self.settle_freshly_armed(next, written.stamp, condition, cause.as_str());
        let mut armed = armed.await?;
        armed.moved = true;
        if displaces {
            let mut moves = written.entries.into_iter();
            armed.audit = moves.rfind(|entry| entry.kind == NOTE_KIND_MOVE);
        }
        let parties = self.seed_parties(&armed.seed.id, cause.as_str()).await?;
        armed.ring_recipients.extend(parties);
        armed.ring_recipients.sort();
        armed.ring_recipients.dedup();
        Ok(armed)
    }

    /// The pull request may have ended before the condition was there for its end to find.
    async fn settle_freshly_armed(
        self: &Arc<Self>,
        seed: Seed,
        stamp: Stamp,
        condition: &HarvestCondition,
        cause: &str,
    ) -> Result<SeedMoved> {
        let record = self.store.session_pull_request(&condition.pull_request);
        let Some(record) = record.await else {
            return Ok(SeedMoved::unmoved(seed, stamp));
        };
        match &record.status.state[..] {
            MERGED => {
                self.fulfil_harvest_when(&seed.id, &record, condition, cause)
                    .await
            }
            CLOSED => {
                let note = closed_note(&record);
                let by = Some(&Actor::ATTN);
                let (seed, stamp) = self
                    .clear_harvest_when(&seed.id, Some(condition), &note, by, cause)
                    .await?;
                Ok(SeedMoved::unmoved(seed, stamp))
            }
            _ => Ok(SeedMoved::unmoved(seed, stamp)),
        }
    }

    /// The seed, while it still carries the condition that somebody read, or any condition.
    async fn observed_harvest_condition(
        &self,
        id: &str,
        observed: Option<&HarvestCondition>,
    ) -> Result<(Seed, HarvestCondition, Stamp)> {
        let (seed, stamp) = self.read_seed(id).await?;
        let Some(current) = seed.harvest_when.clone() else {
            let text = format!("{} has no harvest condition", seed.id);
            return refuse(REFUSAL_WRONG_STATE, text);
        };
        let same = |observed: &HarvestCondition| {
            current.pull_request == observed.pull_request && current.set_at == observed.set_at
        };
        if !observed.is_none_or(same) {
            return refuse(
                REFUSAL_CONFLICT,
                format!(
                    "{} now waits on {} set at {}, not the condition that was read",
                    seed.id, current.pull_request, current.set_at
                ),
            );
        }
        Ok((seed, current, stamp))
    }

    /// Harvests the seed. When something still holds it open, the condition is cleared instead.
    async fn fulfil_harvest_when(
        self: &Arc<Self>,
        id: &str,
        record: &SessionPullRequestRecord,
        observed: &HarvestCondition,
        cause: &str,
    ) -> Result<SeedMoved> {
        let mut attempt = 0;
        loop {
            attempt += 1;
            let (seed, condition, stamp) =
                self.observed_harvest_condition(id, Some(observed)).await?;
            let ask = Ask {
                actor: Some(Actor::ATTN),
                force: true,
                cause_session: SessionID::new(cause),
                reason: match condition.reason.is_empty() {
                    true => merged_reason(record),
                    false => condition.reason.clone(),
                },
                ..Ask::default()
            };
            match self
                .move_seed(harvest(&seed.id, ask, Some(stamp.rev)))
                .await
            {
                Err(err) if is_held_open(&err) => {
                    let note = format!("Harvest-on-merge cleared: {err}");
                    let by = Some(&Actor::ATTN);
                    let (seed, stamp) = self
                        .clear_harvest_when(&seed.id, Some(&condition), &note, by, cause)
                        .await?;
                    return Ok(SeedMoved::unmoved(seed, stamp));
                }
                Err(Error::RevisionMoved(_)) if attempt < ATTEMPTS => {}
                harvested => return harvested,
            }
        }
    }

    async fn clear_harvest_when(
        &self,
        id: &str,
        observed: Option<&HarvestCondition>,
        note: &str,
        actor: Option<&Actor>,
        cause: &str,
    ) -> Result<(Seed, Stamp)> {
        for _ in 0..ATTEMPTS {
            let (seed, condition, stamp) = self.observed_harvest_condition(id, observed).await?;
            let mut next = seed;
            next.harvest_when = None;
            let cause = match (cause, actor) {
                ("", Some(actor)) => self.session_of_actor(actor).await.unwrap_or_default(),
                (cause, _) => SessionID::new(cause),
            };
            let cleared = HarvestWhenPayload {
                pull_request_id: condition.pull_request,
                caused_by_session_id: cause.clone(),
                caused_by: actor_text(actor),
            };
            let change = SeedChange {
                author: actor.cloned(),
                cause,
                events: vec![SeedEvent {
                    occurrence: HARVEST_WHEN_CLEARED.occur(&next.id, &cleared)?,
                    detail: note.into(),
                }],
                ..SeedChange::default()
            };
            let roles = self.lock_garden_roles().await;
            match self.write_seed_change(&next, stamp.rev, &change).await {
                Err(err) if err.is_conflict() => {}
                Err(err) => return Err(err),
                Ok(written) => {
                    self.discard_all_ineligible_bells(&roles).await?;
                    return Ok((next, written.stamp));
                }
            }
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{id} was rewritten under all {ATTEMPTS} attempts to clear its harvest condition; read it again with `{{attn seed show {id}}}`"
            ),
        )
    }

    /// The entry that puts the pull request among the seed's references, unless it is there.
    async fn pull_request_reference(
        &self,
        id: &str,
        record: &SessionPullRequestRecord,
        actor: Option<&Actor>,
    ) -> Option<Note> {
        let document = LinkedDocument {
            kind: "url".into(),
            url: record.url.clone(),
            ..LinkedDocument::default()
        };
        let document = validate_linked_document(&document).inspect_err(|err| {
            self.logf(&format!(
                "garden: the pull request of {id} is not a reference: {err}"
            ));
        });
        let document = document.ok()?;
        let notes = self.read_every_note(id).await.inspect_err(|err| {
            self.logf(&format!("garden: reading the references of {id}: {err}"));
        });
        let held = current_linked_documents(&notes.ok()?);
        if held
            .iter()
            .any(|held| held.identity() == document.identity())
        {
            return None;
        }
        Some(Note {
            seed: id.into(),
            kind: NOTE_KIND_ATTACH.into(),
            body: default_note_body(NOTE_KIND_ATTACH, &document),
            author: actor.cloned(),
            document: Some(document),
            ..Note::default()
        })
    }

    async fn harvest_when_pull_request(
        self: &Arc<Self>,
        id: &str,
        url: &str,
        session: &str,
    ) -> Result<SessionPullRequestRecord> {
        let session = session.trim();
        if session.is_empty() {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "harvest --when-merged needs a session to track the pull request; run `{{attn seed harvest {id} --when-merged <pr-url>}}` from an attn session"
                ),
            );
        }
        let url = url.trim();
        if !url.is_empty() {
            let caller = SessionID::new(session);
            let named = self
                .session_pull_request_identity(&caller, &caller, url)
                .await?;
            if let Some(held) = self.held_pull_request(session, &named.pr_id).await {
                return Ok(held);
            }
            self.record_session_pull_request(&named).await?;
            let held = self.held_pull_request(session, &named.pr_id).await;
            return Ok(held.unwrap_or(named));
        }
        let mut open = self.store.session_pull_requests(session).await;
        open.retain(|record| record.status.state != MERGED && record.status.state != CLOSED);
        match open.len() {
            0 => refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "{session} has no open pull request; pass the url: {{attn seed harvest {id} --when-merged <pr-url>}}"
                ),
            ),
            1 => Ok(open.remove(0)),
            several => {
                let urls: Vec<&str> = open.iter().map(|record| &record.url[..]).collect();
                refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "{session} has {several} open pull requests ({}); say which one to wait on: {{attn seed harvest {id} --when-merged <pr-url>}}",
                        urls.join(", ")
                    ),
                )
            }
        }
    }

    async fn held_pull_request(&self, session: &str, id: &str) -> Option<SessionPullRequestRecord> {
        let held = self.store.session_pull_requests(session).await;
        held.into_iter().find(|record| record.pr_id == id)
    }

    /// Harvests the seeds whose pull request merged and clears the condition of those whose closed.
    pub async fn settle_harvest_conditions(self: &Arc<Self>) {
        let seeds = match self.armed_seeds().await {
            Ok(seeds) => seeds,
            Err(err) => {
                return self.logf(&format!("harvest-on-merge: reading armed seeds: {err}"));
            }
        };
        for (seed, condition) in seeds {
            let record = self.store.session_pull_request(&condition.pull_request);
            let Some(record) = record.await else {
                self.report_untracked_harvest_condition(&seed, &condition);
                continue;
            };
            let (doing, settled) = match &record.status.state[..] {
                MERGED => {
                    let harvested = self.fulfil_harvest_when(&seed, &record, &condition, "");
                    ("harvesting", harvested.await.map(|_| ()))
                }
                CLOSED => {
                    let note = closed_note(&record);
                    let by = Some(&Actor::ATTN);
                    let cleared = self.clear_harvest_when(&seed, Some(&condition), &note, by, "");
                    ("clearing", cleared.await.map(|_| ()))
                }
                _ => continue,
            };
            if let Err(err) = settled {
                self.logf(&format!(
                    "harvest-on-merge: {doing} {seed} on {}: {err}",
                    record.pr_id
                ));
            }
        }
    }

    async fn armed_seeds(&self) -> docstore::Result<Vec<(String, HarvestCondition)>> {
        let mut armed = Vec::new();
        let mut after = String::new();
        loop {
            let query = Query {
                namespace: NAMESPACE.into(),
                collection: COLLECTION_SEEDS.into(),
                filters: vec![Filter {
                    field: HARVEST_WHEN_PULL_REQUEST_FIELD.into(),
                    op: "gt".into(),
                    value: "".into(),
                }],
                sort: Some(Sort {
                    field: HARVEST_WHEN_PULL_REQUEST_FIELD.into(),
                    desc: false,
                }),
                limit: DOC_MAX_LIMIT,
                after,
            };
            let found = self.documents.query(query).await?.documents;
            for doc in &found {
                match Seed::decode(doc.body.as_bytes()) {
                    Ok(seed) => {
                        let condition = seed.harvest_when;
                        let named = |condition: &HarvestCondition| {
                            !condition.pull_request.trim().is_empty()
                        };
                        armed.extend(condition.filter(named).map(|held| (seed.id, held)));
                    }
                    Err(err) => self.logf(&format!(
                        "harvest-on-merge: seed {} has an unreadable body: {err}",
                        doc.id
                    )),
                }
            }
            match found.last() {
                Some(last) if found.len() as i64 >= DOC_MAX_LIMIT => after = last.id.clone(),
                _ => return Ok(armed),
            }
        }
    }

    fn report_untracked_harvest_condition(&self, seed: &str, condition: &HarvestCondition) {
        if self.garden.untracked_harvests.lock().insert(seed.into()) {
            self.logf(&format!(
                "harvest-on-merge: {seed} waits on {} and no session records that pull request; it stays armed",
                condition.pull_request
            ));
        }
    }
}
