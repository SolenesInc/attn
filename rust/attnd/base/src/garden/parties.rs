use std::collections::HashMap;

use attn_foundation::sessionref;
use attn_foundation::who::{Actor, Party};
use attn_garden::crew;
use attn_garden::garden::{Claim, Seed};
use attn_protocol::go_values::STATUS_GROWING;
use attn_protocol::{ActorRef, ActorView, PartyRef, PartyView, SessionID};
use attn_store::SeedWait;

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
    pub state: attn_protocol::SessionState,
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
    pub fn session(&self, id: &str) -> Option<&SessionParty> {
        self.sessions.get(id)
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
                r#ref: PartyRef::new(r#ref),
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
            r#ref: PartyRef::new(r#ref),
            session_id: open
                .filter(|session| session.claim == Claim::Held)
                .map(|_| attn_protocol::SessionID::new(id)),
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
                r#ref: ActorRef::new(r#ref),
            };
        }
        match actor.party() {
            Some(party) => {
                let view = self.view(&party);
                ActorView {
                    name: view.name,
                    r#ref: ActorRef::new(view.r#ref.into_inner()),
                }
            }
            None => ActorView {
                name: actor_name(actor).into(),
                r#ref: ActorRef::new(actor.to_string()),
            },
        }
    }
}
