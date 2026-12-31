use std::io::ErrorKind;
use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::RefusedError;
use attn_garden::crew;
use attn_garden::crew::{CHARTER_FILE_NAME, HOMES_DIR_NAME, Member, NAMESPACE};
use attn_protocol::go_values::REFUSAL_CONFLICT;
use attn_rt::bus::Event;
use attn_rt::docstore::EXPECT_ABSENT;
use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, equal_fold, to_lower};
use attn_rt::golang::{filepath, quote};
use attn_store::CrewIdentity;

use crate::crew_home::reserve_crew_home;
use crate::members::member_write;
use crate::prelude::*;
use attnd_base::crew::crew_paths::require_crew_files;
use attnd_base::daemon::facts::{CREW_REGISTERED, CREW_UPDATED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const CHARTER_MODE: u32 = 0o644;

#[methods]
impl Daemon {
    pub(super) async fn create_crew_member(
        self: &Arc<Self>,
        profile: &str,
        name: &str,
        agent: &str,
        kind: &str,
    ) -> Result<Member, HandlerError> {
        let name = name.trim();
        crew::validate_name(name)?;
        if agent.trim().is_empty() {
            return Err(format!(
                "a member needs a harness: pass --agent, {}",
                self.harness_choices().await
            )
            .into());
        }
        let mut member = Member {
            name: name.into(),
            profile_id: profile.into(),
            agent: agent.into(),
            kind: attn_protocol::SessionKind::from_wire(kind),
            ..Member::default()
        };
        self.validate_crew_launch_selection(&member, false).await?;
        let identities = self.store.crew_identities().await?;
        let mut held = identities.values();
        if let Some(held) =
            held.find(|held| held.profile_id == profile && equal_fold(&held.name, name))
        {
            return Err(self.name_is_held(held).await);
        }
        member.id = self.unused_crew_key(name).await?;
        member.agent = member.harness();
        member.home = self.new_crew_home(profile, name).await?;
        if let Err(err) = self.register_new_member(&member).await {
            self.remove_crew_home(&member.home).await;
            return Err(err);
        }
        self.publish_arrangement_changed(profile).await;
        self.logf(&format!(
            "crew: created {name} (key {}) in profile {profile} at {}",
            member.id, member.home
        ));
        Ok(member)
    }

    async fn name_is_held(&self, held: &CrewIdentity) -> HandlerError {
        let name = &held.name;
        if held.retired {
            let refusal = format!(
                "{name} is retired: restore them with {{attn crew restore {name}}}, or pick another name"
            );
            return RefusedError::new(REFUSAL_CONFLICT, refusal).into();
        }
        match self.store.get_profile(&held.profile_id).await {
            Ok(profile) => {
                format!("{name} already exists in profile {}", quote(&profile.name)).into()
            }
            Err(err) => err.into(),
        }
    }

    async fn register_new_member(&self, member: &Member) -> Result<(), HandlerError> {
        let (data_root, checked) = (self.data_root_text(), member.clone());
        files::outside(move |fs| require_crew_files(fs, &data_root, &checked)).await?;
        self.documents
            .collection(NAMESPACE, crew::COLLECTION_MEMBERS)
            .await?;
        let key = &member.id;
        let identity = CrewIdentity {
            key: key.clone(),
            profile_id: member.profile_id.clone(),
            name: member.name.clone(),
            ..CrewIdentity::default()
        };
        let record = vec![member_write(member, EXPECT_ABSENT)?];
        let facts = vec![
            Event::new(CREW_UPDATED, key),
            Event::new(CREW_REGISTERED, key),
        ];
        let now = self.clock.wall();
        let created = self
            .store
            .across_profiles("create crew member atomically with docstore record and facts")
            .create_crew_member(identity, record, now, facts);
        self.changing_garden_roles(created).await?;
        self.announce_committed().await;
        Ok(())
    }

    /// A new folder with an empty charter, in the profile's Notebook.
    pub(super) async fn new_crew_home(
        self: &Arc<Self>,
        profile: &str,
        name: &str,
    ) -> Result<String, HandlerError> {
        let parent = self.notebook_crew_homes(profile).await?;
        let name = name.to_string();
        let made = move |fs: &Fs| {
            let home = reserve_crew_home(fs, &parent, &name)?;
            let charter = filepath::join(&[&home, CHARTER_FILE_NAME]);
            match fs.write(&charter, b"", CHARTER_MODE) {
                Ok(()) => Ok(home),
                Err(err) => {
                    let _ = fs.remove_dir_all(&home);
                    Err(PathError::new("open", &charter, err).to_string())
                }
            }
        };
        Ok(files::outside(move |fs| made(fs)).await?)
    }

    pub(super) async fn remove_crew_home(&self, home: &str) {
        let home = home.to_string();
        files::outside(move |fs| fs.remove_dir_all(home).ok()).await;
    }

    /// A key that no member has and no folder in the data folder is named after.
    pub(super) async fn unused_crew_key(&self, name: &str) -> Result<String, HandlerError> {
        let identities = self.store.crew_identities().await?;
        let homes = filepath::join(&[&self.data_root_text(), HOMES_DIR_NAME]);
        let name = to_lower(name);
        let unused = move |fs: &Fs| {
            crew::unused_name(&name, |key| {
                let folder = fs.symlink_metadata(filepath::join(&[&homes, key]));
                identities.contains_key(key)
                    || !matches!(folder, Err(err) if err.kind() == ErrorKind::NotFound)
            })
        };
        Ok(files::run(unused).await)
    }
}
