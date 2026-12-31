use attn_foundation::command::HandlerError;
use attn_foundation::who::{Actor, Party};
use attn_garden::garden::{
    Ask, COLLECTION_DISPATCHES, COLLECTION_SEEDS, Edge, Execution, Outcome, PriorClaim, Seed, Verb,
    closed, step_slug, transition, validate_plant,
};
use attn_git::worktree_maintenance::ForegroundProtection;
use attn_protocol::SessionID;
use attn_protocol::go_values::{EDGE_PART_OF, STATUS_PLANTED};
use attn_rt::bus::Event;
use attn_rt::docstore::{DocError, EXPECT_ABSENT, Write};
use attn_rt::golang;
use attn_store::SeedWatch;

use crate::delegate_request::DelegationLaunch;
use crate::prelude::*;
use attnd_base::delegation::delegation_operation::accepted_profile;
use attnd_base::garden::dispatches::active_crown;
use attnd_base::garden::log::{SeedCause, SeedChange, SeedEvent, lifecycle_occurrence, put};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// The session that a delegation starts, and how it is written down.
pub struct Delegate<'a> {
    pub session: &'a SessionID,
    pub operation_id: &'a str,
    pub source: &'a str,
    pub by: Option<&'a Actor>,
    pub profile_id: &'a str,
    pub from_chief: bool,
    pub observed: Execution,
}

/// What binds a session to a seed: the documents, who hears of the seed, and the events.
pub struct Binding {
    pub seed_id: String,
    pub delegate: Party,
    pub dispatcher: Option<Actor>,
    pub writes: Vec<Write>,
    pub events: Vec<Event>,
}

#[methods]
impl Daemon {
    /// Who a delegation reports to: the source session, else whoever asked for it.
    pub async fn delegation_dispatcher(&self, source: &str, by: Option<&Actor>) -> Option<Actor> {
        match source.trim() {
            "" => by.cloned(),
            source => Some(self.party_of_session(source).await.actor()),
        }
    }

    /// Plants the seed of a new assignment, unless an earlier run of the operation planted it.
    pub async fn plant_delegated_brief(
        &self,
        protection: &ForegroundProtection,
        launch: &DelegationLaunch,
    ) -> Result<(), HandlerError> {
        if !launch.is_new() {
            return Ok(());
        }
        let id = launch.seed_id.trim();
        if id.is_empty() {
            return Err("new delegation seed identity was not reserved".into());
        }
        let seeds = self.garden_collection(COLLECTION_SEEDS).await?;
        if self.documents.get(&seeds, id).await?.is_some() {
            return Ok(());
        }
        let title = match launch.seed_title.trim() {
            "" => "delegated work",
            title => title,
        };
        let brief = launch.brief.trim();
        validate_plant(title, brief)?;
        let mut seed = Seed {
            profile_id: accepted_profile(&launch.request).into(),
            id: id.into(),
            title: title.into(),
            status: STATUS_PLANTED.into(),
            step_slug: step_slug(title),
            planter: launch.by.clone(),
            ..Seed::default()
        };
        match launch.parent_seed_id.trim() {
            "" => seed.bed_id = self.bed_of_launch(&seed, launch).await?,
            parent => seed.edges.push(Edge {
                kind: EDGE_PART_OF.into(),
                to: parent.into(),
            }),
        }
        let (seeds, bodies) = (&mut [seed], [brief.to_string()]);
        self.plant_seeds_protected(protection, seeds, &bodies)
            .await?;
        Ok(())
    }

    async fn bed_of_launch(
        &self,
        seed: &Seed,
        launch: &DelegationLaunch,
    ) -> Result<String, HandlerError> {
        let profile = self.seed_birth_profile(seed).await?;
        let Some(host) = &launch.request.host else {
            return Ok(String::new());
        };
        let repo = match launch.inspection.main_repo.trim() {
            "" if self.is_here(host) => {
                let cwd = attn_git::checkout::LocalPath::saved_here(
                    &launch.inspection.cwd.trimmed(),
                    "is_here confirmed launch host is this machine",
                );
                self.place(host, cwd.as_str()).await
            }
            "" => attnd_base::garden::places::Place {
                machine: self.machine_id_of(host),
                path: match launch.inspection.cwd.trimmed() {
                    cwd if cwd.is_empty() => String::new(),
                    cwd => attn_rt::golang::filepath::clean(cwd.as_unverified_str()),
                },
            },
            repo => self.place(host, repo).await,
        };
        Ok(self.bed_of_repo(&profile, &repo).await)
    }

    /// Lets whoever delegated hear of the seed.
    pub async fn watch_delegated_seed(
        &self,
        launch: &DelegationLaunch,
    ) -> Result<(), HandlerError> {
        let dispatcher = self.delegation_dispatcher(launch.source(), launch.by.as_ref());
        let Some(party) = dispatcher.await.and_then(|dispatcher| dispatcher.party()) else {
            return Ok(());
        };
        let _roles = self.lock_garden_roles().await;
        let now = self.clock.wall();
        self.store
            .set_garden_seed_watch(&party, launch.seed_id.trim(), true, now)
            .await?;
        Ok(())
    }

    /// The seed as the delegate tends it, with nothing written yet.
    pub async fn tended_by_delegate(
        &self,
        seed: &Seed,
        session: &SessionID,
    ) -> Result<Seed, HandlerError> {
        let delegate = Party::session(session.as_str());
        let ask = Ask {
            actor: Some(delegate.clone().actor()),
            claimant: Some(delegate),
            ..Ask::default()
        };
        let standing = self.standing_on(seed, ask.actor.as_ref(), true).await;
        let mut next = match transition(seed, Verb::Tend, &ask, &standing, &[])? {
            Outcome::Unchanged => seed.clone(),
            Outcome::Moved { seed, .. } => *seed,
        };
        if next.status != seed.status {
            next.state_changed_at = golang::rfc3339_nano(self.clock.wall());
        }
        next.last_execution_id = session.clone();
        Ok(next)
    }

    /// The event that a delegate tends a seed, for the change that says it.
    pub fn delegate_tends(
        &self,
        seed_id: &str,
        delegate: &Delegate<'_>,
        detail: String,
    ) -> Result<SeedChange, HandlerError> {
        let cause = SeedCause {
            session: SessionID::new(delegate.source.trim()),
            by: delegate.by,
            notified_session: delegate.session.clone(),
            directly_notified: Some(Party::session(delegate.session.as_str())),
        };
        let occurrence = lifecycle_occurrence(Verb::Tend, seed_id, true, cause)?;
        Ok(SeedChange {
            author: delegate.by.cloned(),
            cause: SessionID::new(delegate.source.trim()),
            events: vec![SeedEvent { occurrence, detail }],
            ..SeedChange::default()
        })
    }

    /// Writes a binding in one step. `moved` says what a document that changed meanwhile means.
    pub async fn commit_binding(
        &self,
        binding: Binding,
        moved: impl FnOnce(&DocError) -> String,
    ) -> Result<(), HandlerError> {
        let Binding {
            seed_id, delegate, ..
        } = binding;
        let above = binding.dispatcher.and_then(|dispatcher| dispatcher.party());
        let watchers = [Some(delegate.clone()), above].into_iter().flatten();
        let watches = watchers.map(|watcher| SeedWatch {
            watcher,
            seed_id: seed_id.clone(),
        });
        let watches = watches.collect();
        let roles = self.lock_garden_roles().await;
        let committed = self
            .store
            .commit_garden_dispatch_writes_with_events(
                binding.writes,
                &seed_id,
                Some(delegate),
                watches,
                binding.events,
                self.clock.wall(),
            )
            .await;
        match committed {
            Ok(_) => self.discard_all_ineligible_bells(&roles).await?,
            Err(err @ DocError::Conflict(_)) => return Err(moved(&err).into()),
            Err(err) => return Err(err.into()),
        }
        drop(roles);
        self.announce_garden_commit().await;
        Ok(())
    }

    /// Gives the seed to the delegate, and records which operation sent it there. A second run for the same operation
    /// changes nothing.
    pub async fn tend_delegated_seed(
        &self,
        seed_id: &str,
        delegate: Delegate<'_>,
    ) -> Result<(), HandlerError> {
        let session = delegate.session;
        let operation = delegate.operation_id.trim();
        if let Some(dispatch) = self.garden_dispatch(session.as_str()).await
            && !active_crown(&dispatch).is_empty()
        {
            let bound = active_crown(&dispatch);
            self.require_seed_in_profile(bound, delegate.profile_id, false)
                .await?;
            if delegate.operation_id.is_empty() || dispatch.operation_id.trim() == operation {
                return Ok(());
            }
            let why = "is already bound by another delegation operation";
            return Err(format!("session {session} {why}").into());
        }
        let (mut seed, stamp) = self.read_seed(seed_id).await?;
        let id = seed.id.clone();
        if closed(&seed.status) {
            let status = &seed.status;
            return Err(format!("{id} is {status}; replant it before delegating").into());
        }
        if let Some(tender) = &seed.tender
            && self.parties_now().await.claim_holds(&seed)
        {
            let tender = self.party_name(tender).await;
            return Err(
                format!("seed {id} is claimed by {tender}; use --handover to transfer it").into(),
            );
        }
        seed.profile_id = self.seed_birth_profile(&seed).await?;
        let next = self.tended_by_delegate(&seed, session).await?;
        let dispatcher = self
            .delegation_dispatcher(delegate.source, delegate.by)
            .await;
        let dispatch = Execution {
            prior_claim: Some(PriorClaim::of(&seed)),
            crown: id.clone(),
            dispatcher: dispatcher.clone(),
            from_chief: delegate.from_chief,
            operation_id: operation.into(),
            ..delegate.observed.clone()
        };
        let detail = format!("delegated to {session}");
        let log = self.delegate_tends(&id, &delegate, detail)?.log()?;
        let mut writes = vec![
            put(COLLECTION_SEEDS, &id, next.encode()?, Some(stamp.rev)),
            put(
                COLLECTION_DISPATCHES,
                session.as_str(),
                dispatch.encode()?,
                Some(EXPECT_ABSENT),
            ),
        ];
        writes.extend(log.writes);
        let binding = Binding {
            seed_id: id,
            delegate: Party::session(session.as_str()),
            dispatcher,
            writes,
            events: log.events,
        };
        self.commit_binding(binding, |err| {
            format!("seed or dispatch changed while binding delegation: {err}")
        })
        .await?;
        self.queue_conversation_keep_if_reference_moved(&seed, &next)
            .await;
        Ok(())
    }

    /// Puts the seed of a delegate that never got a session back as it was before the delegation.
    pub async fn restore_claim_of_dropped_delegate(
        &self,
        session: &SessionID,
        replaced_words: &str,
    ) -> Result<(), HandlerError> {
        if session.is_empty()
            || self
                .store
                .across_profiles("dropped delegate claim restore checks whether session exists")
                .session(session.as_str())
                .await
                .is_some()
        {
            return Ok(());
        }
        let Some((dispatch, dispatch_stamp)) = self.dispatch_document(session.as_str()).await?
        else {
            return Ok(());
        };
        let crown = active_crown(&dispatch);
        let Some(prior) = dispatch.prior_claim.clone().filter(|_| !crown.is_empty()) else {
            return Ok(());
        };
        let (seed, stamp) = self.read_seed(crown).await?;
        let id = seed.id.clone();
        let tends = seed.tender == Some(Party::session(session.as_str()));
        if !tends || seed.last_execution_id != *session {
            return Err(format!(
                "{id} changed after {session}'s tend, so its claim stays as it is"
            )
            .into());
        }
        let previous = SessionID::new(prior.last_execution_id.as_str().trim());
        let earlier = prior.authorization.clone();
        let mut restored = prior.restore(seed.clone());
        if let Some(now) = &seed.authorization
            && !replaced_words.is_empty()
            && now.text == replaced_words
        {
            restored.authorization = earlier;
        }
        let dispatched = Execution {
            crown: String::new(),
            prior_claim: None,
            ..dispatch
        };
        let mut writes = vec![
            put(COLLECTION_SEEDS, &id, restored.encode()?, Some(stamp.rev)),
            put(
                COLLECTION_DISPATCHES,
                session.as_str(),
                dispatched.encode()?,
                Some(dispatch_stamp.rev),
            ),
        ];
        if !previous.is_empty()
            && previous != *session
            && let Some((superseded, stamp)) = self.dispatch_document(previous.as_str()).await?
            && superseded.superseded_by == *session
        {
            let superseded = Execution {
                superseded_by: SessionID::default(),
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
        let committed = self.documents.commit_all(writes, self.clock.wall()).await;
        committed.map_err(|err| format!("put back the claim on {id}: {err}"))?;
        self.announce_committed().await;
        self.queue_conversation_keep_if_reference_moved(&seed, &restored)
            .await;
        Ok(())
    }
}
