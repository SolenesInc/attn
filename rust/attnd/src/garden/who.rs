use attn_foundation::who::{Actor, Party};
use attn_protocol::SessionID;

use super::parties::actor_name;
use crate::daemon::Daemon;

impl Daemon {
    pub async fn session_of_actor(&self, actor: &Actor) -> Option<SessionID> {
        self.live_session_of(&actor.party()?).await
    }

    /// The crew member that a session runs as, or the session.
    pub async fn party_of_session(&self, id: &str) -> Party {
        let member = self.crew_member_bound_to_session(id).await;
        member
            .and_then(|member| Some(Party::member(member.key?)))
            .unwrap_or_else(|| Party::session(id))
    }

    pub async fn party_name(&self, party: &Party) -> String {
        match party.as_member() {
            Some(key) => self.crew_member_name(key.as_str()).await,
            None => party.as_session().unwrap_or_default().into(),
        }
    }

    pub async fn actor_name(&self, actor: Option<&Actor>) -> String {
        let Some(actor) = actor else {
            return String::new();
        };
        match actor.party() {
            Some(party) => self.party_name(&party).await,
            None => actor_name(actor).into(),
        }
    }
}
