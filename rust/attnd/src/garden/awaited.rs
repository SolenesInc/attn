use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_foundation::command::{HandlerError, Refusal};
use attn_foundation::who::Actor;
use attn_garden::garden::{Execution, Seed};
use attn_garden::profiles::Profile;
use attn_harness::Error;
use attn_protocol::SessionID;
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;
use attn_store::SeedWait;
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
        let found = live
            .iter()
            .find(|profile| profile.id == asked || equal_fold(&profile.name, asked));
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

    /// Harvests the seeds whose conditions came true.
    pub async fn settle_harvest_conditions(&self) {}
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
