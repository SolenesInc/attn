use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::attndoc::Doc;
use attn_foundation::command::{HandlerError, Refusal};
use attn_foundation::protocol::RefusedError;
use attn_foundation::setting;
use attn_foundation::who::{Actor, Address};
use attn_garden::garden::{Execution, Seed, SeedBody};
use attn_garden::profiles::Profile;
use attn_protocol::go_values::REFUSAL_NOT_FOUND;
use attn_rt::docstore::Collection;
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_rt::receive::Denied;
use attn_store::{SeedWait, StoreError};
use serde_json::{Value, json};

use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;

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

fn unplanted<T>(id: &str) -> Result<T, RefusedError> {
    Err(RefusedError::new(
        REFUSAL_NOT_FOUND,
        format!("no seed {id} is planted here; `{{attn seed ls}}` lists the garden"),
    ))
}

/// The name of a file directly in a seed's folder.
pub fn seed_file_name(name: &str) -> Result<&str, String> {
    if name.is_empty() {
        return Err("a seed file name is required".into());
    }
    if name.starts_with('.') || name.contains(['/', '\\']) {
        return Err(format!(
            "{} is not the name of a visible file directly in the seed's folder",
            quote(name)
        ));
    }
    Ok(name)
}

pub enum SeedBodyEdit {
    /// The body is not the one that the edit was made on.
    #[expect(dead_code, reason = "no seed is stored yet")]
    Conflict,
    Failed(String),
}

/// Go's gardenWatchMu, held.
#[must_use]
pub struct GardenWatch;

impl Daemon {
    pub async fn read_seed(&self, id: &str) -> Result<Seed, RefusedError> {
        unplanted(id.trim())
    }

    /// The folder of the seed's files.
    pub async fn seed_folder(&self, id: &str) -> Result<String, RefusedError> {
        unplanted(id.trim())
    }

    pub async fn append_seed_note(
        &self,
        id: &str,
        _body: &str,
        _author: &Arc<WsClient>,
    ) -> Result<(), RefusedError> {
        unplanted(id.trim())
    }

    pub async fn read_seed_body_doc(&self, _id: &str) -> Result<SeedBody, String> {
        Ok(SeedBody::default())
    }

    pub async fn commit_seed_inline_doc_edit(
        &self,
        id: &str,
        _next: Doc,
        _canonical: &str,
        _expected_hash: &str,
        _by: Option<Actor>,
    ) -> Result<(), SeedBodyEdit> {
        unplanted(id).map_err(|err: RefusedError| SeedBodyEdit::Failed(err.to_string()))
    }

    pub async fn close_seed_body_coalesce(&self, _id: &str) {}

    /// Records which seeds' files are among these paths of a Notebook folder.
    pub async fn seed_files_changed(&self, _paths: &[String]) {}

    /// Refuses a seed of another profile. What names no seed is for the handler to refuse.
    pub async fn require_seed_ref_in_profile(
        &self,
        profile: &str,
        named: Option<&str>,
        archive: bool,
    ) -> Result<(), Denied> {
        let named = named.unwrap_or_default().trim();
        if self.read_seed(named).await.is_err() {
            return Ok(());
        }
        let own = self.require_seed_in_profile(named, profile, archive).await;
        own.map_err(|err| Denied {
            reason: err.to_string(),
        })
    }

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

    /// The seeds of all profiles, as the garden remembers them. What reads them decides on removals, so it must not hear
    /// that there are none.
    pub async fn remembered_garden_seeds(&self) -> Result<Vec<Seed>, String> {
        Err("no garden is declared".into())
    }

    /// Keeps what seeds point at as it is while this lives. No seed changes here, so there is nothing to hold.
    pub async fn lock_garden_roles(&self) -> GardenWatch {
        GardenWatch
    }

    /// The record of a session that was sent to work on a seed. No garden is declared, so none is known.
    pub async fn garden_dispatch(&self, _session: &str) -> Option<Execution> {
        None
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

    /// Runs a change of who a member or a session is, while no seed's bell is decided from it. No garden is declared, so no
    /// bell is.
    pub async fn changing_garden_roles<T>(&self, change: impl Future<Output = T>) -> T {
        change.await
    }

    /// Takes the bells of seeds from who is no longer to hear them. No seed has a bell yet.
    pub async fn invalidate_garden_seed_parties(&self, _reason: &str) {}

    pub async fn publish_wait_view_changed(&self, of: &Address) {
        if let Some(seed) = of.as_tender_of() {
            self.publish_fact("seed.wait_view.changed", seed).await;
        }
    }
}
