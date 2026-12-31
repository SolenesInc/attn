use std::collections::{HashMap, HashSet};
use std::time::Duration;

use attn_foundation::sessionref;
use attn_garden::crew;
use attn_garden::garden::Claim;
use attn_protocol::{SessionKind, SessionState};
use attn_store::{SeedWait, SessionClaim, StoreError};

use crate::prelude::*;
use attnd_base::crew::members::{Roster, undeclared};
use attnd_base::garden::parties::{MemberParty, Parties, SessionParty, ViewLiveness};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const ENDED_WAIT_SHOWN_FOR: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, Default)]
pub struct WorkerLiveness {
    pub showing: HashSet<String>,
    pub views: HashMap<String, ViewLiveness>,
    pub closing: HashSet<String>,
    pub launching: HashSet<String>,
    pub starting: bool,
}

/// For a session that is open and neither closing nor launching.
fn runtime_live(claim: &SessionClaim, state: &SessionState, workers: &WorkerLiveness) -> bool {
    if *state == SessionState::Recoverable {
        return false;
    }
    let view = workers.views.get(claim.id.as_str()).map(|view| view.live);
    if !claim.host.is_empty() {
        return view.unwrap_or(claim.runtime_live);
    }
    if claim.kind == SessionKind::Chat {
        return view.unwrap_or(true);
    }
    workers.showing.contains(claim.id.as_str())
}

pub fn session_claim(claim: &SessionClaim, workers: &WorkerLiveness) -> Claim {
    if claim.reserved {
        return Claim::Held;
    }
    let launching = claim.has_launch || workers.launching.contains(claim.id.as_str());
    if !claim.open || workers.closing.contains(claim.id.as_str()) || launching {
        return Claim::Lapsed;
    }
    if !claim.launch_intent {
        return Claim::Held;
    }
    let viewed = workers.views.get(claim.id.as_str()).map(|view| &view.state);
    let state = viewed
        .filter(|state| !state.is_empty())
        .unwrap_or(&claim.state);
    let local_terminal = claim.host.is_empty() && claim.kind != SessionKind::Chat;
    if runtime_live(claim, state, workers) {
        Claim::Held
    } else if workers.starting && local_terminal && *state != SessionState::Recoverable {
        Claim::Unknown
    } else {
        Claim::Lapsed
    }
}

#[methods]
impl Parties {
    pub fn is_open(&self, id: &str) -> bool {
        self.session(id).is_some_and(|session| session.open)
    }

    pub fn any_open_wait(&self) -> bool {
        self.waits.values().any(SeedWait::open)
    }
}

#[methods]
impl Daemon {
    /// What was read until the error is there beside it, because Go shows names from it.
    async fn gather_parties(&self) -> (Parties, Result<(), StoreError>) {
        let mut out = Parties {
            clients: self.store.client_names().await.unwrap_or_default(),
            ..Parties::default()
        };
        let claims = match self.store.session_claims().await {
            Ok(claims) => claims,
            Err(err) => return (out, Err(err)),
        };
        let live: HashSet<String> = self.backend.terminal_ids().into_iter().collect();
        let workers = WorkerLiveness {
            showing: self.terminals.showing_any(&live),
            views: self.monitors.live_views(),
            closing: self.sessions.lifecycles().tearing_down_set(),
            launching: self.sessions.lifecycles().launching_set(),
            starting: !self.terminals_found(),
        };
        for claim in claims {
            let party = SessionParty {
                claim: session_claim(&claim, &workers),
                open: claim.open,
                name: match claim.label.trim() {
                    label if claim.open && !label.is_empty() => label.into(),
                    _ => sessionref::short(claim.id.as_str()).into_owned(),
                },
            };
            out.sessions.insert(claim.id, party);
        }
        out.members = self.read_member_parties(&out).await;
        let shown_since = self.clock.now() - ENDED_WAIT_SHOWN_FOR;
        match self.store.seed_waits(shown_since).await {
            Ok(waits) => out.waits = waits,
            Err(err) => return (out, Err(err)),
        }
        (out, Ok(()))
    }

    async fn read_member_parties(&self, sessions: &Parties) -> HashMap<String, MemberParty> {
        let identities = self.store.crew_identities().await.unwrap_or_else(|err| {
            self.logf(&format!("parties: reading crew names: {err}"));
            HashMap::new()
        });
        let named = identities.into_iter().map(|(key, identity)| {
            let party = MemberParty {
                name: identity.name,
                ..MemberParty::default()
            };
            (key, party)
        });
        let mut members: HashMap<String, MemberParty> = named.collect();
        let roster = self.read_crew_members().await.unwrap_or_else(|err| {
            if !undeclared(&err) {
                self.logf(&format!("parties: reading crew bindings: {err}"));
            }
            Roster::default()
        });
        for member in roster.members {
            let unnamed = || MemberParty {
                name: crew::name_from_key(&member.id),
                ..MemberParty::default()
            };
            let party = members.entry(member.id.clone()).or_insert_with(unnamed);
            let binding = member.binding_session;
            if !binding.is_empty() && sessions.claim_of_session(binding.as_str()) == Claim::Held {
                party.session = binding;
            }
        }
        members
    }

    pub async fn read_parties(&self) -> Result<Parties, StoreError> {
        let (parties, read) = self.gather_parties().await;
        read.map(|()| parties)
    }

    pub async fn parties_now(&self) -> Parties {
        let (parties, read) = self.gather_parties().await;
        if let Err(err) = read {
            self.logf(&format!("parties: reading claim liveness: {err}"));
        }
        parties
    }

    /// A wait that ended too long ago to be in every read is read for the seed that is shown.
    pub async fn with_wait_of(
        &self,
        parties: &mut Parties,
        seed_id: &str,
    ) -> Result<(), StoreError> {
        if parties.waits.contains_key(seed_id) {
            return Ok(());
        }
        if let Some(row) = self.store.seed_wait(seed_id).await? {
            parties.waits.insert(seed_id.into(), row);
        }
        Ok(())
    }
}
