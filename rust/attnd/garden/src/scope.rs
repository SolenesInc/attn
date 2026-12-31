use attn_foundation::protocol::{RefusedError, refusal_of};
use attn_foundation::setting::{Setting, parse_bool};
use attn_garden::garden::{COLLECTION_SEEDS, NAMESPACE, Seed, closed, validate_id};
use attn_garden::profiles::Profile;
use attn_protocol::go_values::{DOC_MAX_LIMIT, REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND};
use attn_protocol::{ProfileID, ProfileRef};
use attn_rt::docstore::{Filter, Query, Sort};
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;
use attn_rt::receive::Denied;

use crate::prelude::*;
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_base::garden::scope::{Scope, named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub fn of_profile(profile: &str) -> Vec<Filter> {
    match profile {
        "" => Vec::new(),
        profile => vec![Filter {
            field: "profile_id".into(),
            op: "eq".into(),
            value: profile.into(),
        }],
    }
}

#[methods]
impl Daemon {
    pub fn is_on(&self, feature: &Setting) -> bool {
        parse_bool(&self.setting(feature))
    }

    /// The profile that a caller without a session chooses, which is the only one when it names none.
    pub async fn requested_profile(&self, requested: &ProfileRef) -> Result<Profile> {
        let live = self.store.list_profiles(false).await?;
        let requested = requested.as_str().trim();
        let chosen = match requested {
            "" => live.first().filter(|_| live.len() == 1),
            _ => live
                .iter()
                .find(|profile| profile.id.as_str() == requested)
                .or_else(|| {
                    let named = |profile: &&Profile| equal_fold(&profile.name, requested);
                    live.iter().find(named)
                }),
        };
        if let Some(chosen) = chosen {
            return Ok(chosen.clone());
        }
        let choices: Vec<String> = live.iter().map(named).collect();
        refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "choose --profile <name|id>; available profiles: {}",
                choices.join(", ")
            ),
        )
    }

    async fn session_profile(&self, session: &str) -> Result<Profile> {
        let profile = self.store.session_profile_id(session).await;
        let profile = profile.map_err(|err| {
            Error::Other(format!(
                "resolve the profile of calling session {session}: {err}"
            ))
        })?;
        match profile.as_str().trim() {
            "" => Err(Error::Other(
                "missing profile_id: every agent belongs to a profile".into(),
            )),
            profile => Ok(self.store.live_profile(profile).await?),
        }
    }

    pub async fn resolve_garden_profile(
        &self,
        session: &str,
        requested: &ProfileRef,
        selected: &str,
    ) -> Result<Profile> {
        let session = session.trim();
        if session.is_empty() {
            return match selected {
                "" => self.requested_profile(requested).await,
                selected => Ok(self.store.live_profile(selected).await?),
            };
        }
        let caller = self.session_profile(session).await?;
        if !requested.as_str().trim().is_empty() {
            self.require_same_profile(&caller, requested).await?;
        }
        Ok(caller)
    }

    async fn require_same_profile(&self, own: &Profile, requested: &ProfileRef) -> Result<()> {
        let chosen = self.requested_profile(requested).await?;
        if chosen.id == own.id {
            return Ok(());
        }
        refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "source session belongs to profile {}; --profile names profile {}",
                named(own),
                named(&chosen)
            ),
        )
    }

    /// Refuses a named profile that is not the session's own.
    pub async fn require_own_profile(&self, own: &str, requested: &ProfileRef) -> Result<()> {
        let own = self.requested_profile(&ProfileRef::new(own)).await?;
        self.require_same_profile(&own, requested).await
    }

    /// An archive also shows the closed seeds of a deleted profile.
    /// Refuses a seed of another profile. What names no seed is for the handler to refuse.
    pub async fn require_seed_ref_in_profile(
        &self,
        profile: &str,
        named: Option<&str>,
        archive: bool,
    ) -> std::result::Result<(), Denied> {
        let named = named.unwrap_or_default().trim();
        if self.read_seed(named).await.is_err() {
            return Ok(());
        }
        let own = self.require_seed_in_profile(named, profile, archive).await;
        own.map_err(|err| Denied {
            reason: err.to_string(),
            refusal: refusal_of(&err),
        })
    }

    pub async fn require_seed_in_profile(
        &self,
        id: &str,
        profile: &str,
        archive: bool,
    ) -> Result<()> {
        let (seed, _) = self.read_seed(id).await?;
        if seed.profile_id == profile {
            return Ok(());
        }
        let owner = self.store.get_profile(&seed.profile_id).await?;
        if archive && owner.deleted() && closed(&seed.status) {
            return Ok(());
        }
        let caller = self.store.get_profile(profile).await?;
        let text = format!(
            "seed {id} belongs to profile {}; caller belongs to profile {}",
            named(&owner),
            named(&caller)
        );
        Err(Error::Elsewhere {
            seed: seed.id,
            refused: RefusedError::new(REFUSAL_NOT_FOUND, text),
        })
    }

    /// Resolves what a request names within one profile. `selected` is the profile that an app shows, or the empty string.
    pub async fn scope(
        &self,
        mut asked: Scope,
        selected: &str,
        archive: bool,
    ) -> Result<Scope<ProfileID>> {
        if !selected.is_empty() && !asked.profile.as_str().trim().is_empty() {
            let chosen = self.requested_profile(&asked.profile).await?;
            if chosen.id.as_str() != selected {
                return self
                    .refuse_other_app("request names", &chosen, selected)
                    .await;
            }
        }
        let profile = self
            .resolve_garden_profile(&asked.session, &asked.profile, selected)
            .await?;
        if !selected.is_empty() && profile.id.as_str() != selected {
            return self
                .refuse_other_app("source session belongs to", &profile, selected)
                .await;
        }
        let references = [
            &mut asked.seed,
            &mut asked.to_seed,
            &mut asked.part_of,
            &mut asked.discovered_from,
            &mut asked.plot,
        ];
        for reference in references {
            if reference.is_empty() {
                continue;
            }
            let id = self
                .resolve_seed_ref(reference, profile.id.as_str())
                .await?;
            self.require_seed_in_profile(&id, profile.id.as_str(), archive)
                .await?;
            *reference = id;
        }
        if !asked.member.is_empty() {
            let member = match self
                .crew_member_in(profile.id.as_str(), &asked.member)
                .await?
            {
                None => self.crew_member_keyed(&asked.member).await,
                member => member,
            };
            if let Some(member) = member {
                asked.member = member.id;
            }
        }
        Ok(asked.resolved_to(profile.id))
    }

    async fn refuse_other_app<T>(&self, what: &str, chosen: &Profile, selected: &str) -> Result<T> {
        let owner = self.store.get_profile(selected).await?;
        refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{what} profile {}; app belongs to profile {}",
                quote(&chosen.name),
                quote(&owner.name)
            ),
        )
    }

    /// The id of the seed that an id or a slug names.
    pub async fn resolve_seed_ref(&self, reference: &str, profile: &str) -> Result<String> {
        let reference = reference.trim();
        if validate_id(reference).is_ok() {
            return Ok(reference.into());
        }
        let mut filters = of_profile(profile);
        filters.push(Filter {
            field: "step_slug".into(),
            op: "eq".into(),
            value: reference.into(),
        });
        let query = Query {
            namespace: NAMESPACE.into(),
            collection: COLLECTION_SEEDS.into(),
            filters,
            sort: Some(Sort {
                field: "created_at".into(),
                desc: true,
            }),
            limit: DOC_MAX_LIMIT,
            ..Query::default()
        };
        let found = self.documents.query(query).await?.documents;
        match found.as_slice() {
            [] => refuse(
                REFUSAL_NOT_FOUND,
                format!(
                    "{} is neither a seed id nor the slug of a seed in this profile: a seed id is \"s-\" followed by 6 characters, like s-7k3f9m; `{{attn seed search <words>}}` finds a seed by what it says",
                    quote(reference)
                ),
            ),
            [only] => Ok(only.id.clone()),
            several => {
                let mut matches = String::new();
                for doc in several {
                    let seed = Seed::decode(doc.body.as_bytes())?;
                    matches += &format!("\n  {}  {}  {}", seed.id, seed.status, seed.title);
                }
                refuse(
                    REFUSAL_INVALID_INPUT,
                    format!(
                        "the slug {reference} names {} seeds in this profile, so name one by its id:{matches}",
                        several.len()
                    ),
                )
            }
        }
    }

    pub async fn seed_birth_profile(&self, seed: &Seed) -> Result<String> {
        if !seed.profile_id.is_empty() {
            return Ok(seed.profile_id.clone());
        }
        let planter = seed.planter.as_ref().and_then(|planter| planter.party());
        let session = planter.as_ref().and_then(|planter| planter.as_session());
        let tender = || seed.tender.as_ref().and_then(|tender| tender.as_session());
        let session = session.or_else(tender).map(|id| id.to_string());
        let profile = self
            .resolve_garden_profile(&session.unwrap_or_default(), &ProfileRef::default(), "")
            .await?;
        Ok(profile.id.into_inner())
    }
}
