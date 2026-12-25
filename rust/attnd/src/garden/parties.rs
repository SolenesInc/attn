use std::collections::{HashMap, HashSet};
use std::time::Duration;

use attn_foundation::sessionref;
use attn_foundation::who::{Actor, Party};
use attn_garden::crew;
use attn_garden::garden::{Claim, Seed};
use attn_protocol::go_values::STATUS_GROWING;
use attn_protocol::{ActorView, PartyView, SessionID};
use attn_store::{SeedWait, SessionClaim, StoreError};

use crate::crew::{Roster, undeclared};
use crate::daemon::Daemon;

const ENDED_WAIT_SHOWN_FOR: Duration = Duration::from_secs(24 * 60 * 60);
const RECOVERABLE: &str = "recoverable";
const CHAT: &str = "chat";

/// The agents that seeds name, as they were when it was read.
#[derive(Debug, Clone, Default)]
pub struct Parties {
    pub sessions: HashMap<SessionID, SessionParty>,
    pub members: HashMap<String, MemberParty>,
    /// The names of the clients, also of revoked ones, by their ids.
    pub clients: HashMap<String, String>,
    pub waits: HashMap<String, SeedWait>,
}

#[derive(Debug, Clone)]
pub struct SessionParty {
    pub claim: Claim,
    pub open: bool,
    pub name: String,
}

#[derive(Debug, Clone, Default)]
pub struct MemberParty {
    pub name: String,
    /// The session it runs in, or empty when none holds it.
    pub session: SessionID,
}

#[derive(Debug, Clone, Default)]
pub struct ViewLiveness {
    pub live: bool,
    pub state: String,
}

#[derive(Debug, Default)]
pub struct WorkerLiveness {
    pub showing: HashSet<SessionID>,
    pub views: HashMap<SessionID, ViewLiveness>,
    pub closing: HashSet<SessionID>,
    pub launching: HashSet<SessionID>,
    pub starting: bool,
}

/// Go's sessionRuntimeLive, for a session that is open and neither closing nor launching.
fn runtime_live(claim: &SessionClaim, state: &str, workers: &WorkerLiveness) -> bool {
    if state == RECOVERABLE {
        return false;
    }
    let view = workers.views.get(&claim.id).map(|view| view.live);
    if !claim.host.is_empty() {
        return view.unwrap_or(claim.runtime_live);
    }
    if claim.kind == CHAT {
        return view.unwrap_or(true);
    }
    workers.showing.contains(&claim.id)
}

pub fn session_claim(claim: &SessionClaim, workers: &WorkerLiveness) -> Claim {
    if claim.reserved {
        return Claim::Held;
    }
    let launching = claim.has_launch || workers.launching.contains(&claim.id);
    if !claim.open || workers.closing.contains(&claim.id) || launching {
        return Claim::Lapsed;
    }
    if !claim.launch_intent {
        return Claim::Held;
    }
    let viewed = workers.views.get(&claim.id).map(|view| &view.state[..]);
    let state = viewed
        .filter(|state| !state.is_empty())
        .unwrap_or(&claim.state);
    let local_terminal = claim.host.is_empty() && claim.kind != CHAT;
    if runtime_live(claim, state, workers) {
        Claim::Held
    } else if workers.starting && local_terminal && state != RECOVERABLE {
        Claim::Unknown
    } else {
        Claim::Lapsed
    }
}

/// The wait, when it is open and the seed still has the tender that set it.
pub fn wait_of<'a>(seed: &Seed, row: &'a SeedWait) -> Option<&'a SeedWait> {
    (row.open() && seed.status == STATUS_GROWING && row.tender == seed.tender).then_some(row)
}

pub fn actor_name(actor: &Actor) -> &'static str {
    match actor {
        actor if *actor == Actor::ATTN => "attn",
        actor if *actor == Actor::SUPERVISOR => "the supervisor",
        _ => "the user",
    }
}

impl Parties {
    fn session(&self, id: &str) -> Option<&SessionParty> {
        self.sessions.get(id)
    }

    pub fn is_open(&self, id: &str) -> bool {
        self.session(id).is_some_and(|session| session.open)
    }

    pub fn claim_of_session(&self, id: &str) -> Claim {
        self.session(id)
            .map_or(Claim::Lapsed, |session| session.claim)
    }

    pub fn holds(&self, party: &Party) -> bool {
        match party.as_session() {
            Some(id) => self.claim_of_session(id) == Claim::Held,
            None => party.as_member().is_some(),
        }
    }

    pub fn claim(&self, seed: &Seed) -> Claim {
        let Some(tender) = &seed.tender else {
            return Claim::Lapsed;
        };
        if self.holds(tender) || self.waiting(seed) {
            return Claim::Held;
        }
        self.claim_of_session(tender.as_session().unwrap_or_default())
    }

    pub fn claim_holds(&self, seed: &Seed) -> bool {
        self.claim(seed) != Claim::Lapsed
    }

    pub fn any_open_wait(&self) -> bool {
        self.waits.values().any(SeedWait::open)
    }

    pub fn waiting(&self, seed: &Seed) -> bool {
        let row = self.waits.get(&seed.id);
        row.is_some_and(|row| wait_of(seed, row).is_some())
    }

    pub fn view(&self, party: &Party) -> PartyView {
        let r#ref = party.to_string();
        if let Some(key) = party.as_member() {
            let member = self.members.get(key.as_str());
            let name = member.map_or_else(
                || crew::name_from_key(key.as_str()),
                |member| member.name.clone(),
            );
            let session = member.map(|member| member.session.clone());
            return PartyView {
                name,
                r#ref,
                session_id: session.filter(|id| !id.is_empty()),
            };
        }
        let id = party.as_session().unwrap_or_default();
        let open = self.session(id).filter(|session| session.open);
        PartyView {
            name: open.map_or_else(
                || sessionref::short(id).into_owned(),
                |session| session.name.clone(),
            ),
            r#ref,
            session_id: open
                .filter(|session| session.claim == Claim::Held)
                .map(|_| id.into()),
        }
    }

    pub fn actor(&self, actor: Option<&Actor>) -> ActorView {
        let Some(actor) = actor else {
            return ActorView::default();
        };
        if let Some(id) = actor.as_client() {
            let r#ref = actor.to_string();
            let name = self.clients.get(id).filter(|name| !name.is_empty());
            return ActorView {
                name: name.unwrap_or(&r#ref).clone(),
                r#ref,
            };
        }
        match actor.party() {
            Some(party) => {
                let view = self.view(&party);
                ActorView {
                    name: view.name,
                    r#ref: view.r#ref,
                }
            }
            None => ActorView {
                name: actor_name(actor).into(),
                r#ref: actor.to_string(),
            },
        }
    }
}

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
                    _ => sessionref::short(&claim.id).into_owned(),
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
            if !binding.is_empty() && sessions.claim_of_session(&binding) == Claim::Held {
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
