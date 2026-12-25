use attn_foundation::who::{Actor, Party};
use attn_garden::garden::events::{
    HARVEST_WHEN_CLEARED, HarvestWhenPayload, UNBLOCKED, UnblockedPayload,
};
use attn_garden::garden::{
    Ask, NOTE_KIND_MOVE, Note, Outcome, Seed, Verb, closed, open_children, parent_of, transition,
    unblocks, validate_note,
};
use attn_protocol::go_values::{NOTE_KIND_NOTE, REFUSAL_CONFLICT, REFUSAL_INVALID_INPUT};
use attn_protocol::{
    SeedClosedAsk, SeedNote, SeedTransitionMessage, SeedTransitionResult, SessionID,
};
use attn_rt::golang;
use std::sync::Arc;

use super::error::{Error, Result, failure, refuse};
use super::executions::Observation;
use super::harvest_when::harvest_when_requested;
use super::log::{
    LogEntry, SeedCause, SeedChange, SeedEvent, actor_text, join_detail, lifecycle_occurrence,
};
use super::notes::NewNote;
use super::read::GardenRead;
use super::roles::GardenRoles;
use super::seeds::Stamp;
use crate::daemon::Daemon;
use crate::repositories::worktree_maintenance::ForegroundProtection;

const MOVE_ATTEMPTS: usize = 3;

/// A move that somebody asks for.
pub struct MoveAsked<'a> {
    pub id: &'a str,
    pub verb: Verb,
    pub ask: Ask,
    /// What a park adds to the log.
    pub comment: &'a str,
    /// The revision that the move was decided on, or None to move the seed as it is.
    pub expected: Option<i64>,
}

/// A seed after a move, and what the move did.
pub struct SeedMoved {
    pub seed: Seed,
    pub stamp: Stamp,
    pub moved: bool,
    pub noted: Option<SeedNote>,
    pub comment: Option<SeedNote>,
    pub audit: Option<SeedNote>,
    pub plot_emptied: Option<attn_protocol::Seed>,
    pub ring_recipients: Vec<String>,
    pub closed_asks: Vec<SeedClosedAsk>,
}

impl SeedMoved {
    pub fn unmoved(seed: Seed, stamp: Stamp) -> SeedMoved {
        SeedMoved {
            seed,
            stamp,
            moved: false,
            noted: None,
            comment: None,
            audit: None,
            plot_emptied: None,
            ring_recipients: Vec::new(),
            closed_asks: Vec::new(),
        }
    }
}

fn revision_moved<T>(id: &str, when: &str) -> Result<T> {
    let text = format!("{id} changed {when}; refresh the garden");
    match refuse::<T>(REFUSAL_CONFLICT, text) {
        Err(Error::Refused(refused)) => Err(Error::RevisionMoved(refused)),
        other => other,
    }
}

fn some_of<T>(all: Vec<T>) -> Option<Vec<T>> {
    Some(all).filter(|all| !all.is_empty())
}

impl Daemon {
    pub async fn seed_transition(
        self: &Arc<Self>,
        msg: &SeedTransitionMessage,
        by: Option<Actor>,
    ) -> Result<SeedTransitionResult> {
        let verb = Verb::parse(&msg.verb).map_err(|err| failure(msg.verb.trim())(err.into()))?;
        self.move_as_asked(msg, verb, by)
            .await
            .map_err(failure(verb.as_str()))
    }

    pub async fn move_for_app(
        self: &Arc<Self>,
        msg: &SeedTransitionMessage,
        by: Actor,
    ) -> Result<attn_protocol::Seed> {
        let verb = Verb::parse(&msg.verb)?;
        let ask = self.transition_ask(msg, verb, Some(by)).await?;
        let moved = self.move_or_set_condition(msg, verb, ask).await?;
        Ok(self.seed_wire(&moved.seed, moved.stamp).await)
    }

    /// Moves the seed, or sets or clears the pull request that it is harvested after.
    async fn move_or_set_condition(
        self: &Arc<Self>,
        msg: &SeedTransitionMessage,
        verb: Verb,
        ask: Ask,
    ) -> Result<SeedMoved> {
        if harvest_when_requested(msg) {
            return self.apply_harvest_when_request(msg, verb, ask).await;
        }
        let asked = MoveAsked {
            id: &msg.seed_id,
            verb,
            ask,
            comment: msg.comment.as_deref().unwrap_or_default(),
            expected: None,
        };
        self.move_seed(asked).await
    }

    async fn move_as_asked(
        self: &Arc<Self>,
        msg: &SeedTransitionMessage,
        verb: Verb,
        by: Option<Actor>,
    ) -> Result<SeedTransitionResult> {
        let ask = self.transition_ask(msg, verb, by).await?;
        let caller = ask.cause_session.clone();
        let harvests_later = harvest_when_requested(msg);
        let moved = self.move_or_set_condition(msg, verb, ask).await?;
        let ended = moved.moved && closed(&moved.seed.status);
        let tended = verb == Verb::Tend && !harvests_later;
        Ok(SeedTransitionResult {
            seed: self.seed_wire(&moved.seed, moved.stamp).await,
            moved: Some(moved.moved),
            handoff: match tended {
                true => self.garden_handoff(&moved.seed.id).await,
                false => None,
            },
            unblocked: match ended {
                true => some_of(self.seeds_unblocked_by(&moved.seed.id).await),
                false => None,
            },
            live_delegate: match ended && !harvests_later {
                true => self.live_delegate_to_close(&moved.seed, &caller).await,
                false => None,
            },
            noted: moved.noted,
            audit: moved.audit,
            plot_emptied: moved.plot_emptied,
            ring_recipients: some_of(moved.ring_recipients),
            closed_asks: some_of(moved.closed_asks),
        })
    }

    async fn transition_ask(
        &self,
        msg: &SeedTransitionMessage,
        verb: Verb,
        by: Option<Actor>,
    ) -> Result<Ask> {
        let ask = Ask {
            claimant: by.as_ref().and_then(Actor::party),
            actor: by,
            reason: msg.reason.clone().unwrap_or_default(),
            force: msg.force.unwrap_or_default(),
            cause_session: msg
                .source_session_id
                .as_deref()
                .unwrap_or_default()
                .trim()
                .into(),
            ..Ask::default()
        };
        let assignee = msg.assignee.as_deref().unwrap_or_default().trim();
        if assignee.is_empty() {
            return Ok(ask);
        }
        if verb != Verb::Tend {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "--for names who claims a seed, so only tend takes it: {{attn seed tend {} --for {assignee}}}",
                    msg.seed_id
                ),
            );
        }
        let (seed, _) = self.read_seed(&msg.seed_id).await?;
        let member = self.crew_member_named(&seed.profile_id, assignee).await?;
        Ok(Ask {
            claimant: member.key.map(Party::member),
            ..ask
        })
    }

    /// The seeds that a close let start, as the app is told of them.
    async fn seeds_unblocked_by(self: &Arc<Self>, id: &str) -> Vec<attn_protocol::Seed> {
        match self.read_garden("").await {
            Ok(read) => {
                let freed = unblocks(read.seeds(), id);
                self.seeds_with_bodies(&read, &freed).await
            }
            Err(err) => {
                self.logf(&format!(
                    "garden bell: reading the graph to see what {id} unblocked: {err}"
                ));
                Vec::new()
            }
        }
    }

    /// The delegate of a closed seed that still runs and that the caller may close.
    pub async fn live_delegate_to_close(&self, seed: &Seed, caller: &str) -> Option<SessionID> {
        let (caller, delegate) = (caller.trim(), seed.last_execution_id.trim());
        if caller.is_empty() || delegate.is_empty() || delegate == caller {
            return None;
        }
        self.garden_dispatch(delegate).await?;
        let live = self.store.session(delegate).await?;
        if live.profile_id != seed.profile_id || !self.session_has_live_worker(&live.id).await {
            return None;
        }
        let may = self.may_act_on_session(caller, &live).await
            && self.session_close_error(&live.id).await.is_ok();
        may.then_some(live.id)
    }

    pub async fn move_seed(self: &Arc<Self>, asked: MoveAsked<'_>) -> Result<SeedMoved> {
        let protection = self.protect_seed_worktrees().await;
        self.move_seed_protected(&protection, asked).await
    }

    /// Moves a seed through its life, with its log entry and everything that the move ends, in one step.
    pub async fn move_seed_protected(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        asked: MoveAsked<'_>,
    ) -> Result<SeedMoved> {
        let MoveAsked { id, verb, .. } = asked;
        let claimant = asked.ask.claimant.as_ref();
        if verb == Verb::Tend
            && let Some(key) = claimant.and_then(Party::as_member)
            && let Some(retired) = self.retired_member_refusal(key).await
        {
            return Err(retired.into());
        }
        let asked = MoveAsked {
            comment: asked.comment.trim(),
            ..asked
        };
        if !asked.comment.is_empty() {
            if verb != Verb::Park {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "a lifecycle comment belongs to Park; use `{{attn seed note {id} -m \"…\"}}` for {}",
                        verb.as_str()
                    ),
                );
            }
            validate_note(asked.comment)?;
        }
        let tending = match (verb, asked.ask.claimant.as_ref()) {
            (Verb::Tend, Some(claimant)) => match self.live_session_of(claimant).await {
                Some(working) => self.observe_garden_session(&working).await,
                None => None,
            },
            _ => None,
        };
        let roles = self.lock_garden_roles().await;
        for _ in 0..MOVE_ATTEMPTS {
            match self
                .try_move(protection, &roles, &asked, tending.as_ref())
                .await
            {
                Err(err) if err.is_conflict() && asked.expected.is_none() => {}
                Err(err) if err.is_conflict() => {
                    return revision_moved(id, "while the transition was being applied");
                }
                moved => return moved,
            }
        }
        refuse(
            REFUSAL_CONFLICT,
            format!(
                "{id} was rewritten under all {MOVE_ATTEMPTS} attempts to {} it; read it again with `{{attn seed show {id}}}` and decide from what it says now",
                verb.as_str()
            ),
        )
    }

    async fn try_move(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        roles: &GardenRoles<'_>,
        asked: &MoveAsked<'_>,
        tending: Option<&Observation>,
    ) -> Result<SeedMoved> {
        let MoveAsked { id, verb, ask, .. } = asked;
        let (id, verb) = (*id, *verb);
        let (seed, stamp) = self.read_seed(id).await?;
        if asked.expected.is_some_and(|expected| expected != stamp.rev) {
            return revision_moved(id, "since it was read");
        }
        let read = match verb {
            Verb::Harvest | Verb::Wither => Some(self.read_garden(&seed.profile_id).await?),
            _ => None,
        };
        let open = match &read {
            Some(read) => open_children(read.seeds(), &seed.id),
            None => Default::default(),
        };
        let standing = self.standing_on(&seed, ask.actor.as_ref(), false).await;
        let outcome = transition(&seed, verb, ask, &standing, &open)?;
        let moves = matches!(outcome, Outcome::Moved { .. });
        self.keep_what_waits_for_answers(&seed, verb, ask, moves)
            .await?;
        let (mut next, by_whom) = match outcome {
            Outcome::Unchanged => (seed.clone(), None),
            Outcome::Moved {
                seed: next,
                by,
                displaced,
            } => (*next, displaced.map(|displaced| (displaced, by))),
        };
        if verb == Verb::Tend
            && let Some(claimant) = &ask.claimant
            && let Some(working) = self.live_session_of(claimant).await
            && (moves || working.as_str() != seed.last_execution_id.trim())
        {
            let execution = self.ensure_observed_execution(&working, tending).await?;
            next.last_execution_id = execution.session_id;
        }
        let cause = self.cause_of(ask).await;
        if !moves {
            return self.stay(protection, asked, seed, next, stamp, cause).await;
        }
        if next.status != seed.status {
            next.state_changed_at = golang::rfc3339_nano(self.clock.wall());
        }
        let mut change = SeedChange {
            author: ask.actor.clone(),
            cause: cause.clone(),
            ..SeedChange::default()
        };
        let notified = ask.directly_notified_session.trim();
        let lifecycle = SeedCause {
            session: cause.clone(),
            by: ask.actor.as_ref(),
            notified_session: ask.directly_notified_session.clone(),
            directly_notified: match notified.is_empty() {
                true => None,
                false => Some(self.party_of_session(notified).await),
            },
        };
        let occurrence =
            lifecycle_occurrence(verb, &next.id, !ask.suppress_notification, lifecycle)?;
        let mut detail = match asked.comment {
            "" => ask.reason.trim().to_string(),
            comment => comment.into(),
        };
        if let Some((displaced, by)) = &by_whom {
            let actor = ask.actor.as_ref();
            let audit = self.move_audit_body(&next, verb, actor, displaced, *by);
            detail = join_detail(&detail, &audit.await);
        }
        change.events.push(SeedEvent { occurrence, detail });
        if let (Some(condition), None) = (&seed.harvest_when, &next.harvest_when) {
            let cleared = HarvestWhenPayload {
                pull_request_id: condition.pull_request.clone(),
                caused_by_session_id: cause.clone(),
                caused_by: actor_text(ask.actor.as_ref()),
            };
            let cleared = HARVEST_WHEN_CLEARED.occur(&next.id, &cleared)?;
            change.events.push(cleared.into());
        }
        let after = read.map(|read| read.with_seed(&next, stamp));
        let plot = match &after {
            Some(after) => {
                self.note_what_a_close_leaves(after, &next, ask, &mut change)
                    .await?
            }
            None => None,
        };
        let written = self
            .write_seed_change_protected(protection, &next, stamp.rev, &change)
            .await?;
        let audit = written.entries.into_iter().rfind(|entry| {
            by_whom.is_some() && entry.seed_id == next.id && entry.kind == NOTE_KIND_MOVE
        });
        let plot_emptied = match (&after, &plot) {
            (Some(after), Some(plot)) => Some(
                self.seed_with_body(after, plot, after.stamp(&plot.id))
                    .await,
            ),
            _ => None,
        };
        let closed_asks = self.settle_move(roles, &seed, &next, verb, ask).await?;
        let mut ring_recipients = self.occurrence_recipients(change.occurrences()).await?;
        if let Some(plot) = &plot {
            ring_recipients.extend(self.seed_parties(&plot.id, &cause).await?);
            ring_recipients.sort();
            ring_recipients.dedup();
        }
        Ok(SeedMoved {
            moved: true,
            audit,
            plot_emptied,
            ring_recipients,
            closed_asks,
            ..SeedMoved::unmoved(next, written.stamp)
        })
    }

    async fn cause_of(&self, ask: &Ask) -> SessionID {
        match (ask.cause_session.trim(), &ask.actor) {
            ("", Some(actor)) => self.session_of_actor(actor).await.unwrap_or_default(),
            (cause, _) => cause.into(),
        }
    }

    /// A seed does not leave its tender while the tender still waits for an answer from the user.
    async fn keep_what_waits_for_answers(
        &self,
        seed: &Seed,
        verb: Verb,
        ask: &Ask,
        moves: bool,
    ) -> Result<()> {
        let asker = seed.tender.clone().map(Party::actor);
        let leaves = match verb {
            Verb::Harvest => ask.actor != Some(Actor::USER),
            Verb::Park | Verb::Replant => asker.is_some() && ask.actor == asker,
            _ => false,
        };
        match moves && leaves {
            true => {
                let refusing = self.refuse_release_with_open_asks(&seed.id, verb.as_str());
                Ok(refusing.await?)
            }
            false => Ok(()),
        }
    }

    /// The seed already is where the move would take it, so only what was said about it is kept.
    async fn stay(
        &self,
        protection: &ForegroundProtection,
        asked: &MoveAsked<'_>,
        seed: Seed,
        next: Seed,
        stamp: Stamp,
        cause: SessionID,
    ) -> Result<SeedMoved> {
        let ask = &asked.ask;
        let mut stays = SeedMoved::unmoved(next, stamp);
        if stays.seed.last_execution_id != seed.last_execution_id {
            let change = SeedChange {
                author: ask.actor.clone(),
                cause,
                ..SeedChange::default()
            };
            let written = self
                .write_seed_change_protected(protection, &stays.seed, stamp.rev, &change)
                .await?;
            stays.stamp = written.stamp;
        }
        let said = |body| NewNote {
            body,
            cause: ask.cause_session.clone(),
            ..NewNote::default()
        };
        let reason = ask.reason.trim();
        if !reason.is_empty() && reason != seed.reason {
            let note = self.append_seed_note(&seed.id, ask.actor.clone(), said(reason));
            stays.noted = Some(note.await?);
        }
        if !asked.comment.is_empty() {
            let note = self.append_seed_note(&seed.id, ask.actor.clone(), said(asked.comment));
            stays.comment = Some(note.await?);
        }
        Ok(stays)
    }

    /// Adds what a close means to the rest of the garden, and answers with the plot that it emptied.
    async fn note_what_a_close_leaves(
        &self,
        after: &GardenRead,
        next: &Seed,
        ask: &Ask,
        change: &mut SeedChange,
    ) -> Result<Option<Seed>> {
        let emptied = parent_of(next)
            .filter(|parent| open_children(after.seeds(), parent).is_empty())
            .and_then(|parent| after.seeds().iter().find(|seed| seed.id == parent));
        if !ask.suppress_notification {
            for freed in unblocks(after.seeds(), &next.id).iter() {
                let payload = UnblockedPayload {
                    blocker_seed_id: next.id.clone(),
                    caused_by_session_id: change.cause.clone(),
                    caused_by: actor_text(ask.actor.as_ref()),
                };
                change.events.push(SeedEvent {
                    occurrence: UNBLOCKED.occur(&freed.id, &payload)?,
                    detail: format!("{} {}", next.id, next.status),
                });
            }
        }
        let Some(plot) = emptied else {
            return Ok(None);
        };
        let closer = self.actor_name(ask.actor.as_ref()).await;
        change.entries.push(LogEntry {
            note: Note {
                seed: plot.id.clone(),
                kind: NOTE_KIND_NOTE.into(),
                body: format!(
                    "All child seeds under {} are closed; the last, {}, was {} by {closer}. The plot stays {}; close it or plan its next step.",
                    plot.id, next.id, next.status, plot.status
                ),
                author: ask.actor.clone(),
                ..Note::default()
            },
            attention_requested: true,
            cause: change.cause.clone(),
        });
        Ok(Some((**plot).clone()))
    }

    /// Ends what hung on the seed as it was before the move.
    async fn settle_move(
        &self,
        roles: &GardenRoles<'_>,
        before: &Seed,
        after: &Seed,
        verb: Verb,
        ask: &Ask,
    ) -> Result<Vec<SeedClosedAsk>> {
        self.queue_conversation_keep_if_reference_moved(before, after)
            .await;
        let mut asks = Vec::new();
        let succeeded = |but: &str, err: Error| {
            Error::Other(format!("{} succeeded, but {but}: {err}", verb.as_str()))
        };
        if closed(&after.status) {
            asks = self.close_seed_asks(after, ask.actor.as_ref()).await;
            let stopped = self.stop_seed_pull_request_watches(&after.id).await;
            stopped.map_err(|err| {
                succeeded("its pull request watches could not be stopped", err.into())
            })?;
        }
        let discarded = self.discard_all_ineligible_bells(roles).await;
        discarded
            .map_err(|err| succeeded("stale pending Garden updates could not be cleared", err))?;
        Ok(asks)
    }
}
