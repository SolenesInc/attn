use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::who::{Actor, Party};
use attn_garden::garden::{COLLECTION_DISPATCHES, Execution};
use attn_protocol::{ClosedDispatcher, Session, SessionID, SessionLedgerEntry};
use attn_rt::docstore;
use attn_rt::docstore::{DocError, Document};

use crate::prelude::*;
use attnd_base::garden::dispatches::active_crown;
use attnd_base::garden::parties::{Parties, wait_of};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::garden::dispatches::Dispatches;

#[methods]
impl Dispatches {
    fn hold(&mut self, doc: &Document) {
        let Ok(dispatch) = Execution::decode(doc.body.as_bytes()) else {
            return;
        };
        let id = SessionID::new(&doc.id);
        let crown = active_crown(&dispatch);
        if !crown.is_empty() {
            self.crowns.insert(id.clone(), crown.into());
        }
        if dispatch.from_chief {
            self.from_chief.insert(id.clone());
        }
        if let Some(dispatcher) = dispatch.dispatcher {
            self.dispatchers.insert(id, dispatcher);
        }
    }

    fn forget(&mut self, id: &str) {
        self.crowns.remove(id);
        self.dispatchers.remove(id);
        self.from_chief.remove(id);
    }
}

/// What sits above a session in its delegation chain.
#[derive(Debug, Default)]
pub struct ChainAbove {
    pub dispatcher: Option<SessionID>,
    pub closed: Option<Vec<ClosedDispatcher>>,
}

#[methods]
impl Daemon {
    /// Says on each session which seed it works at and who sent it.
    pub async fn show_dispatches(&self, sessions: &mut [Session]) {
        let dispatches = self.dispatches().await;
        let ids: Vec<SessionID> = sessions.iter().map(|session| session.id.clone()).collect();
        let started = self.store.sessions_started_by(&ids).await;
        let sent = |session: &Session| {
            dispatches.dispatchers.contains_key(&session.id) || started.contains_key(&session.id)
        };
        let parties = match sessions.iter().any(sent) {
            true => self.parties_now().await,
            false => Parties::default(),
        };
        for session in sessions {
            self.show_dispatch(session, &dispatches, &started, &parties)
                .await;
        }
    }

    async fn show_dispatch(
        &self,
        session: &mut Session,
        dispatches: &Dispatches,
        started: &HashMap<SessionID, SessionID>,
        parties: &Parties,
    ) {
        let dispatcher = dispatches
            .dispatchers
            .get(&session.id)
            .cloned()
            .or_else(|| {
                started
                    .get(&session.id)
                    .map(|parent| Party::session(parent.as_str()).actor())
            });
        let crown = dispatches.crowns.get(&session.id);
        session.delegated_from_chief = dispatches.from_chief.contains(&session.id).then_some(true);
        session.seed_id = None;
        if let Some(crown) = crown {
            let seed = self.read_seed(crown).await;
            let owned = seed.is_ok_and(|(seed, _)| seed.profile_id == session.profile_id);
            session.seed_id = owned.then(|| crown.clone());
        }
        if crown.is_some() && session.seed_id.is_none() {
            session.dispatcher = None;
            session.dispatcher_session_id = None;
            session.closed_dispatchers = None;
            session.delegated_from_chief = None;
            return;
        }
        let above = self
            .chain_above(dispatcher.as_ref(), dispatches, parties)
            .await;
        session.dispatcher = dispatcher
            .as_ref()
            .map(|dispatcher| parties.actor(Some(dispatcher)));
        session.dispatcher_session_id = above.dispatcher;
        session.closed_dispatchers = above.closed;
    }

    pub(crate) async fn parent_actor(&self, id: &str, dispatches: &Dispatches) -> Option<Actor> {
        if let Some(dispatcher) = dispatches.dispatchers.get(id) {
            return Some(dispatcher.clone());
        }
        let started_by = self.store.session_started_by(id).await;
        (!started_by.is_empty()).then(|| Party::session(started_by.as_str()).actor())
    }

    /// The live delegates and the live session that sent each.
    pub async fn live_delegate_dispatchers(&self) -> HashMap<SessionID, SessionID> {
        let open = self
            .store
            .across_profiles("live delegate map reads open sessions across all profiles")
            .sessions("")
            .await;
        let open_ids: HashSet<SessionID> = open.iter().map(|s| s.id.clone()).collect();
        let dispatches = self.dispatches().await;
        let mut live = HashMap::new();
        for (delegate, actor) in &dispatches.dispatchers {
            if open_ids.contains(delegate)
                && let Some(dispatcher) = self.session_of_actor(actor).await
            {
                live.insert(delegate.clone(), dispatcher);
            }
        }
        let ids: Vec<SessionID> = open.into_iter().map(|s| s.id).collect();
        for (child, parent) in self.store.sessions_started_by(&ids).await {
            if !live.contains_key(&child) && open_ids.contains(&parent) {
                live.insert(child, parent);
            }
        }
        live
    }

    /// The open sessions that a session sent, or that a delegate of it sent.
    pub async fn delegates_below(&self, dispatcher: &str) -> Vec<SessionID> {
        let dispatches = self.dispatches().await;
        let open = self
            .store
            .across_profiles("delegate tree lookup scans open sessions by dispatcher id")
            .sessions("")
            .await;
        let ids: Vec<SessionID> = open.iter().map(|session| session.id.clone()).collect();
        let open_started = self.store.sessions_started_by(&ids).await;
        let open_ids: HashSet<SessionID> = ids.into_iter().collect();
        let mut below = Vec::new();
        for session in open {
            if self
                .has_ancestor(
                    session.id.as_str(),
                    dispatcher,
                    &dispatches,
                    &open_ids,
                    &open_started,
                )
                .await
            {
                below.push(session.id);
            }
        }
        below
    }

    async fn has_ancestor(
        &self,
        session: &str,
        ancestor: &str,
        dispatches: &Dispatches,
        open_ids: &HashSet<SessionID>,
        open_started: &HashMap<SessionID, SessionID>,
    ) -> bool {
        let mut seen = HashSet::from([SessionID::new(session)]);
        let mut current = SessionID::new(session);
        loop {
            let parent = if let Some(actor) = dispatches.dispatchers.get(&current) {
                actor
                    .party()
                    .and_then(|party| party.as_session().map(SessionID::new))
            } else if let Some(parent) = open_started.get(&current) {
                Some(parent.clone())
            } else if open_ids.contains(&current) {
                None
            } else {
                let parent = self.store.session_started_by(current.as_str()).await;
                (!parent.is_empty()).then_some(parent)
            };
            let Some(parent) = parent else {
                return false;
            };
            if parent.as_str() == ancestor {
                return true;
            }
            if !seen.insert(parent.clone()) {
                return false;
            }
            current = parent;
        }
    }

    pub async fn dispatches(&self) -> Arc<Dispatches> {
        self.remembered_dispatches().await.unwrap_or_else(|err| {
            if !matches!(err, DocError::Undeclared { .. }) {
                self.logf(&format!(
                    "garden: reading dispatch records for broadcast: {err}"
                ));
            }
            Arc::default()
        })
    }

    async fn remembered_dispatches(&self) -> docstore::Result<Arc<Dispatches>> {
        let of = &self.garden_collection(COLLECTION_DISPATCHES).await?;
        let read = || async {
            let mut out = Dispatches::default();
            for doc in self.documents.all(of).await? {
                out.hold(&doc);
            }
            Ok(Arc::new(out))
        };
        let refresh = |previous: Arc<Dispatches>, written: Vec<String>| async move {
            let mut out = (*previous).clone();
            for id in written {
                out.forget(&id);
                if let Some(doc) = self.documents.get(of, &id).await? {
                    out.hold(&doc);
                }
            }
            Ok(Arc::new(out))
        };
        self.documents
            .remember(&self.garden.dispatches, of, read, refresh)
            .await
    }

    /// The closed session that a party names, when the ledger knows when it closed.
    pub async fn closed_session_of(
        &self,
        parties: &Parties,
        party: &Party,
    ) -> Option<SessionLedgerEntry> {
        let id = party.as_session().filter(|id| !parties.is_open(id))?;
        let entry = self
            .store
            .across_profiles("closed party lookup reads session ledger entry by id")
            .session_ledger_entry(id)
            .await?;
        let closed_at = entry.closed_at.as_deref().unwrap_or_default();
        (!closed_at.is_empty()).then_some(entry)
    }

    async fn is_waiting_tender(&self, parties: &Parties, party: &Party) -> bool {
        for (seed_id, row) in &parties.waits {
            if !row.open() || row.tender.as_ref() != Some(party) {
                continue;
            }
            let seed = self.read_seed(seed_id).await;
            if seed.is_ok_and(|(seed, _)| wait_of(&seed, row).is_some()) {
                return self.closed_session_of(parties, party).await.is_some();
            }
        }
        false
    }

    /// The session of a dispatcher that still counts, and its ledger entry when it is closed.
    async fn dispatcher_session(
        &self,
        dispatcher: Option<&Actor>,
        parties: &Parties,
    ) -> Option<(SessionID, Option<SessionLedgerEntry>)> {
        let dispatcher = dispatcher?;
        if let Some(live) = self.session_of_actor(dispatcher).await {
            return Some((live, None));
        }
        let party = dispatcher.party()?;
        let id = SessionID::new(party.as_session()?);
        if self.is_waiting_tender(parties, &party).await {
            return Some((id, None));
        }
        let entry = self.closed_session_of(parties, &party).await?;
        Some((id, Some(entry)))
    }

    pub async fn chain_above(
        &self,
        dispatcher: Option<&Actor>,
        dispatches: &Dispatches,
        parties: &Parties,
    ) -> ChainAbove {
        let Some((first, mut entry)) = self.dispatcher_session(dispatcher, parties).await else {
            return ChainAbove::default();
        };
        let mut closed: Vec<ClosedDispatcher> = Vec::new();
        while let Some(at) = entry.take() {
            if closed.iter().any(|link| link.entry.id == at.id) {
                break;
            }
            let role = self.store.session_delegation_role(&at.id).await;
            let role = role.unwrap_or_else(|err| {
                self.logf(&format!(
                    "garden: read the delegation role of closed dispatcher {}: {err}",
                    at.id
                ));
                None
            });
            let above = self.parent_actor(at.id.as_str(), dispatches).await;
            let next = self.dispatcher_session(above.as_ref(), parties).await;
            let (next, next_entry) = next.unzip();
            closed.push(ClosedDispatcher {
                delegation_role: role,
                dispatcher: above.as_ref().map(|above| parties.actor(Some(above))),
                dispatcher_session_id: next,
                entry: at,
            });
            entry = next_entry.flatten();
        }
        ChainAbove {
            dispatcher: Some(first),
            closed: Some(closed).filter(|closed| !closed.is_empty()),
        }
    }
}
