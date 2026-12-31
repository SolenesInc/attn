use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_garden::crew::Member;
use attn_protocol::{
    AgentMsgStatus, CrewApplyMessage, CrewApplyOutcome, CrewApplyResult, CrewApplyResultMessage,
    ProfileRef, Session, SessionID, session_id,
};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};
use attn_transcript::prompts::render_text;

use crate::chief_member::member_has_no_harness;
use crate::crew_close::notice;
use crate::members::crew_runs_own;
use crate::prelude::*;
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::crew_apply_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &CrewApplyMessage| {
            Box::pin(d.require_crew_request(
                profile,
                profile_asked(&m.profile_id),
                m.source_session_id.as_ref().map(SessionID::as_str),
                &m.member,
            ))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(
                |d: &Daemon, client: &Arc<WsClient>, m: &CrewApplyMessage, refusal: &Refusal| {
                    let refused = CrewApplyResultMessage {
                        request_id: m.request_id.clone().unwrap_or_default(),
                        error: Some(refusal.reason().into()),
                        ..CrewApplyResultMessage::new()
                    };
                    d.send_to_client(client, &refused);
                },
            ),
            ..Rules::default()
        },
    );
}

/// The session whose settings change, or the answer when the member is in none.
pub enum Target {
    Session(Box<(Member, Session)>),
    Between(CrewApplyResult),
}

#[methods]
impl Daemon {
    async fn crew_apply_app(self: Arc<Self>, from: From<Self>, m: CrewApplyMessage) {
        let asker = CrewAsker {
            session: m
                .source_session_id
                .map(SessionID::into_inner)
                .unwrap_or_default(),
            profile: ProfileRef::new(&from.profile),
        };
        let applied = self.crew_apply(&asker, &m.member).await;
        let mut answer = CrewApplyResultMessage::new();
        answer.request_id = m.request_id.unwrap_or_default();
        answer.success = applied.is_ok();
        match applied {
            Ok(applied) => answer.result = Some(applied),
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    /// Brings the member's saved settings into its session: in place, or through its letter when the harness changes.
    pub(super) async fn crew_apply(
        self: &Arc<Self>,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<CrewApplyResult, HandlerError> {
        let (member, session) = match self.crew_apply_target(asker, named).await? {
            Target::Session(found) => *found,
            Target::Between(result) => return Ok(result),
        };
        if member.harness().is_empty() {
            return Err(member_has_no_harness(&member).into());
        }
        if crew_runs_own(&member, &session.agent, &session.kind) {
            return self.crew_apply_in_place(member, session.id).await;
        }
        self.crew_request_harness_switch(member, session.id).await
    }

    async fn crew_apply_target(
        &self,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<Target, HandlerError> {
        let _starting = self.crew.starts.lock().await;
        let member = self.crew_asked_member(asker, named).await?;
        let live = self.crew_live_session(&member).await?;
        let store = self.store.for_profile(&member.profile_id);
        let session = match &live {
            Ok(session) => store.session(session.as_str()).await,
            Err(_) => None,
        };
        let Some(session) = session else {
            let between = live.err().unwrap_or_default();
            return Ok(Target::Between(CrewApplyResult {
                member: member.id,
                name: member.name,
                outcome: CrewApplyOutcome::BetweenSessions,
                detail: format!("{between}; its next session uses the saved settings"),
                ..CrewApplyResult::default()
            }));
        };
        self.require_act_on_session(&asker.session, &session, "apply settings to")
            .await?;
        Ok(Target::Session(Box::new((member, session))))
    }

    async fn crew_apply_in_place(
        self: &Arc<Self>,
        member: Member,
        session: SessionID,
    ) -> Result<CrewApplyResult, HandlerError> {
        self.clear_crew_switching(&member.id).await;
        let (name, short) = (
            member.name.clone(),
            session_id::short(session.as_str()).into_owned(),
        );
        let reloaded = self.reload_session(session.as_str(), 80, 24).await;
        reloaded.map_err(|err| {
            attnd_base::crew::failed(&format!("reload {name}'s session {short}"), err)
        })?;
        let charter = member.charter_path(&self.data_root_text());
        let prompt = render_text("crew", "settings-applied", &[("charter_path", &charter)]);
        let asked = self.send_to_inbox(notice(session.as_str(), prompt)).await;
        asked.map_err(|err| {
            let what = format!(
                "{name}'s session {short} reloaded, but asking it to reread its charter failed"
            );
            attnd_base::crew::failed(&what, err)
        })?;
        Ok(CrewApplyResult {
            detail: format!(
                "Reloaded {name}'s session {short} in place on {} with its saved settings; its conversation continues",
                member.harness()
            ),
            member: member.id,
            name,
            outcome: CrewApplyOutcome::Reloaded,
            session_id: Some(session),
            delivery_status: None,
        })
    }

    async fn crew_request_harness_switch(
        &self,
        member: Member,
        session: SessionID,
    ) -> Result<CrewApplyResult, HandlerError> {
        self.mark_crew_switching(&member, &session).await?;
        let (name, short) = (
            member.name.clone(),
            session_id::short(session.as_str()).into_owned(),
        );
        let harness = member.harness();
        let carries = self
            .session_carries_agent_tools(session.as_str())
            .await
            .to_string();
        let values = [("agent", &*harness), ("agent_tools", &*carries)];
        let prompt = render_text("crew", "switch-requested", &values);
        let sent = self.send_to_inbox(notice(session.as_str(), prompt)).await;
        let receipt = sent.map_err(|err| {
            attnd_base::crew::failed(&format!("ask {name} to file its letter"), err)
        })?;
        let (status, detail) = match receipt.rang {
            true => (
                AgentMsgStatus::Notified,
                format!(
                    "Asked {name} in session {short} to file its letter; its next session starts on {harness} from it"
                ),
            ),
            false => (
                AgentMsgStatus::Queued,
                format!(
                    "{name}'s session {short} is busy; it will be asked to file its letter when it can take input, and its next session starts on {harness} from it"
                ),
            ),
        };
        Ok(CrewApplyResult {
            member: member.id,
            name,
            outcome: CrewApplyOutcome::LetterRequested,
            session_id: Some(session),
            delivery_status: Some(status),
            detail,
        })
    }

    /// Has the member's letter start its next session on the harness that it has now.
    async fn mark_crew_switching(
        &self,
        member: &Member,
        session: &SessionID,
    ) -> Result<(), HandlerError> {
        let switch = |member: &mut Member| {
            let bound = member.binding_session == *session;
            if bound {
                member.switching_session = session.clone();
            }
            bound
        };
        let name = &member.name;
        let marked = self.update_crew_member(&member.id, switch).await;
        let marked = marked.map_err(|err| {
            attnd_base::crew::failed(&format!("record {name}'s harness switch"), err)
        })?;
        if marked.switching_session != *session {
            return Err(format!(
                "{name}'s session changed from {} while its settings were applied; nothing was asked",
                session_id::short(session.as_str())
            )
            .into());
        }
        Ok(())
    }

    pub(super) async fn clear_crew_switching(&self, key: &str) {
        let clear = |member: &mut Member| {
            let switching = !member.switching_session.is_empty();
            member.switching_session = SessionID::default();
            switching
        };
        if let Err(err) = self.update_crew_member(key, clear).await {
            self.logf(&format!("crew: clearing {key}'s harness switch: {err}"));
        }
    }
}
