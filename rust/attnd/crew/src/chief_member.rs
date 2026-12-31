use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::{RefusedError, cli_text};
use attn_foundation::who::Party;
use attn_garden::crew::{CHIEF_ALIAS, CHIEF_NAME, COLLECTION_MEMBERS, FirstDay, Member, NAMESPACE};
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{OnboardingPath, SavedPath, SessionID};
use attn_rt::bus::Event;
use attn_rt::docstore::EXPECT_ABSENT;
use attn_rt::files;
use attn_rt::golang::quote;
use attn_store::{SessionLedgerQuery, SessionLedgerScope, StoreError};

use crate::prelude::*;
use attnd_base::crew::CannotStart;
use attnd_base::daemon::facts::CREW_REGISTERED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    f.step(Step::EnsureChiefs, |d, _| async move {
        d.ensure_chiefs().await;
        Ok(())
    });
}

pub(super) fn member_has_no_harness(member: &Member) -> CannotStart {
    let refusal = format!(
        "{} has no harness yet; pick one with {{attn crew set {} --agent <harness> --model <model>}}",
        member.name,
        crew_alias(member)
    );
    CannotStart(RefusedError::new(REFUSAL_INVALID_INPUT, refusal))
}

/// What a command calls the member by.
pub(super) fn crew_alias(member: &Member) -> &str {
    match member.chief {
        true => CHIEF_ALIAS,
        false => &member.name,
    }
}

#[methods]
impl Daemon {
    /// Refuses a member that nobody has given a harness, so that mail for it does not wait for a start that cannot come.
    pub async fn require_member_harness(&self, party: &Party) -> Result<(), CannotStart> {
        let Some(key) = party.as_member() else {
            return Ok(());
        };
        match self.crew_member(key.as_str()).await {
            Ok(member) if member.harness().is_empty() => Err(member_has_no_harness(&member)),
            _ => Ok(()),
        }
    }

    async fn ensure_chiefs(self: &Arc<Self>) {
        let created = self.ensure_chiefs_deferred().await;
        if created.is_empty() {
            return;
        }
        self.announce_committed().await;
        self.publish_arrangements_changed(&created).await;
    }

    /// Gives each profile without a Chief one, and answers with those profiles. The caller announces.
    pub async fn ensure_chiefs_deferred(self: &Arc<Self>) -> Vec<String> {
        if !self.role.active() {
            return Vec::new();
        }
        let chiefs = match self.store.profile_chief_members().await {
            Ok(chiefs) => chiefs,
            Err(err) => {
                self.logf(&format!("chief: reading the profiles' Chiefs: {err}"));
                return Vec::new();
            }
        };
        let mut created = Vec::new();
        for (profile, key) in chiefs {
            match self.ensure_chief(&profile, key).await {
                Ok(true) => created.push(profile),
                Ok(false) => {}
                Err(err) => self.logf(&format!(
                    "chief: profile {profile} has no Chief yet, retrying at the next start: {err}"
                )),
            }
        }
        created
    }

    async fn ensure_chief(
        self: &Arc<Self>,
        profile: &str,
        key: String,
    ) -> Result<bool, HandlerError> {
        let key = if key.is_empty() {
            let key = self.unused_crew_key(CHIEF_ALIAS).await?;
            self.store.create_chief_member(profile, &key).await?;
            key
        } else {
            if self.crew_member(&key).await.is_ok() {
                return Ok(false);
            }
            self.store.start_chief_on_own_desktop(&key).await?;
            key
        };
        let mut chief = Member {
            id: key,
            name: CHIEF_NAME.into(),
            profile_id: profile.into(),
            ..Member::default()
        };
        let previous = self.prefill_chief_from_legacy_session(&mut chief).await;
        let used = !previous.is_empty() || self.attn_used_before().await;
        let onboarding = if used {
            OnboardingPath::Tour
        } else {
            OnboardingPath::Full
        };
        chief.first_day = Some(FirstDay {
            onboarding: onboarding.clone(),
            previous_chief: SessionID::new(&previous),
        });
        chief.home = self.new_crew_home(profile, CHIEF_NAME).await?;
        if let Err(err) = self.record_new_chief(&chief).await {
            self.remove_crew_home(&chief.home).await;
            return Err(err);
        }
        self.logf(&format!(
            "chief: created {CHIEF_NAME} (key {}) in profile {profile} at {}, prefilled from session {}, onboarding on the {onboarding} path",
            chief.id,
            chief.home,
            quote(&previous)
        ));
        Ok(true)
    }

    async fn record_new_chief(&self, chief: &Member) -> Result<(), HandlerError> {
        self.documents
            .collection(NAMESPACE, COLLECTION_MEMBERS)
            .await?;
        let registered = vec![Event::new(CREW_REGISTERED, &chief.id)];
        self.commit_crew_member(chief, EXPECT_ABSENT, None, registered)
            .await?;
        Ok(())
    }

    /// Takes the harness and the folder of the session that was the profile's Chief before Chiefs were members, and answers
    /// with that session, or empty when there is none.
    async fn prefill_chief_from_legacy_session(&self, chief: &mut Member) -> String {
        let previous = self.legacy_profile_chiefs().await.remove(&chief.profile_id);
        let previous = previous.unwrap_or_default();
        let Some(session) = self
            .store
            .for_profile(&chief.profile_id)
            .session(&previous)
            .await
        else {
            return String::new();
        };
        chief.agent = session.agent.to_string();
        if let Some(intent) = self.store.launch_intent(&previous).await {
            chief.model = intent.launched_model().into();
            chief.effort = intent.effort;
        }
        if let Some(dir) = self.local_directory(&session).await {
            let looked = dir.as_str().to_string();
            let there =
                files::outside(move |fs| fs.metadata(looked).is_ok_and(|info| info.is_dir()));
            if there.await {
                chief.cwd = SavedPath::new(dir.into_string());
            }
        }
        previous
    }

    async fn attn_used_before(&self) -> bool {
        let latest = SessionLedgerQuery {
            scope: SessionLedgerScope::All,
            limit: 1,
            ..SessionLedgerQuery::default()
        };
        match self
            .store
            .across_profiles("check whether any profile has run sessions for onboarding")
            .session_ledger(latest)
            .await
        {
            Ok(ledger) => !ledger.entries.is_empty(),
            Err(err) => {
                self.logf(&format!(
                    "chief: reading the session ledger to pick the onboarding path: {err}"
                ));
                true
            }
        }
    }

    pub async fn chief_member(&self, profile: &str) -> Option<Member> {
        let members = self.crew_members_to_find_chiefs().await.into_iter();
        let mut chiefs = members.filter(|member| member.chief);
        chiefs.find(|chief| chief.profile_id == profile)
    }

    pub(super) async fn crew_members_to_find_chiefs(&self) -> Vec<Member> {
        match self.read_crew_members().await {
            Ok(roster) => roster.members,
            Err(err) => {
                if !attnd_base::crew::members::undeclared(&err) {
                    self.logf(&format!("chief: reading the roster: {err}"));
                }
                Vec::new()
            }
        }
    }

    /// Why the profile cannot go: its Chief is in session.
    pub async fn profile_delete_refusal(&self, profile: &str) -> Result<(), StoreError> {
        let Some(chief) = self.chief_member(profile).await else {
            return Ok(());
        };
        if !self.crew_binding_live(&chief).await {
            return Ok(());
        }
        let refusal = format!(
            "{} is in session; close the chief's session first: {{attn crew close chief}}",
            chief.name
        );
        Err(StoreError::new(cli_text(&refusal)))
    }

    /// The Chief of a profile, unless it is retired.
    pub async fn chief_party(&self, profile: &str) -> Option<Party> {
        let chief = self.chief_member(profile).await?;
        chief.key.filter(|_| !chief.retired).map(Party::member)
    }
}
