//! Making, naming, choosing and deleting a profile. Go has this in profiles.go; what it does with desktops is in
//! desktops_files, and the answer that each command gets is in profile_action.rs.

use std::sync::Arc;

use attn_git::checkout::LocalPath;
use attn_git::checkout_coordinator::path_at_or_below;
use attn_protocol::{
    ProfileCreateMessage, ProfileDeleteMessage, ProfileRenameMessage, ProfileSelectMessage,
};
use attn_rt::bus::Event;
use attn_rt::files;
use attn_rt::receive::{From, Holds, Recovery, Rules, everyone};
use attn_store::{DeleteProfileFacts, SavedCheckout, StoreError};

use crate::facts::PROFILE_CREATED;
use crate::prelude::*;
use attnd_base::daemon::facts::{ASK_CLOSED, PHONES_CHANGED, PROFILE_DELETED, PROFILE_RENAMED};
use attnd_base::daemon::profile_action::{ProfileActionOutcome, ProfileActionResult};
use attnd_base::repositories::worktree_surface::normalized;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::profile_create,
        Holds,
        everyone("profile switcher creates new profile"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::profile_rename,
        Holds,
        everyone("profile switcher renames live profiles"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::profile_delete,
        Holds,
        everyone("profile switcher deletes empty profile"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::profile_select,
        Holds,
        everyone("profile switcher switches client profile"),
        Recovery::Served,
        Rules::default(),
    );
}

#[methods]
impl Daemon {
    async fn profile_create(self: Arc<Self>, from: From<Self>, m: ProfileCreateMessage) {
        let d = self.clone();
        let create = async {
            let created = self.store.create_profile(&m.name, PROFILE_CREATED).await;
            let (profile, desktop) = created?;
            let chief_profiles = self.ensure_chiefs_deferred().await;
            Ok(ProfileActionOutcome {
                profile: Some(profile),
                desktops: vec![desktop],
                publish: Some(Box::pin(async move {
                    d.notebook_folders_changed().await;
                    d.announce_committed().await;
                    d.publish_arrangements_changed(&chief_profiles).await;
                })),
                ..ProfileActionOutcome::default()
            })
        };
        self.run_profile_action(&from.client, &m.cmd, &m.request_id, create)
            .await;
    }

    async fn profile_rename(self: Arc<Self>, from: From<Self>, m: ProfileRenameMessage) {
        let d = self.clone();
        let rename = async {
            let fact = vec![Event::new(PROFILE_RENAMED, m.profile_id.as_str())];
            let renamed = self.store.rename_profile(
                m.profile_id.as_str(),
                &m.name,
                m.expected_revision,
                fact,
            );
            Ok(ProfileActionOutcome {
                profile: Some(renamed.await?),
                publish: Some(Box::pin(async move { d.announce_committed().await })),
                ..ProfileActionOutcome::default()
            })
        };
        self.run_profile_action(&from.client, &m.cmd, &m.request_id, rename)
            .await;
    }

    async fn profile_select(self: Arc<Self>, from: From<Self>, m: ProfileSelectMessage) {
        let select = async {
            let profile = self.store.select_profile(m.profile_id.as_str()).await?;
            self.select_profile(&from.client, profile.id.to_string())
                .await;
            Ok(ProfileActionOutcome {
                arranges: true,
                publish: self.publishing_arrangement(profile.id.as_str(), Vec::new()),
                ..ProfileActionOutcome::default()
            })
        };
        self.run_profile_action(&from.client, &m.cmd, &m.request_id, select)
            .await;
    }

    async fn profile_delete(self: Arc<Self>, from: From<Self>, m: ProfileDeleteMessage) {
        let delete = self.delete_profile(&from, &m);
        self.run_profile_action(&from.client, &m.cmd, &m.request_id, delete)
            .await;
    }

    async fn delete_profile(
        self: &Arc<Self>,
        from: &From<Self>,
        m: &ProfileDeleteMessage,
    ) -> ProfileActionResult {
        self.profile_delete_refusal(m.profile_id.as_str()).await?;
        let members = self.crew_members_with_homes(m.profile_id.as_str()).await?;
        let facts = DeleteProfileFacts {
            ask_closed: ASK_CLOSED.into(),
            phones_changed: PHONES_CHANGED.into(),
            profile_deleted: PROFILE_DELETED.into(),
        };
        let (deleted, closed_asks) = {
            let _automations = self.holding_automations().await;
            let revision = m.expected_revision;
            let deleted =
                self.store
                    .delete_profile(m.profile_id.as_str(), revision, members, facts);
            deleted.await?
        };
        self.end_commands_of_profile(deleted.id.as_str()).await;
        self.close_profile_surfaces(deleted.id.as_str()).await;
        self.remove_modules_of_profile(deleted.id.as_str()).await;
        self.remove_files_of_profile(deleted.id.as_str()).await;
        self.remove_chat_logs_of_profile(deleted.id.as_str()).await;
        self.repositories
            .worktree_creators
            .forget_profile(deleted.id.as_str());
        if let Err(err) = self.give_away_saved_checkouts(deleted.id.as_str()).await {
            self.logf(&format!("delete profile {}: {err}", deleted.id));
        }
        let remaining = self.store.most_recently_used_profile().await?;
        for client in self.hub.clients_of(deleted.id.as_str()) {
            self.select_profile(&client, remaining.id.to_string()).await;
            if !Arc::ptr_eq(&client, &from.client) {
                self.send_arrangement(&client, "").await;
                self.send_profile_snapshots(&client).await;
            }
        }
        self.forget_files_of_deleted_profiles().await;
        self.cloud_link_profile_removed(deleted.id.as_str()).await;
        let d = self.clone();
        Ok(ProfileActionOutcome {
            arranges: true,
            publish: Some(Box::pin(async move {
                d.notebook_folders_changed().await;
                d.cleanup_closed_asks(&closed_asks).await;
                d.announce_committed().await;
            })),
            ..ProfileActionOutcome::default()
        })
    }

    async fn remove_files_of_profile(&self, profile: &str) {
        let folders = ["attachments", "quick-captures", "drafts"]
            .map(|folder| self.data_root.join(folder).join(profile));
        files::run(move |fs| {
            for folder in folders {
                let _ = fs.remove_dir_all(folder);
            }
        })
        .await;
    }

    async fn remove_chat_logs_of_profile(&self, profile: &str) {
        let sessions = match self.store.profile_session_ids(profile).await {
            Ok(sessions) => sessions,
            Err(err) => {
                return self.logf(&format!(
                    "delete profile {profile}: list sessions for chatlog cleanup: {err}"
                ));
            }
        };
        if sessions.is_empty() {
            return;
        }
        let log = match self.open_chat_log().await {
            Ok(log) => log,
            Err(err) => {
                return self.logf(&format!(
                    "delete profile {profile}: open chatlog for cleanup: {err}"
                ));
            }
        };
        for session in sessions {
            if let Err(err) = log.remove(&session).await {
                self.logf(&format!(
                    "delete profile {profile}: remove chatlog {session}: {err}"
                ));
            }
        }
    }

    /// The saved checkouts of a profile that is gone go to the one profile that still works in them, or to none when several
    /// do. One that nobody works in stays as it is.
    async fn give_away_saved_checkouts(&self, deleted: &str) -> Result<(), StoreError> {
        let reading = |what: &str| format!("{what} for saved checkouts");
        let owned = self
            .store
            .across_profiles("profile deletion reassigns saved checkouts across surviving profiles")
            .saved_checkouts("")
            .await;
        let mut owned = owned.map_err(|err| err.context("list saved checkouts"))?;
        owned.retain(|row: &SavedCheckout| row.owner == deleted);
        if owned.is_empty() {
            return Ok(());
        }
        let live = self.store.list_profiles(false).await;
        let live = live.map_err(|err| err.context(reading("list live profiles")))?;
        let is_live =
            |id: &str| id != deleted && live.iter().any(|profile| profile.id.as_str() == id);
        let uses = self.store.session_directory_uses().await;
        let uses = uses.map_err(|err| err.context(reading("read session directory uses")))?;
        let mut worked_in: Vec<(String, String)> = Vec::new();
        for of in uses {
            if is_live(&of.profile) && self.is_here(&of.host) {
                let directory = LocalPath::saved_here(&of.directory, "is_here read its host");
                worked_in.push((of.profile, normalized(directory.as_str()).await));
            }
        }
        for session in self
            .store
            .across_profiles("profile deletion checks live sessions across surviving profiles")
            .sessions("")
            .await
        {
            if is_live(session.profile_id.as_str())
                && self.runs_here(&session).await
                && let Some(directory) = self.local_directory(&session).await
            {
                worked_in.push((
                    session.profile_id.into_inner(),
                    normalized(directory.as_str()).await,
                ));
            }
        }
        let now = self.clock.wall();
        for row in owned {
            let root = normalized(&row.path).await;
            let mut survivors: Vec<&str> = Vec::new();
            for (profile, directory) in &worked_in {
                if path_at_or_below(directory, &root) && !survivors.contains(&profile.as_str()) {
                    survivors.push(profile);
                }
            }
            let owner = match survivors[..] {
                [] => continue,
                [only] => only,
                _ => "",
            };
            let given = self
                .store
                .set_saved_checkout_owner(&row.generation, owner, now);
            if let Err(err) = given.await {
                self.logf(&format!(
                    "delete profile {deleted}: reassign saved checkout {} to {owner:?}: {err}",
                    row.generation
                ));
            }
        }
        Ok(())
    }
}
