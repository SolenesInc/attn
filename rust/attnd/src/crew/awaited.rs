use std::time::SystemTime;

use attn_foundation::command::HandlerError;
use attn_foundation::protocol::cli_text;
use attn_foundation::setting::{BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, parse_bool};
use attn_foundation::who::{MemberKey, Party};
use attn_garden::crew::{COLLECTION_MEMBERS, Member, validate_id};
use attn_protocol::PR;
use attn_rt::CancelCtx;
use attn_rt::docstore::DocError;
use attn_rt::files::{self, Fs};
use attn_rt::golang::{parse_rfc3339, quote};
use attn_rt::receive::Denied;
use attn_store::{RoutineChat, StoreError};

use crate::daemon::Daemon;

/// The namespace of the crew's documents, and what a caller is told to use instead.
pub const NAMESPACE: (&str, &str) = (
    "core/crew",
    "use attn crew commands to read or change crew in your profile",
);

/// Held while a step must not run beside an automation. None runs yet, so it holds nothing.
pub struct AutomationsHeld;

const NO_CREW: &str = "this daemon does not read the crew yet";

pub fn validate_crew_letter_path(_: &Fs, _: &str, _: &Member, _: &str) -> Result<(), String> {
    Err(NO_CREW.into())
}

/// When the letter with that name was filed.
pub fn crew_handoff_time(filename: &str) -> Result<SystemTime, String> {
    const LAYOUT: &str = "2006-01-02T15-04Z";
    let stamp = filename
        .split_at_checked(LAYOUT.len())
        .filter(|(_, rest)| rest.starts_with('-') && rest.ends_with(".md"));
    let Some((stamp, _)) = stamp else {
        return Err(format!(
            "handoff filename {} does not carry a {LAYOUT} UTC date",
            quote(filename)
        ));
    };
    let (minute, zone) = stamp.split_at(LAYOUT.len() - 1);
    let (hour, minutes) = minute.rsplit_once('-').unwrap_or_default();
    parse_rfc3339(&format!("{hour}:{minutes}:00{zone}"))
        .ok_or_else(|| format!("handoff filename {} has an invalid date", quote(filename)))
}

impl Daemon {
    pub async fn holding_automations(&self) -> AutomationsHeld {
        AutomationsHeld
    }

    /// Why the profile cannot go: its Chief is in session. No Chief is started here.
    pub async fn profile_delete_refusal(&self, _: &str) -> Result<(), StoreError> {
        Ok(())
    }

    /// Gives each profile that has none its Chief, and names those that got one. No Chief is made yet.
    pub async fn ensure_chiefs_deferred(&self) -> Vec<String> {
        Vec::new()
    }

    /// How many members of the profile still have a home on disk, besides its Chief and those that retired.
    pub async fn crew_members_with_homes(&self, profile: &str) -> Result<i64, StoreError> {
        let identities = self.store.crew_identities().await?;
        let members = self
            .documents
            .collection(NAMESPACE.0, COLLECTION_MEMBERS)
            .await;
        let members = match members {
            Err(DocError::Undeclared { .. }) => return Ok(0),
            members => self.documents.all(&members?).await?,
        };
        let root = self.data_root.to_string_lossy().into_owned();
        let homes = members.iter().filter_map(|document| {
            let member = Member::decode(document.body.as_bytes()).map_err(|err| {
                self.logf(&format!(
                    "crew: member {} has an unreadable record: {err}",
                    document.id
                ))
            });
            let member = member.ok()?;
            let invalid = validate_id(&member.id).err();
            if invalid.is_some() || member.id != document.id {
                self.logf(&format!(
                    "crew: member {} has an invalid identity {}: {}",
                    document.id,
                    quote(&member.id),
                    invalid.as_deref().unwrap_or("<nil>")
                ));
                return None;
            }
            let identity = identities.get(&member.id)?;
            let counts = identity.profile_id == profile && !identity.retired && !identity.chief;
            counts.then(|| member.home_dir(&root))
        });
        let homes: Vec<String> = homes.collect();
        let kept = files::run(move |fs| {
            homes
                .iter()
                .filter(|home| fs.metadata(home).is_ok())
                .count()
        });
        Ok(kept.await as i64)
    }

    /// Starts the automations that wait for a review request. None runs yet.
    pub async fn observe_github_review_requests(&self, _: &str, _: &[PR], _: SystemTime) {}

    /// Starts what the automations missed while the home was away. None runs yet.
    pub async fn recover_automations(&self, _: &CancelCtx) {}

    pub fn bots_on(&self) -> bool {
        let needed = [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED];
        needed
            .iter()
            .all(|setting| parse_bool(&self.setting(setting)))
    }

    pub async fn routine_chat_of_session(&self, session: &str) -> Option<RoutineChat> {
        let chat = self
            .store
            .routine_chat_of_session(&session.to_string())
            .await;
        chat.unwrap_or_else(|err| {
            self.logf(&format!(
                "routines: read the routine of session {session}: {err}"
            ));
            None
        })
    }

    /// Whether the session is the chat of a routine, which outlives its tile while bots are on.
    pub async fn keeps_routine_chat(&self, session: &str) -> bool {
        self.bots_on() && self.routine_chat_of_session(session).await.is_some()
    }

    /// The member with this key. No crew is read yet.
    /// The session that the party runs in now. No member runs in one yet.
    pub async fn live_session_of(&self, party: &Party) -> Option<String> {
        let session = party.as_session()?;
        self.store.session(session).await?;
        Some(session.to_owned())
    }

    pub async fn crew_member(&self, _key: &str) -> Option<Member> {
        None
    }

    /// The crew of every profile. No home of a member is read yet. A daemon that has members says so, because what nobody
    /// in the crew points at is deleted.
    pub async fn read_crew_members(&self) -> Result<Vec<Member>, String> {
        let known = self.store.crew_identities().await;
        match known.map_err(|err| err.to_string())?.is_empty() {
            true => Ok(Vec::new()),
            false => Err(NO_CREW.into()),
        }
    }

    pub async fn validate_crew_handoffs_dir(&self, _: &Member) -> Result<String, String> {
        Err(NO_CREW.into())
    }

    pub async fn crew_member_in(
        &self,
        _profile: &str,
        _named: &str,
    ) -> Result<Option<Member>, HandlerError> {
        Ok(None)
    }

    pub async fn crew_member_keyed(&self, _named: &str) -> Option<Member> {
        None
    }

    pub async fn crew_profile_id(&self, key: &MemberKey) -> String {
        let profile = self.store.crew_profile(key.as_str()).await;
        profile.unwrap_or_else(|err| {
            self.logf(&format!("crew: reading the profile of {key}: {err}"));
            String::new()
        })
    }

    /// A member of no profile is refused by the command itself.
    pub async fn require_crew_request_in_profile(
        &self,
        selected: &str,
        named: &str,
    ) -> Result<(), Denied> {
        let named = named.trim();
        if named.is_empty() || matches!(self.crew_member_in(selected, named).await, Ok(Some(_))) {
            return Ok(());
        }
        let elsewhere = self.crew_member_keyed(named).await;
        if !elsewhere
            .is_some_and(|member| !member.profile_id.is_empty() && member.profile_id != selected)
        {
            return Ok(());
        }
        let profile = self.store.get_profile(selected).await;
        let profile = profile.map(|profile| profile.name).unwrap_or_default();
        let profile = if profile.is_empty() {
            selected
        } else {
            &profile
        };
        Err(Denied {
            reason: cli_text(&format!(
                "no crew member named {} in profile {}; {{attn crew list}} names the roster",
                quote(named),
                quote(profile)
            ))
            .into_owned(),
        })
    }
}
