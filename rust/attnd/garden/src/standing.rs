use attn_foundation::who::{Actor, Party};
use attn_garden::garden::{Claim, Means, Seed, Standing, Verb};
use attn_protocol::SessionID;

use crate::prelude::*;
use attnd_base::garden::error::{Error, Result};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Whether an actor is the chief of the profile, or above the party in its delegation chain.
    pub async fn oversees(&self, profile: &str, actor: Option<&Actor>, held: &Party) -> bool {
        let Some(actor) = actor else {
            return false;
        };
        let Some(asking) = self.session_of_actor(actor).await else {
            return false;
        };
        let parties = self.parties_now().await;
        if parties.claim_of_session(asking.as_str()) == Claim::Lapsed {
            return false;
        }
        if self
            .store
            .for_profile(profile)
            .session(asking.as_str())
            .await
            .is_none()
        {
            return false;
        }
        if self.chief_of_profile(profile).await.as_ref() == Some(&asking) {
            return true;
        }
        let tender = match held.as_session() {
            Some(session) => Some(SessionID::new(session)),
            None => self.live_session_of(held).await,
        };
        match tender {
            Some(tender) if tender == asking => true,
            Some(tender) => {
                self.in_delegation_chain(asking.as_str(), profile, tender.as_str())
                    .await
            }
            None => false,
        }
    }

    /// What an actor may do about a seed's tender. A launch `releases_sessions`: no session's claim stops it.
    pub async fn standing_on(
        &self,
        seed: &Seed,
        actor: Option<&Actor>,
        releases_sessions: bool,
    ) -> Standing {
        let Some(tender) = &seed.tender else {
            return Standing {
                claim: Claim::Lapsed,
                oversees: false,
                tender_name: String::new(),
            };
        };
        let released = releases_sessions && tender.as_session().is_some();
        let claim = match released {
            true => Claim::Lapsed,
            false => self.parties_now().await.claim(seed),
        };
        let asks = claim != Claim::Lapsed && Some(tender.clone().actor()).as_ref() != actor;
        Standing {
            claim,
            oversees: asks && self.oversees(&seed.profile_id, actor, tender).await,
            tender_name: self.party_name(tender).await,
        }
    }

    pub async fn move_audit_body(
        &self,
        seed: &Seed,
        verb: Verb,
        actor: Option<&Actor>,
        displaced: &Party,
        by: Means,
    ) -> String {
        let (mover, held) = (
            self.actor_name(actor).await,
            self.party_name(displaced).await,
        );
        let command = format!("`attn seed {} {}`", verb.as_str(), seed.id);
        if by == Means::Force {
            return format!("{mover} forced {command}; {held} held the seed.");
        }
        let asking = match actor {
            Some(actor) => self.session_of_actor(actor).await,
            None => None,
        };
        let chief = asking.is_some() && self.chief_of_profile(&seed.profile_id).await == asking;
        let standing = match chief {
            true => "chief standing",
            false => "delegation-chain standing",
        };
        format!("{mover} used {standing} for {command}; {held}'s claim ended.")
    }

    /// Refuses a change of a seed that someone else tends, unless the setter stands above the tender.
    pub async fn check_seed_standing(
        &self,
        seed: &Seed,
        setter: Option<&Actor>,
        action: &str,
    ) -> Result<()> {
        if setter.is_none_or(|setter| setter.party().is_none()) {
            return Ok(());
        }
        let standing = self.standing_on(seed, setter, false).await;
        let own = seed.tender.clone().map(Party::actor).as_ref() == setter;
        if standing.claim == Claim::Lapsed || own || standing.oversees {
            return Ok(());
        }
        let (id, tender) = (&seed.id, standing.tender_name);
        Err(Error::Other(match standing.claim {
            Claim::Unknown => format!(
                "{id} is tended by {tender}, and attn is still starting, so it does not know yet whether {tender} is running; try again in a few seconds"
            ),
            _ => format!(
                "{id} is tended by {tender}; only {tender}, the sessions above {tender} in the delegation chain, the chief or the user can {action}"
            ),
        }))
    }
}
