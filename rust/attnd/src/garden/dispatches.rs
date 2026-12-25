use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::who::{Actor, Party};
use attn_garden::garden::{COLLECTION_DISPATCHES, Execution};
use attn_protocol::{ClosedDispatcher, Session, SessionID, SessionLedgerEntry};
use attn_rt::docstore::{self, DocError, Document};

use super::parties::{Parties, wait_of};
use crate::daemon::Daemon;

/// What the dispatch records say of the sessions they are about.
#[derive(Debug, Clone, Default)]
pub struct Dispatches {
    pub crowns: HashMap<SessionID, String>,
    pub dispatchers: HashMap<SessionID, Actor>,
    pub from_chief: HashSet<SessionID>,
}

/// The seed that a session was sent to and still works at, or the empty string.
pub fn active_crown(dispatch: &Execution) -> &str {
    match dispatch.superseded_by.trim() {
        "" => dispatch.crown.trim(),
        _ => "",
    }
}

impl Dispatches {
    fn hold(&mut self, doc: &Document) {
        let Ok(dispatch) = Execution::decode(doc.body.as_bytes()) else {
            return;
        };
        let id = SessionID::from(&doc.id[..]);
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

    fn above(&self, session: &str) -> Option<SessionID> {
        let party = self.dispatchers.get(session)?.party()?;
        party.as_session().map(SessionID::from)
    }

    /// The sessions above a delegate, with its own dispatcher first.
    pub fn chain(&self, delegate: &str) -> Vec<SessionID> {
        let mut chain: Vec<SessionID> = Vec::new();
        let mut next = self.above(delegate);
        while let Some(above) = next {
            if above == delegate || chain.contains(&above) {
                break;
            }
            next = self.above(&above);
            chain.push(above);
        }
        chain
    }

    /// The first session of the delegation chain that a session is in, which is itself when nobody sent it.
    #[expect(dead_code, reason = "delegations are not converted")]
    pub fn root(&self, session: &str) -> SessionID {
        let last = self.chain(session).pop();
        last.unwrap_or_else(|| session.into())
    }
}

/// What sits above a session in its delegation chain.
#[derive(Debug, Default)]
pub struct ChainAbove {
    pub dispatcher: Option<SessionID>,
    pub closed: Option<Vec<ClosedDispatcher>>,
}

impl Daemon {
    /// Says on each session which seed it works at and who sent it.
    pub async fn show_dispatches(&self, sessions: &mut [Session]) {
        let dispatches = self.dispatches().await;
        let sent = |session: &Session| dispatches.dispatchers.contains_key(&session.id);
        let parties = match sessions.iter().any(sent) {
            true => self.parties_now().await,
            false => Parties::default(),
        };
        for session in sessions {
            self.show_dispatch(session, &dispatches, &parties).await;
        }
    }

    async fn show_dispatch(
        &self,
        session: &mut Session,
        dispatches: &Dispatches,
        parties: &Parties,
    ) {
        let dispatcher = dispatches.dispatchers.get(&session.id);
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
        let above = self.chain_above(dispatcher, dispatches, parties).await;
        session.dispatcher = dispatcher.map(|dispatcher| parties.actor(Some(dispatcher)));
        session.dispatcher_session_id = above.dispatcher;
        session.closed_dispatchers = above.closed;
    }

    /// The live delegates and the live session that sent each.
    pub async fn live_delegate_dispatchers(&self) -> HashMap<SessionID, SessionID> {
        let mut live = HashMap::new();
        for (delegate, actor) in &self.dispatches().await.dispatchers {
            if let Some(dispatcher) = self.session_of_actor(actor).await
                && self.store.session(delegate).await.is_some()
            {
                live.insert(delegate.clone(), dispatcher);
            }
        }
        live
    }

    /// The open sessions that a session sent, or that a delegate of it sent.
    pub async fn delegates_below(&self, dispatcher: &str) -> Vec<SessionID> {
        let dispatches = self.dispatches().await;
        let open = self.store.sessions("").await.into_iter();
        let below = open.filter(|session| {
            let chain = dispatches.chain(&session.id);
            chain.iter().any(|above| **above == *dispatcher)
        });
        below.map(|session| session.id).collect()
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
        let entry = self.store.session_ledger_entry(id).await?;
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
        let id = SessionID::from(party.as_session()?);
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
            let above = dispatches.dispatchers.get(&at.id);
            let next = self.dispatcher_session(above, parties).await;
            let (next, next_entry) = next.unzip();
            closed.push(ClosedDispatcher {
                delegation_role: role,
                dispatcher: above.map(|above| parties.actor(Some(above))),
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
