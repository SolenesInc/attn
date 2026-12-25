use std::sync::Arc;

use attn_asks::automation::LaunchSpec;
use attn_foundation::command::HandlerError;
use attn_garden::crew::Member;
use attn_garden::garden::Execution;
use attn_garden::profiles::{Placement, Profile};
use attn_git::checkout::Admission;
use attn_harness::harness::{Adoption, Installation, Kind, Receipt, Request};
use attn_protocol::{Session, SessionID};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_store::StoreError;

use super::harness_events::refused;
use crate::daemon::{COMMANDS_INSTEAD, Daemon};
use crate::garden::{NoAnswer, ReopenPlan, SeedResumed, WorktreeReturn};
use crate::repositories::worktree_maintenance::ForegroundProtection;

impl Daemon {
    /// The version of its harness that a session's conversation ran on last, or "".
    pub async fn harness_version(&self, _session: &Session) -> String {
        String::new()
    }

    /// The profile that is asked for, or the one that the user used last when none is.
    pub async fn requested_or_recent_profile(
        &self,
        profile: &str,
    ) -> Result<Profile, HandlerError> {
        if profile.trim().is_empty() {
            return Ok(self.store.most_recently_used_profile().await?);
        }
        self.live_launch_profile(profile).await
    }

    /// Whether the harness of the launch works with nobody there to approve what it does.
    pub async fn accept_unattended_launch(&self, launch: &LaunchSpec) -> Result<(), HandlerError> {
        if launch.driver.is_empty() {
            let choices = self.harness_choices().await;
            let refusal =
                format!("a delegation from a shell names its harness: pass --agent, {choices}");
            return Err(refusal.into());
        }
        let harness = self.harnesses().find(&launch.driver)?;
        let Some(adapter) = &harness.terminal else {
            let id = quote(&harness.id);
            return Err(format!("agent {id} does not run in a terminal session").into());
        };
        let facts = adapter.facts();
        let prompted = Request {
            initial_prompt: true,
            ..Request::default()
        };
        harness.accept(&facts, &prompted)?;
        let (model, effort) = (&launch.model, &launch.effort);
        self.validate_harness_model_effort(&launch.driver, Kind::Terminal, model, effort)?;
        let unattended = Request {
            auto_approve: true,
            automation_executable: !launch.executable.is_empty(),
            advisor: !launch.advisor.is_empty(),
            ..Request::default()
        };
        harness.accept(&facts, &unattended)
    }

    /// Starts what shows the session's conversation again, focused, and beside the placement when there is one. Only a
    /// session that `hidden` names needs it.
    pub async fn show_hidden(
        self: &Arc<Self>,
        session: &str,
        _beside: Option<Placement>,
    ) -> Result<(), StoreError> {
        Err(StoreError::new(format!("session {session} is not hidden")))
    }

    pub async fn placement_beside(&self, session: &str) -> Option<Placement> {
        match self.store.session_placement(session).await {
            Ok(placement) => placement,
            Err(err) => {
                self.logf(&format!(
                    "reading the placement of session {session}: {err}"
                ));
                None
            }
        }
    }

    /// Whether an adapter of the harness does not know yet that its program is installed. None for a harness that this
    /// daemon does not know, as it knows none yet.
    pub async fn harness_checking(&self, agent: &str) -> Option<bool> {
        let harness = self.harnesses().find(agent).ok()?;
        for (_, adapter) in harness.adapters() {
            let health = adapter.health(self.life.ctx()).await;
            if health.installation == Installation::Unknown {
                return Some(true);
            }
        }
        Some(false)
    }

    pub async fn caller_profile(&self, session: &str) -> Result<String, String> {
        if session.is_empty() {
            let recent = self.store.most_recently_used_profile().await;
            return recent
                .map(|profile| profile.id)
                .map_err(|err| err.to_string());
        }
        let owner = self
            .store
            .session_profile_id(session)
            .await
            .map_err(|err| format!("resolve the profile of calling session {session}: {err}"))?;
        let owner = owner.trim();
        if owner.is_empty() {
            return Err("missing profile_id: every agent belongs to a profile".to_owned());
        }
        let live = self.store.live_profile(owner).await;
        live.map(|profile| profile.id)
            .map_err(|err| err.to_string())
    }

    pub async fn refuse_growing_seeds_self_close(
        &self,
        _session: &Session,
        _starting_to_wait: &str,
    ) -> Result<(), HandlerError> {
        Ok(())
    }

    /// Go's admitSessionDirectory. An empty folder is the session's own.
    pub async fn admit_session_directory(
        &self,
        _ctx: &CancelCtx,
        _session: &str,
        _folder: &str,
    ) -> Result<Admission, HandlerError> {
        Err("sessions cannot be reopened yet".into())
    }

    /// Go's reopenSessionRuntime. Only agents reopen, and none runs here yet.
    pub async fn reopen_session_runtime(
        &self,
        _protection: &ForegroundProtection,
        _plan: ReopenPlan,
    ) -> Result<SeedResumed, HandlerError> {
        Err("sessions cannot be reopened yet".into())
    }

    /// Whether the caller may close the session.
    pub async fn may_act_on_session(&self, caller: &str, target: &Session) -> bool {
        self.require_act_on_session(caller, target, "close")
            .await
            .is_ok()
    }

    /// Go's mayActOnSession: the user, the session itself, the profile's Chief, or a session that the target was delegated
    /// from.
    pub async fn require_act_on_session(
        &self,
        caller: &str,
        target: &Session,
        action: &str,
    ) -> Result<(), HandlerError> {
        let (id, profile) = (&target.id, &target.profile_id);
        if caller.is_empty() || *id == *caller {
            return Ok(());
        }
        let known = self.store.for_profile(profile).session(caller).await;
        if known.is_none() {
            return Err(format!("unknown live session {id}").into());
        }
        if self.chief_of_profile(profile).await.as_deref() == Some(caller)
            || self.in_delegation_chain(caller, profile, id).await
        {
            return Ok(());
        }
        Err(format!(
            "delegation-chain rule: a session may {action} itself or an agent in its delegation chain; the profile's chief may act on any agent. {id} ({}) is outside {caller}'s chain",
            target.label
        )
        .into())
    }

    /// Why the missing worktree of an execution cannot be put back, or None when it can.
    pub async fn worktree_return_refusal(
        &self,
        _execution: &Execution,
        _conversation: &str,
    ) -> std::result::Result<Option<String>, NoAnswer> {
        Err(NoAnswer {
            text: "worktrees cannot be put back yet".into(),
            answered: true,
        })
    }

    /// Puts a worktree back, and answers with the folder to start in.
    pub async fn return_to_worktree(
        &self,
        _ctx: &CancelCtx,
        _back: WorktreeReturn,
    ) -> Result<String, HandlerError> {
        Err("worktrees cannot be put back yet".into())
    }

    /// Why the outpost that a session runs on cannot be reached, or None when it can or the session runs here.
    pub async fn unreachable_session_reason(&self, session: &str) -> Option<String> {
        let host = self.session_machine(session).await?;
        if host == self.store.machine_id() || self.outpost_is_connected(&host).await {
            return None;
        }
        Some(self.outpost_unreachable_reason(&host).await)
    }
}

impl Daemon {
    /// Takes in a conversation that the harness's server started beside one of a session.
    pub async fn adopt_server_conversation(&self, adoption: &Adoption) -> Option<Receipt> {
        let refusal = format!(
            "adopting conversation {} is not converted: {COMMANDS_INSTEAD}",
            adoption.conversation
        );
        Some(refused(refusal.into()))
    }

    /// Gives a linked harness the session's new name.
    pub async fn link_renamed(&self, _session: &str, _label: &str) {}

    pub async fn tell_adapters_setting_changed(&self, key: &str) {
        for harness in self.harnesses().all() {
            for (_, adapter) in harness.adapters() {
                adapter.setting_changed(key).await;
            }
        }
    }
}

impl Daemon {
    pub async fn rename_session(&self, session: &str, _label: &str) -> Result<(), HandlerError> {
        Err(format!("session {session} cannot be renamed yet").into())
    }
}

/// What a member's session needs of agents. No harness starts one yet, so no member has a session here.
impl Daemon {
    /// Starts a member's next session on the harness that it has now, from the letter of the session that it ends. No session
    /// can start here, so the member stays in the one it has.
    pub async fn crew_switch_harness(
        self: &Arc<Self>,
        _: &Member,
        _: &SessionID,
    ) -> Result<SessionID, HandlerError> {
        Err("this daemon does not start agents yet".into())
    }

    /// Ends the program of a session and starts it again in its conversation.
    pub async fn reload_session(
        self: &Arc<Self>,
        session: &str,
        _cols: i64,
        _rows: i64,
    ) -> Result<(), HandlerError> {
        Err(format!("session {session} cannot be reloaded yet").into())
    }
}

/// Why a worktree can never be put back, as opposed to not now.
#[derive(Debug)]
pub struct WorktreeReturnRefused {
    pub reason: String,
}

impl std::fmt::Display for WorktreeReturnRefused {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        to.write_str(&self.reason)
    }
}

impl std::error::Error for WorktreeReturnRefused {}
