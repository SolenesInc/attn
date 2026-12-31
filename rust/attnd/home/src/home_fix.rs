//! The seed that has an agent point the home's records at folders that this machine has, and who tends it.

use std::sync::Arc;

use attn_foundation::command::{HandlerError, HomeFixArgs, Then};
use attn_foundation::config;
use attn_foundation::protocol::RefusedError;
use attn_foundation::setting::HOME_FIX_SEED;
use attn_foundation::who::{Actor, MemberKey};
use attn_garden::crew::Member;
use attn_garden::garden::{Seed, Verb, closed};
use attn_protocol::go_values::{CREW_KEY_REF_PREFIX, REFUSAL_WRONG_STATE};
use attn_protocol::{
    DelegateAssignment, DelegateAssignmentKind, DelegateMessage, HomeFixMessage, HomeFixResult,
    HomeFixResultMessage, HomePath, ProfileRef, SeedNoteMessage, SeedTransitionMessage, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};
use attn_store::HOME_BOUND_CREW;
use attn_transcript::prompts::render_text;

use crate::prelude::*;
use attnd_base::crew::failed;
use attnd_base::garden::beds::PlantedFrom;
use attnd_base::garden::planting::NewSeed;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

struct FixRequest {
    profile: String,
    /// The member to give the seed to, or empty for a new agent.
    member: String,
    session: SessionID,
    by: Option<Actor>,
}

impl FixRequest {
    pub fn source(&self) -> Option<SessionID> {
        Some(self.session.clone()).filter(|session| !session.is_empty())
    }
}

fn wrong_state(why: String) -> HandlerError {
    RefusedError::new(REFUSAL_WRONG_STATE, why).into()
}

fn asked_member(m: &HomeFixMessage) -> &str {
    m.member.as_deref().unwrap_or_default().trim()
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::home_fix_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &HomeFixMessage| {
            Box::pin(d.require_crew_request_in_profile(profile, asked_member(m)))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &HomeFixMessage, refusal| {
                let result = HomeFixResultMessage {
                    request_id: m.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..HomeFixResultMessage::new()
                };
                d.send_to_client(client, &result);
            }),
            ..Rules::default()
        },
    );
    f.catalog_legacy("home fix", |d, ctx, caller, args: HomeFixArgs| async move {
        let named = ProfileRef::new(&caller.profile);
        let profile = d.resolve_garden_profile(&caller.session, &named, "");
        let request = FixRequest {
            profile: profile.await?.id.into_inner(),
            member: args.crew.trim().into(),
            by: d.caller_actor(&caller).await,
            session: SessionID::new(caller.session.clone()),
        };
        Then::answer(&d.home_fix(&ctx, &request).await?)
    });
}

/// The folder without which the member does not start, when it is one of the missing.
fn member_cant_start(member: &Member, live: bool, paths: &[HomePath]) -> Option<String> {
    if live {
        return None;
    }
    let key = member.key.as_ref().map(MemberKey::as_str)?;
    let blocks = |path: &&HomePath| {
        path.record == HOME_BOUND_CREW
            && path.id == key
            && (path.field == "home_dir" || path.field == "cwd")
    };
    let blocked = paths.iter().find(blocks)?;
    Some(match blocked.field.as_str() {
        "home_dir" => format!("home folder {}", blocked.path),
        _ => format!("launch folder {}", blocked.path),
    })
}

fn home_path_title(path: &HomePath) -> String {
    let name = &path.name;
    match (path.record.as_str(), path.field.as_str()) {
        (HOME_BOUND_CREW, "home_dir") => format!("crew member {name}, home folder"),
        (HOME_BOUND_CREW, "cwd") => format!("crew member {name}, launch folder"),
        (HOME_BOUND_CREW, _) => format!("crew member {name}, context folder"),
        (_, "location.path") => format!("automation {name}, folder"),
        (_, "launch.executable") => format!("automation {name}, agent program"),
        _ => format!("automation {name}, clones folder"),
    }
}

fn fix_seed_entries(paths: &[HomePath]) -> String {
    let entries = paths.iter().map(|path| {
        let remote = path.remote.as_deref().filter(|remote| !remote.is_empty());
        let clone = remote.map_or_else(String::new, |remote| format!(", a clone of {remote}"));
        let title = home_path_title(path);
        let (at, effect, fix) = (&path.path, &path.effect, &path.fix);
        format!("- {title}: `{at}`{clone}\n  {effect}\n  Change it with: `{fix}`")
    });
    entries.collect::<Vec<_>>().join("\n")
}

#[methods]
impl Daemon {
    async fn home_fix_app(self: Arc<Self>, from: From<Self>, m: HomeFixMessage) {
        let member = match asked_member(&m) {
            "" => String::new(),
            member => format!("{CREW_KEY_REF_PREFIX}{member}"),
        };
        let request = FixRequest {
            profile: from.profile.clone(),
            member,
            session: SessionID::default(),
            by: Some(Actor::USER),
        };
        let fixed = self.home_fix(self.life.ctx(), &request).await;
        let mut response = HomeFixResultMessage {
            request_id: m.request_id,
            ..HomeFixResultMessage::new()
        };
        match fixed {
            Ok(result) => {
                response.success = true;
                response.result = Some(result);
            }
            Err(err) => response.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &response);
    }

    async fn home_fix(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: &FixRequest,
    ) -> Result<HomeFixResult, HandlerError> {
        let paths = self.home_fix_list(&request.profile).await?;
        let machine = self.store.self_machine().await?.name;
        if paths.is_empty() {
            return Err(wrong_state(format!(
                "every path the home's records name exists on {machine}; there is nothing to fix"
            )));
        }
        let member = match request.member.as_str() {
            "" => None,
            named => Some(self.member_to_fix(&request.profile, named, &paths).await?),
        };
        let seed = match self.open_fix_seed(&request.profile).await {
            Some(seed) if self.parties_now().await.claim_holds(&seed) => {
                let tender = match &seed.tender {
                    Some(tender) => self.party_name(tender).await,
                    None => String::new(),
                };
                return Ok(HomeFixResult {
                    seed: seed.id,
                    step_slug: seed.step_slug,
                    tender,
                    open: true,
                    session_id: None,
                });
            }
            Some(seed) => seed,
            None => {
                let planted = self.plant_fix_seed(ctx, request, &machine, &paths).await?;
                self.project_home_paths();
                planted
            }
        };
        let mut result = HomeFixResult {
            seed: seed.id,
            step_slug: seed.step_slug,
            ..HomeFixResult::default()
        };
        if let Some(member) = member {
            self.give_fix_seed_to(&member, &result.seed, request)
                .await?;
            result.tender = member.name;
            return Ok(result);
        }
        let home = config::user_home_dir().ok_or("$HOME is not defined")?;
        let delegated = DelegateMessage {
            assignment: DelegateAssignment {
                kind: DelegateAssignmentKind::Seed,
                seed_id: Some(result.seed.clone()),
                ..DelegateAssignment::default()
            },
            cwd: home,
            host: Some("home".into()),
            profile_id: Some(ProfileRef::new(&request.profile)),
            fallback: Some(true),
            label: Some("Fix paths".into()),
            source_session_id: request.source(),
            ..DelegateMessage::new()
        };
        let started = self.start_delegation(ctx, delegated, request.by.clone());
        let started = started.await.map_err(|err| {
            let seed = &result.seed;
            failed(&format!("start an agent on {machine} for {seed}"), err)
        })?;
        result.tender = "a new agent".into();
        result.session_id = Some(started.session_id);
        Ok(result)
    }

    async fn member_to_fix(
        &self,
        profile: &str,
        named: &str,
        paths: &[HomePath],
    ) -> Result<Member, HandlerError> {
        let member = self.crew_member_named(profile, named).await?;
        let live = self.crew_binding_live(&member).await;
        match member_cant_start(&member, live, paths) {
            None => Ok(member),
            Some(blocked) => Err(wrong_state(format!(
                "{} is closed and can't start until its {blocked} exists; fix that path first, or hand the list to another member or a new agent",
                member.name
            ))),
        }
    }

    async fn open_fix_seed(&self, profile: &str) -> Option<Seed> {
        let id = self
            .store
            .for_profile(profile)
            .setting(&HOME_FIX_SEED.key)
            .await;
        let id = Some(id).filter(|id| !id.is_empty())?;
        let (seed, _) = self.read_seed(&id).await.ok()?;
        (!closed(&seed.status) && seed.profile_id == profile).then_some(seed)
    }

    pub(super) async fn fix_seed_id(&self, profile: &str) -> Option<String> {
        Some(self.open_fix_seed(profile).await?.id)
    }

    async fn plant_fix_seed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: &FixRequest,
        machine: &str,
        paths: &[HomePath],
    ) -> Result<Seed, HandlerError> {
        let entries = fix_seed_entries(paths);
        let body = render_text(
            "home",
            "fix-seed",
            &[("machine", machine), ("paths", &entries)],
        );
        let asked = NewSeed {
            title: format!("Fix the home's paths that don't work on {machine}"),
            body,
            from: PlantedFrom {
                profile_id: request.profile.clone(),
                session: request.session.as_str().to_owned(),
                ..PlantedFrom::default()
            },
            ..NewSeed::default()
        };
        let planted = self.plant_seed(ctx, asked, request.by.clone()).await;
        let planted = planted.map_err(|err| failed("plant the fix seed", err.into()))?;
        let id = planted.seed.id;
        let store = self.store.for_profile(&request.profile);
        let recorded = store.set_setting(&HOME_FIX_SEED.key, &id, Vec::new());
        recorded
            .await
            .map_err(|err| failed(&format!("record fix seed {id}"), err.into()))?;
        Ok(self.read_seed(&id).await?.0)
    }

    async fn give_fix_seed_to(
        self: &Arc<Self>,
        member: &Member,
        seed: &str,
        request: &FixRequest,
    ) -> Result<(), HandlerError> {
        let tend = SeedTransitionMessage {
            seed_id: seed.into(),
            verb: Verb::Tend.as_str().into(),
            assignee: Some(member.name.clone()),
            profile_id: Some(ProfileRef::new(&request.profile)),
            source_session_id: request.source(),
            ..SeedTransitionMessage::new()
        };
        self.seed_transition(&tend, request.by.clone()).await?;
        let note = SeedNoteMessage {
            seed_id: seed.into(),
            body: render_text("home", "fix-assigned", &[("seed_id", seed)]),
            ring: Some(true),
            profile_id: Some(ProfileRef::new(&request.profile)),
            source_session_id: request.source(),
            ..SeedNoteMessage::new()
        };
        let noted = self.seed_note(&note, request.by.clone()).await;
        noted.map_err(|err| {
            let what = format!(
                "{} tends {seed}, but the note that hands it the seed failed",
                member.name
            );
            failed(&what, err.into())
        })?;
        Ok(())
    }
}
