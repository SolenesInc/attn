use std::sync::Arc;

use attn_asks::automation::LaunchSpec;
use attn_foundation::command::HandlerError;
use attn_garden::profiles::{Placement, Profile};
use attn_harness::harness::{ConversationRef, Installation, Kind, Request};
use attn_protocol::{LinkRenameMessage, ProfileID, Session, SessionLedgerEntry};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;

use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The version of its harness that a session's conversation ran on last, or "".
    pub async fn harness_version(&self, session: &Session) -> String {
        let Session {
            id, agent, kind, ..
        } = session;
        let kind = Kind::from_wire(kind).unwrap_or(Kind::Terminal);
        let conversation = ConversationRef {
            harness: agent.clone(),
            session: id.clone(),
            ..ConversationRef::default()
        };
        let conversations = self.adapter_of(agent, kind).conversations();
        conversations.version(&conversation).await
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

    pub async fn placement_beside(&self, session: &str) -> Option<Placement> {
        match self
            .store
            .across_profiles("read placement beside session")
            .session_placement(session)
            .await
        {
            Ok(placement) => placement,
            Err(err) => {
                self.logf(&format!(
                    "reading the placement of session {session}: {err}"
                ));
                None
            }
        }
    }

    pub async fn placement_beside_bot(&self, worker: &str) -> Option<Placement> {
        let bot = self.bot_of_worker(worker).await?;
        self.placement_beside(&bot.session_id).await
    }

    pub async fn decorate_ledger_entry_hidden(&self, entry: &mut SessionLedgerEntry) {
        if entry.closed_at.as_deref().unwrap_or_default().is_empty()
            && self.shows_nowhere(entry.id.as_str()).await
        {
            entry.hidden = Some(true);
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

    pub async fn caller_profile(&self, session: &str) -> Result<ProfileID, String> {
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
        let owner = owner.as_str().trim();
        if owner.is_empty() {
            return Err("missing profile_id: every agent belongs to a profile".to_owned());
        }
        let live = self.store.live_profile(owner).await;
        live.map(|profile| profile.id)
            .map_err(|err| err.to_string())
    }

    /// Whether the caller may close the session.
    pub async fn may_act_on_session(&self, caller: &str, target: &Session) -> bool {
        self.require_act_on_session(caller, target, "close")
            .await
            .is_ok()
    }

    /// The user, the session itself, the profile's Chief, or a session that the target was delegated
    /// from.
    pub async fn require_act_on_session(
        &self,
        caller: &str,
        target: &Session,
        action: &str,
    ) -> Result<(), HandlerError> {
        let (id, profile) = (&target.id, &target.profile_id);
        if caller.is_empty() || id.as_str() == caller {
            return Ok(());
        }
        let known = self
            .store
            .for_profile(profile.as_str())
            .session(caller)
            .await;
        if known.is_none() {
            return Err(format!("unknown live session {id}").into());
        }
        if self
            .chief_of_profile(profile.as_str())
            .await
            .as_ref()
            .map(attn_protocol::SessionID::as_str)
            == Some(caller)
            || self
                .in_delegation_chain(caller, profile.as_str(), id.as_str())
                .await
        {
            return Ok(());
        }
        Err(format!(
            "delegation-chain rule: a session may {action} itself or an agent in its delegation chain; the profile's chief may act on any agent. {id} ({}) is outside {caller}'s chain",
            target.label
        )
        .into())
    }

    /// Why the outpost that a session runs on cannot be reached, or None when it can or the session runs here.
    pub async fn unreachable_session_reason(&self, session: &str) -> Option<String> {
        let host = self.session_machine(session).await?;
        if host == self.store.machine_id() || self.outpost_is_connected(&host).await {
            return None;
        }
        Some(self.outpost_unreachable_reason(&host).await)
    }

    /// Gives a linked harness the session's new name.
    pub async fn link_renamed(self: &Arc<Self>, session: &str, label: &str) {
        let renamed = LinkRenameMessage {
            session_id: attn_protocol::SessionID::new(session),
            label: label.into(),
            ..LinkRenameMessage::new()
        };
        let ctx = CancelCtx::background();
        if let Err(err) = self.call::<_, Nothing>(&ctx, renamed).await {
            self.logf(&format!("link rename: session={session}: {err}"));
        }
    }

    pub async fn tell_adapters_setting_changed(&self, key: &str) {
        for harness in self.harnesses().all() {
            for (_, adapter) in harness.adapters() {
                adapter.setting_changed(key).await;
            }
        }
    }
}
