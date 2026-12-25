use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_foundation::command::{HandlerError, Refusal};
use attn_foundation::setting;
use attn_foundation::who::{Actor, Address};
use attn_garden::garden::{Execution, Seed};
use attn_garden::profiles::Profile;
use attn_harness::Error;
use attn_protocol::{Session, SessionID};
use attn_rt::docstore::Collection;
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_store::{SeedWait, StoreError};
use serde_json::{Value, json};

use crate::daemon::Daemon;

/// The namespace of the garden's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    "core/garden",
    "use attn seed commands to read or change work in your profile",
);
pub const GARDEN_SEEDS_CHANGED: &str = "garden_seeds_changed";

pub fn closed_counts() -> Value {
    json!({"all": {"harvested": 0, "withered": 0}, "automations": {"harvested": 0, "withered": 0}, "by_bed": [], "unassigned": {"harvested": 0, "withered": 0}})
}

/// A refusal that is not about what the caller passed.
fn invalid_input(message: String) -> HandlerError {
    let refusal = Refusal {
        code: "invalid_input".into(),
        message,
        ..Refusal::default()
    };
    refusal.into()
}

impl Daemon {
    /// Tells the clients which seeds changed.
    pub async fn project_garden_seeds(self: &Arc<Self>) {
        self.project_snapshot(GARDEN_SEEDS_CHANGED).await;
    }

    /// The live profile with this name or id.
    pub async fn requested_profile(&self, asked: &str) -> Result<Profile, HandlerError> {
        let live = self.store.list_profiles(false).await?;
        let asked = asked.trim();
        let found = match (asked, &live[..]) {
            ("", [only]) => Some(only),
            ("", _) => None,
            _ => live
                .iter()
                .find(|profile| profile.id == asked || equal_fold(&profile.name, asked)),
        };
        if let Some(profile) = found {
            return Ok(profile.clone());
        }
        let choices: Vec<String> = live
            .iter()
            .map(|profile| format!("{} ({})", quote(&profile.name), profile.id))
            .collect();
        let choices = choices.join(", ");
        Err(invalid_input(format!(
            "choose --profile <name|id>; available profiles: {choices}"
        )))
    }

    /// The profile of the calling session, else the one that the client selected, else the one that is asked for.
    pub async fn resolve_garden_profile(
        &self,
        session: &str,
        requested: &str,
        selected: &str,
    ) -> Result<Profile, HandlerError> {
        let session = session.trim();
        if session.is_empty() {
            return match selected {
                "" => self.requested_profile(requested).await,
                selected => Ok(self.store.live_profile(selected).await?),
            };
        }
        let own = self.store.session_profile_id(session).await;
        let own = own.map_err(|err| {
            err.context(format!("resolve the profile of calling session {session}"))
        })?;
        let caller = self.store.live_profile(&own).await?;
        if !requested.trim().is_empty() {
            self.require_own_profile(&caller.id, requested).await?;
        }
        Ok(caller)
    }

    /// The wait of a seed that has not ended. No garden is here, so no seed waits.
    pub async fn open_wait_of(&self, _: &Seed) -> Result<Option<SeedWait>, HandlerError> {
        Ok(None)
    }

    /// Whether a closed tender comes back for an answer.
    pub async fn tender_resume_on(&self, profile: &str) -> bool {
        let key = &setting::GARDEN_TENDER_RESUME.key;
        let value = self.store.profile_setting(profile, key).await;
        to_lower(value.trim()) != "off"
    }

    /// Refuses a named profile that is not the session's own.
    pub async fn require_own_profile(&self, own: &str, asked: &str) -> Result<(), HandlerError> {
        let own = self.requested_profile(own).await?;
        let asked = self.requested_profile(asked).await?;
        if own.id == asked.id {
            return Ok(());
        }
        Err(invalid_input(format!(
            "source session belongs to profile {} ({}); --profile names profile {} ({})",
            quote(&own.name),
            own.id,
            quote(&asked.name),
            asked.id
        )))
    }

    /// Who dispatched each delegate that still runs. No garden is declared, so no dispatch is known.
    pub async fn live_delegate_dispatchers(&self) -> HashMap<String, String> {
        HashMap::new()
    }

    /// Refuses a seed of another profile. No garden is declared, so there is no seed to refuse for its profile.
    pub async fn require_seed_in_profile(
        &self,
        seed: &str,
        _profile: &str,
        _archive: bool,
    ) -> Result<(), StoreError> {
        let read = self.read_seed(seed).await;
        read.map(|_| ())
            .map_err(|err| StoreError::new(err.to_string()))
    }

    /// Harvests the seeds whose conditions came true.
    pub async fn settle_harvest_conditions(&self) {}

    /// Err(None) when no garden is declared.
    pub async fn seeds_collection(&self) -> Result<Collection, Option<String>> {
        Err(None)
    }

    pub async fn read_seed(&self, seed: &str) -> Result<Seed, HandlerError> {
        Err(format!("no seed {seed} is planted here").into())
    }

    /// The seeds of all profiles, as the garden remembers them. What reads them decides on removals, so it must not hear
    /// that there are none.
    pub async fn remembered_garden_seeds(&self) -> Result<Vec<Seed>, String> {
        Err("no garden is declared".into())
    }

    pub async fn dispatches_collection(&self) -> Result<Collection, String> {
        Err("no garden is declared".into())
    }

    /// Records where the sessions in the folder worked, before it goes.
    pub async fn capture_garden_executions_in_directory(&self, _target: &str, _path: &str) {}

    /// Whether an open seed can continue from the branch.
    pub async fn garden_keeps_branch(&self, _target: &str, _repo: &str, _branch: &str) -> bool {
        true
    }

    pub async fn append_attn_seed_note(&self, _seed: &str, _note: &str) -> Result<(), String> {
        Err("no garden is declared".into())
    }

    pub async fn publish_wait_view_changed(&self, of: &Address) {
        if let Some(seed) = of.as_tender_of() {
            self.publish_fact("seed.wait_view.changed", seed).await;
        }
    }
}

impl Daemon {
    /// The names of a profile's beds, as an agent reads them when it starts. None is read yet.
    pub async fn bed_names(&self, _profile: &str) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Default)]
pub struct GardenRead {
    pub seeds: Vec<Seed>,
    pub waits: HashMap<String, SeedWait>,
}

impl GardenRead {
    pub fn check_tally(&self, _: &str) -> (usize, usize) {
        (0, 0)
    }
}

/// Seeds and who works on them. None is planted here yet.
impl Daemon {
    pub async fn garden_dispatch(&self, _: &str) -> Option<Execution> {
        None
    }

    pub async fn garden_dispatch_crown(&self, _: &str) -> Option<String> {
        None
    }

    pub async fn garden_dispatchers_by_session(&self) -> BTreeMap<SessionID, Actor> {
        BTreeMap::new()
    }

    pub async fn read_garden(&self, _: &str) -> Result<GardenRead, Error> {
        Ok(GardenRead::default())
    }

    pub async fn presence_seeds(&self, _: &str, _: &str) -> Result<Vec<String>, Error> {
        Ok(Vec::new())
    }

    pub async fn seed_wait(&self, _: &Seed) -> Result<Option<SeedWait>, Error> {
        Ok(None)
    }

    pub async fn session_of_actor(&self, _: &Actor) -> Option<SessionID> {
        None
    }
}

/// Held while the garden's roles change. Nothing reads them yet.
pub struct GardenRoles;

/// What the garden keeps of a session. None is planted here yet.
impl Daemon {
    pub async fn capture_garden_session_snapshot(&self, _: &Session) -> Result<(), Error> {
        Ok(())
    }

    pub async fn lock_garden_roles(&self) -> GardenRoles {
        GardenRoles
    }

    pub async fn invalidate_garden_seed_parties(&self, _reason: &str) {}
}
