use std::sync::Arc;

use attn_foundation::command::{
    AgentReloadArgs, CODE_NO_SENDER, CODE_NOT_CHIEF, CODE_SESSION_NOT_FOUND, Caller, HandlerError,
    Then, refuse, usage,
};
use attn_foundation::protocol::AGENT_SHELL;
use attn_protocol::{AgentReloadOutcome, AgentReloadResult, Session};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;

use crate::prelude::*;
use attnd_base::sessions::session_resolve::{NotOneSession, several_named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("agent reload", Daemon::run_agent_reload);
}

#[methods]
impl Daemon {
    async fn run_agent_reload(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: AgentReloadArgs,
    ) -> Result<Then, HandlerError> {
        if args.all != args.targets.is_empty() {
            return Err(usage("name one or more sessions or crew members, or use {all}").into());
        }
        if args.targets.iter().any(|target| target.trim().is_empty()) {
            return Err(usage("target cannot be empty").into());
        }
        if caller.session.is_empty() {
            let refusal = "no caller; run inside a session or pass --source-session <id>";
            return Err(refuse(CODE_NO_SENDER, refusal).into());
        }
        let Some(source) = self.session_of_caller(&caller).await else {
            let unknown = format!(
                "the caller {} is not a session on this daemon",
                quote(&caller.session)
            );
            return Err(refuse(CODE_SESSION_NOT_FOUND, unknown).into());
        };
        let named = match args.all {
            true => self.agents_of_chief(&source).await?,
            false => args.targets,
        };

        let mut outcomes = Vec::new();
        let mut targets: Vec<Session> = Vec::new();
        for named in named {
            match self
                .agent_to_reload(&named, source.profile_id.as_str())
                .await
            {
                Ok(target) if targets.iter().any(|known| known.id == target.id) => {}
                Ok(target) => targets.push(target),
                Err(err) => outcomes.push(AgentReloadOutcome {
                    target: named,
                    error: Some(err.to_string()),
                    ..AgentReloadOutcome::default()
                }),
            }
        }
        targets.sort_by_key(|target| target.id == source.id);
        for target in targets {
            let error = self.reload_for(source.id.as_str(), &target).await.err();
            outcomes.push(AgentReloadOutcome {
                target: target.id.to_string(),
                session_id: Some(target.id),
                success: error.is_none(),
                error: error.map(|err| err.to_string()),
            });
        }
        Then::answer(&AgentReloadResult { outcomes })
    }

    async fn reload_for(
        self: &Arc<Self>,
        caller: &str,
        target: &Session,
    ) -> Result<(), HandlerError> {
        self.require_act_on_session(caller, target, "reload")
            .await?;
        Box::pin(self.reload_session(target.id.as_str(), 80, 24)).await
    }

    /// The agents of the profile, for its Chief.
    async fn agents_of_chief(&self, caller: &Session) -> Result<Vec<String>, HandlerError> {
        let profile = &caller.profile_id;
        if self.chief_of_profile(profile.as_str()).await.as_ref() != Some(&caller.id) {
            let refusal = "only the profile's chief may reload {all}";
            return Err(refuse(CODE_NOT_CHIEF, refusal).into());
        }
        let mut sessions = self.store.for_profile(profile.as_str()).sessions("").await;
        sessions.retain(|session| session.agent != AGENT_SHELL);
        let mut agents: Vec<String> = sessions
            .into_iter()
            .map(|session| session.id.into_inner())
            .collect();
        agents.sort();
        Ok(agents)
    }

    async fn agent_to_reload(&self, named: &str, profile: &str) -> Result<Session, HandlerError> {
        let store = self.store.for_profile(profile);
        if let Some(member) = self.crew_member_in(profile, named).await? {
            let session = store.session(member.binding_session.as_str()).await;
            return match session {
                Some(session) if self.crew_binding_live(&member).await => Ok(session),
                _ => Err(format!(
                    "crew member {} is between sessions; reload does not start sessions for members",
                    member.name
                )
                .into()),
            };
        }
        let found = match self.resolve_live_target_session(named, profile).await {
            Ok(found) => store.session(&found.id).await,
            Err(NotOneSession::SeveralNamed(sessions)) => {
                return Err(several_named(named, &sessions).into());
            }
            Err(NotOneSession::Ambiguous) => {
                let named = quote(named.trim());
                return Err(format!(
                    "{named} matches more than one session; give more of the full id"
                )
                .into());
            }
            Err(NotOneSession::NotFound | NotOneSession::Failed(_)) => None,
        };
        match found {
            Some(shell) if shell.agent == AGENT_SHELL => {
                Err(format!("{named} is a shell, not an agent").into())
            }
            Some(session) => Ok(session),
            None => Err(format!(
                "no session or crew member in session matches {} in the caller's profile",
                quote(named)
            )
            .into()),
        }
    }
}
