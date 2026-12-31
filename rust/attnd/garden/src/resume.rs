//! Brings the agent of a seed back to it.

use std::sync::Arc;

use attn_foundation::sessionref;
use attn_foundation::who::{Actor, MemberKey, Party};
use attn_garden::garden::{Ask, Seed, Verb, closed};
use attn_git::checkout::LocalPath;
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_WRONG_STATE};
use attn_protocol::{ProfileID, SeedResumeMessage, SeedResumeResultMessage, SessionID};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::receive::From;

use crate::app::outcome;
use crate::prelude::*;
use attnd_base::conversations::session_reopen::NoReturn;
use attnd_base::conversations::session_reopen::runtime::ReopenPlan;
use attnd_base::garden::continuations::{Continuation, Directory, Purpose};
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_base::garden::resume::{Admitted, ClosedAgent, ResumeCause, ResumeError, SeedResumed};
use attnd_base::garden::transitions::MoveAsked;
use attnd_base::garden::waits::Scrutiny;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const RESULT: &str = "seed_resume_result";

#[methods]
impl ResumeError {
    pub fn into_error(self) -> Error {
        match self {
            ResumeError::Returning(back) => Error::Other(back.to_string()),
            ResumeError::Blocked(err)
            | ResumeError::DirectoryUnchecked(err)
            | ResumeError::NotAdmitted(err)
            | ResumeError::Failed(err) => err,
        }
    }
}

fn not_admitted(err: attn_git::Error) -> ResumeError {
    ResumeError::NotAdmitted(Error::Other(err.to_string()))
}

fn blocked<T>(reason: String) -> std::result::Result<T, ResumeError> {
    let refused = refuse::<T>(REFUSAL_WRONG_STATE, reason);
    refused.map_err(ResumeError::Blocked)
}

#[methods]
impl Daemon {
    pub async fn resume_seed(self: &Arc<Self>, id: &str, by: Option<Actor>) -> Result<SeedResumed> {
        let protection = &self.protect_seed_worktrees().await;
        let id = id.trim();
        if id.is_empty() {
            return refuse(REFUSAL_INVALID_INPUT, "seed_id is required");
        }
        let (seed, _) = self.read_seed(id).await?;
        if closed(&seed.status) {
            return refuse(
                REFUSAL_WRONG_STATE,
                format!(
                    "{} is {}; replant it before resuming its agent",
                    seed.id, seed.status
                ),
            );
        }
        let found = self.continuation(&seed, Purpose::Resume).await;
        let cause = ResumeCause::Asked(by);
        let resuming = async {
            let ctx = protection.ctx();
            let admitted = self.admit_continuation(ctx, &seed, found, false).await?;
            self.resume_admitted(protection, &seed, admitted, cause)
                .await
        };
        resuming.await.map_err(ResumeError::into_error)
    }

    /// Finds out whether the agent may come back, and has its folder ready. For mail, a missing worktree is left to the
    /// caller to put back.
    pub async fn admit_continuation(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        seed: &Seed,
        found: Option<Continuation>,
        mail: bool,
    ) -> std::result::Result<Admitted, ResumeError> {
        let executed = found
            .as_ref()
            .map(|found| found.execution.session_id.to_string())
            .unwrap_or_default();
        if let Some(member) = self.seed_resume_member(seed, &executed).await {
            return Ok(Admitted::Member(member));
        }
        let found = match self.continuation_mismatch(seed, found, mail).await {
            Ok(found) => found,
            Err(reason) => return blocked(reason),
        };
        let session = SessionID::new(executed.trim());
        if let Some(running) = self
            .store
            .for_profile(&seed.profile_id)
            .session(session.as_str())
            .await
            && self.session_live(session.as_str()).await
        {
            return Ok(Admitted::Running(Box::new(running)));
        }
        let profile = match self.reopen_block(seed, &found).await {
            Ok(profile) => profile,
            Err(reason) if found.resume_available || !found.check_failed => {
                return blocked(reason);
            }
            Err(reason) => {
                let refused = refuse::<Admitted>(REFUSAL_WRONG_STATE, reason);
                return refused.map_err(|err| match found.directory {
                    Directory::Unavailable => ResumeError::DirectoryUnchecked(err),
                    _ => ResumeError::Failed(err),
                });
            }
        };
        let mut cwd = found.execution.cwd.clone();
        let mut gone = found.directory == Directory::Missing;
        if !gone && mail && found.outpost.is_empty() {
            let local =
                LocalPath::saved_here(&cwd, "outpost is empty so the checkout is on this machine");
            let restoring = self
                .repositories
                .checkouts
                .covering_restore(local.as_str())
                .await;
            gone = restoring.is_some();
        }
        if gone {
            let back = self.execution_return(&found.execution, &found.resume).await;
            if mail {
                return Err(ResumeError::Returning(Box::new(back)));
            }
            let returned = self.return_to_worktree(ctx, back).await;
            let returned = returned.map_err(NoReturn::into_error);
            cwd = returned.map_err(not_admitted)?.cwd;
        }
        let start = self
            .admit_session_directory(ctx, session.as_str(), cwd.as_unverified_str())
            .await;
        Ok(Admitted::Closed(Box::new(ClosedAgent {
            start: start.map_err(not_admitted)?,
            session,
            profile,
        })))
    }

    pub async fn resume_admitted(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        seed: &Seed,
        admitted: Admitted,
        cause: ResumeCause,
    ) -> std::result::Result<SeedResumed, ResumeError> {
        let (session, reopening) = match admitted {
            Admitted::Member(member) => {
                return self.resume_member(protection, seed, member, cause).await;
            }
            Admitted::Running(running) => (running.id.clone(), Err(running)),
            Admitted::Closed(closed) => (closed.session, Ok((closed.profile, closed.start))),
        };
        if let ResumeCause::Asked(_) = cause {
            let claimant = Party::session(session.as_str());
            let by = Some(claimant.clone().actor());
            self.tend_for_resume(protection, &seed.id, claimant, by)
                .await?;
        }
        let (profile, start) = match reopening {
            Ok(reopening) => reopening,
            Err(running) => {
                return Ok(SeedResumed {
                    session,
                    profile: running.profile_id.into_inner(),
                    already_running: true,
                });
            }
        };
        let by_user = matches!(&cause, ResumeCause::Asked(by) if by.as_ref().and_then(Actor::party).is_none());
        let unseen = !by_user && self.bot_of_worker(session.as_str()).await.is_some();
        let plan = ReopenPlan {
            session: session.as_str().into(),
            start,
            label: seed.title.clone(),
            profile,
            starts_launching: matches!(cause, ResumeCause::Mail),
            item: match unseen {
                true => LaunchPlacement::nowhere(),
                false => LaunchPlacement::default(),
            },
            beside: None,
        };
        let reopened = self.reopen_session_runtime(protection, plan).await?;
        self.logf(&format!(
            "resume: reopened seed {} as session {session}",
            quote(&seed.id)
        ));
        Ok(SeedResumed {
            session: SessionID::new(reopened.session),
            profile: reopened.profile,
            already_running: false,
        })
    }

    async fn tend_for_resume(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        id: &str,
        claimant: Party,
        by: Option<Actor>,
    ) -> Result<()> {
        let tend = MoveAsked {
            id,
            verb: Verb::Tend,
            ask: Ask {
                actor: by,
                claimant: Some(claimant),
                ..Ask::default()
            },
            comment: "",
            expected: None,
        };
        self.move_seed_protected(protection, tend).await.map(|_| ())
    }

    async fn resume_member(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        seed: &Seed,
        member: MemberKey,
        cause: ResumeCause,
    ) -> std::result::Result<SeedResumed, ResumeError> {
        if let Some(retired) = self.retired_member_refusal(&member).await {
            return Err(ResumeError::Blocked(retired.into()));
        }
        if let ResumeCause::Asked(by) = cause
            && seed.tender.is_none()
        {
            let claimant = Party::member(member.clone());
            self.tend_for_resume(protection, &seed.id, claimant, by)
                .await?;
        }
        let started = self.crew_start(&member).await?;
        Ok(SeedResumed {
            session: started.session_id,
            profile: match started.profile_id.is_empty() {
                true => seed.profile_id.clone(),
                false => started.profile_id.into_inner(),
            },
            already_running: started.already_in_session,
        })
    }

    async fn profile_name(&self, id: &str) -> String {
        let profile = self.store.get_profile(id).await;
        quote(&profile.map(|profile| profile.name).unwrap_or_default())
    }

    /// Whether the saved conversation is this seed's to go on with, with the reason when it is not.
    async fn continuation_mismatch(
        &self,
        seed: &Seed,
        found: Option<Continuation>,
        mail: bool,
    ) -> std::result::Result<Continuation, String> {
        let id = &seed.id;
        let nothing = format!("{id} has no agent conversation to resume");
        let Some(found) = found else {
            return Err(match &seed.tender {
                Some(tender) => format!(
                    "{id} was tended by {}, but no continuation was saved",
                    self.party_name(tender).await
                ),
                None => nothing,
            });
        };
        let session = found.execution.session_id.as_str().trim();
        if session.is_empty() {
            return Err(nothing);
        }
        let tender = seed.tender.as_ref().and_then(Party::as_session);
        let tender = tender.unwrap_or_default();
        if mail && tender != session {
            return Err(format!(
                "{id} names session {} as its tender, but its saved conversation is session {}'s; resume it from the Garden to choose",
                sessionref::short(tender),
                sessionref::short(session)
            ));
        }
        let existing = self
            .store
            .across_profiles("seed resume detects when previous agent moved to another profile")
            .session(session)
            .await;
        if let Some(existing) =
            existing.filter(|existing| existing.profile_id.as_str() != seed.profile_id)
        {
            return Err(format!(
                "seed {id} belongs to profile {}; its previous agent now belongs to profile {}: hand the seed to a new agent in its own profile",
                self.profile_name(&seed.profile_id).await,
                self.profile_name(existing.profile_id.as_str()).await
            ));
        }
        Ok(found)
    }

    /// The profile that the conversation would reopen in, or why it may not.
    async fn reopen_block(
        &self,
        seed: &Seed,
        found: &Continuation,
    ) -> std::result::Result<String, String> {
        let id = &seed.id;
        if !found.resume_available {
            let reason = match found.resume_reason.trim() {
                "" => "the original conversation is unavailable",
                reason => reason,
            };
            return Err(format!("{id} cannot resume: {reason}"));
        }
        let session = found.execution.session_id.as_str().trim();
        let profile = self.store.session_profile_id(session).await;
        let profile = profile.unwrap_or_else(|err| {
            self.logf(&format!(
                "reopen: reading the profile of session {session}: {err}"
            ));
            ProfileID::default()
        });
        let deleted = match profile.is_empty() {
            true => true,
            false => {
                let read = self.store.get_profile(profile.as_str()).await;
                read.map_or(true, |read| read.deleted())
            }
        };
        if deleted {
            return Err(format!("{id} cannot resume: its profile was deleted"));
        }
        if profile.as_str() != seed.profile_id {
            return Err(format!(
                "seed {id} belongs to profile {}; its conversation would reopen in profile {}: hand the seed to a new agent in its own profile",
                self.profile_name(&seed.profile_id).await,
                self.profile_name(profile.as_str()).await
            ));
        }
        Ok(profile.into_inner())
    }

    /// Why the closed tender of a seed could not come back when its wait ends.
    pub async fn resume_risk(self: &Arc<Self>, seed: &Seed, scrutiny: Scrutiny) -> Option<String> {
        let found = self.continuation(seed, Purpose::Wake(scrutiny)).await;
        let found = match self.continuation_mismatch(seed, found, true).await {
            Ok(found) => found,
            Err(reason) => return Some(reason),
        };
        if found.check_failed {
            return None;
        }
        self.reopen_block(seed, &found).await.err()
    }

    pub async fn seed_resume_from_app(self: Arc<Self>, from: From<Self>, m: SeedResumeMessage) {
        let Some((m, _)) = self.scoped_for_app(&from, m, false).await else {
            return;
        };
        let resumed = self.resume_seed(&m.seed_id, Some(Actor::USER)).await;
        let (resumed, error) = outcome(resumed);
        let mut reply = SeedResumeResultMessage {
            event: RESULT.into(),
            request_id: m.request_id.unwrap_or_default(),
            success: error.is_none(),
            error,
            ..SeedResumeResultMessage::default()
        };
        if let Some(resumed) = resumed {
            reply.already_running = resumed.already_running.then_some(true);
            reply.profile_id = Some(ProfileID::new(resumed.profile));
            reply.session_id = Some(resumed.session);
        }
        self.send_to_client(&from.client, &reply);
    }
}
