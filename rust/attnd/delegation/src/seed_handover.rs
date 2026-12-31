use attn_foundation::command::{HandlerError, refuse};
use attn_foundation::who::Party;
use attn_garden::garden::{
    COLLECTION_DISPATCHES, COLLECTION_SEEDS, Execution, Note, PriorClaim, Seed, closed,
};
use attn_protocol::SessionID;
use attn_protocol::go_values::{NOTE_KIND_HANDOFF, REFUSAL_CONFLICT, REFUSAL_WRONG_STATE};
use attn_rt::docstore::{EXPECT_ABSENT, Write};

use crate::delegate_request::{DelegationLaunch, said};
use crate::delegate_seed::{Binding, Delegate};
use crate::prelude::*;
use attnd_base::garden::dispatches::active_crown;
use attnd_base::garden::executions::merge as merge_execution;
use attnd_base::garden::log::{LogEntry, put};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Whether a handover that an operation asks for is done already.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Handover {
    ToBind,
    Bound,
}

#[methods]
impl Daemon {
    /// Whether an earlier run of the operation sent the session to the seed.
    pub async fn sent_to_seed(&self, operation_id: &str, session: &str, seed_id: &str) -> bool {
        let sent = self.garden_dispatch(session).await;
        sent.is_some_and(|dispatch| {
            dispatch.operation_id.trim() == operation_id.trim()
                && active_crown(&dispatch) == seed_id.trim()
        })
    }

    /// Whether an earlier run of the operation gave the seed to the session.
    pub async fn handover_already_bound(
        &self,
        operation_id: &str,
        session: &str,
        seed_id: &str,
    ) -> bool {
        if !self.sent_to_seed(operation_id, session, seed_id).await {
            return false;
        }
        let seed = self.read_seed(seed_id).await;
        seed.is_ok_and(|(seed, _)| {
            seed.tender == Some(Party::session(session))
                && seed.last_execution_id.as_str() == session
        })
    }

    /// Refuses a handover that cannot be done, before anything starts for it. None for a launch that hands nothing over.
    pub async fn prepare_seed_handover(
        &self,
        launch: &DelegationLaunch,
        operation_id: &str,
        session: &SessionID,
    ) -> Result<Option<Handover>, HandlerError> {
        let Some(request) = &launch.handover else {
            return Ok(None);
        };
        if operation_id.trim().is_empty() {
            return Err("seed Handover requires a durable delegation operation".into());
        }
        let (seed, stamp) = self.read_seed(&request.seed_id).await?;
        if self
            .handover_already_bound(operation_id, session.as_str(), &request.seed_id)
            .await
        {
            return Ok(Some(Handover::Bound));
        }
        if !launch.authorization().is_empty() {
            self.check_seed_standing(&seed, launch.by.as_ref(), "set its authorization")
                .await?;
        }
        let id = &seed.id;
        if closed(&seed.status) {
            let status = &seed.status;
            let why = format!("{id} is {status}; replant it before handing it over");
            return Err(refuse(REFUSAL_WRONG_STATE, why).into());
        }
        if stamp.rev != request.expected_rev {
            let why =
                format!("{id} changed since you opened it; refresh it before handing it over");
            return Err(refuse(REFUSAL_CONFLICT, why).into());
        }
        Ok(Some(Handover::ToBind))
    }

    /// Moves the seed from its tender to the delegate, with the handoff note, in one step.
    pub async fn bind_seed_handover(
        &self,
        launch: &DelegationLaunch,
        delegate: Delegate<'_>,
    ) -> Result<(), HandlerError> {
        let session = delegate.session;
        let Some(request) = &launch.handover else {
            return Err("missing Handover request".into());
        };
        if self
            .handover_already_bound(delegate.operation_id, session.as_str(), &request.seed_id)
            .await
        {
            return Ok(());
        }
        let (seed, stamp) = self.read_seed(&request.seed_id).await?;
        let id = seed.id.clone();
        let changed = format!(
            "{id} changed while the new worker was starting; refresh it before handing it over"
        );
        if stamp.rev != request.expected_rev {
            return Err(refuse(REFUSAL_CONFLICT, changed).into());
        }
        if closed(&seed.status) {
            let status = &seed.status;
            let why = format!("{id} became {status} while the new worker was starting");
            return Err(refuse(REFUSAL_CONFLICT, why).into());
        }
        let unclaimed = Seed {
            tender: None,
            ..seed.clone()
        };
        let next = self.tended_by_delegate(&unclaimed, session).await?;
        let detail = format!("handed over to {session}");
        let mut change = self.delegate_tends(&id, &delegate, detail)?;
        let handoff = said(&request.handoff);
        if !handoff.is_empty() {
            change.entries.push(LogEntry {
                note: Note {
                    id: said(&request.note_id).into(),
                    seed: id.clone(),
                    kind: NOTE_KIND_HANDOFF.into(),
                    body: handoff.into(),
                    author: launch.by.clone(),
                    ..Note::default()
                },
                attention_requested: false,
                cause: SessionID::new(delegate.source.trim()),
            });
        }
        let log = change.log()?;
        let dispatcher = self
            .delegation_dispatcher(delegate.source, delegate.by)
            .await;
        let sent = Execution {
            crown: id.clone(),
            superseded_by: SessionID::default(),
            dispatcher: dispatcher.clone(),
            from_chief: delegate.from_chief,
            operation_id: delegate.operation_id.into(),
            prior_claim: Some(PriorClaim::of(&seed)),
            ..delegate.observed.clone()
        };
        let mut writes = vec![put(COLLECTION_SEEDS, &id, next.encode()?, Some(stamp.rev))];
        writes.extend(self.handover_dispatches(&seed, session, sent).await?);
        writes.extend(log.writes);
        let binding = Binding {
            seed_id: id,
            delegate: Party::session(session.as_str()),
            dispatcher,
            writes,
            events: log.events,
        };
        self.commit_binding(binding, |_| changed).await?;
        self.queue_conversation_keep_if_reference_moved(&seed, &next)
            .await;
        Ok(())
    }

    /// The record of the new delegate, and that of the one before it, which the new one supersedes.
    async fn handover_dispatches(
        &self,
        seed: &Seed,
        session: &SessionID,
        sent: Execution,
    ) -> Result<Vec<Write>, HandlerError> {
        let known = self.dispatch_document(session.as_str()).await?;
        let expected = known.as_ref().map_or(EXPECT_ABSENT, |(_, stamp)| stamp.rev);
        let known = known.map(|(known, _)| known).unwrap_or_default();
        let crown = active_crown(&known);
        if !crown.is_empty() && crown != seed.id {
            return Err(format!("handed-over session {session} already reports to {crown}").into());
        }
        let owner = known.operation_id.trim();
        if !owner.is_empty() && owner != sent.operation_id {
            return Err(
                format!("handed-over session {session} belongs to another operation").into(),
            );
        }
        let record = Execution {
            crown: sent.crown.clone(),
            superseded_by: SessionID::default(),
            dispatcher: sent.dispatcher.clone(),
            from_chief: sent.from_chief,
            operation_id: sent.operation_id.clone(),
            prior_claim: sent.prior_claim.clone(),
            ..merge_execution(&known, &sent)
        };
        let mut writes = vec![put(
            COLLECTION_DISPATCHES,
            session.as_str(),
            record.encode()?,
            Some(expected),
        )];
        let previous = SessionID::new(seed.last_execution_id.as_str().trim());
        if !previous.is_empty()
            && previous != *session
            && let Some((superseded, stamp)) = self.dispatch_document(previous.as_str()).await?
            && active_crown(&superseded) == seed.id
        {
            let superseded = Execution {
                superseded_by: session.clone(),
                ..superseded
            };
            let body = superseded.encode()?;
            writes.push(put(
                COLLECTION_DISPATCHES,
                previous.as_str(),
                body,
                Some(stamp.rev),
            ));
        }
        Ok(writes)
    }
}
