use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_garden::crew::Member;
use attn_protocol::go_values::{AGENT_MSG_STATUS_NOTIFIED, AGENT_MSG_STATUS_QUEUED};
use attn_protocol::{
    CrewApplyMessage, CrewApplyResult, CrewApplyResultMessage, Session, SessionID, session_id,
};
use attn_rt::golang::text::equal_fold;
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};
use attn_transcript::prompts::render_text;

use super::chief_member::member_has_no_harness;
use super::crew_close::notice;
use super::members::CrewAsker;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};

const BETWEEN_SESSIONS: &str = "between_sessions";
const RELOADED: &str = "reloaded";
const LETTER_REQUESTED: &str = "letter_requested";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::crew_apply_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &CrewApplyMessage| {
            Box::pin(d.require_crew_request(
                profile,
                m.profile_id.as_deref(),
                m.source_session_id.as_deref(),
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
enum Target {
    Session(Box<(Member, Session)>),
    Between(CrewApplyResult),
}

impl Daemon {
    async fn crew_apply_app(self: Arc<Self>, from: From<Self>, m: CrewApplyMessage) {
        let asker = CrewAsker {
            session: m.source_session_id.unwrap_or_default(),
            profile: from.profile.clone(),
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
        let same_harness = equal_fold(session.agent.trim(), &member.harness());
        if same_harness && session.kind == member.session_kind() {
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
            Ok(session) => store.session(session).await,
            Err(_) => None,
        };
        let Some(session) = session else {
            let between = live.err().unwrap_or_default();
            return Ok(Target::Between(CrewApplyResult {
                member: member.id,
                name: member.name,
                outcome: BETWEEN_SESSIONS.into(),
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
            session_id::short(&session).into_owned(),
        );
        let reloaded = self.reload_session(&session, 80, 24).await;
        reloaded.map_err(|err| super::failed(&format!("reload {name}'s session {short}"), err))?;
        let charter = member.charter_path(&self.data_root_text());
        let prompt = render_text("crew", "settings-applied", &[("charter_path", &charter)]);
        let asked = self.send_to_inbox(notice(&session, prompt)).await;
        asked.map_err(|err| {
            let what = format!(
                "{name}'s session {short} reloaded, but asking it to reread its charter failed"
            );
            super::failed(&what, err)
        })?;
        Ok(CrewApplyResult {
            detail: format!(
                "Reloaded {name}'s session {short} in place on {} with its saved settings; its conversation continues",
                member.harness()
            ),
            member: member.id,
            name,
            outcome: RELOADED.into(),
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
            session_id::short(&session).into_owned(),
        );
        let harness = member.harness();
        let carries = self.session_carries_agent_tools(&session).await.to_string();
        let values = [("agent", &*harness), ("agent_tools", &*carries)];
        let prompt = render_text("crew", "switch-requested", &values);
        let sent = self.send_to_inbox(notice(&session, prompt)).await;
        let receipt =
            sent.map_err(|err| super::failed(&format!("ask {name} to file its letter"), err))?;
        let (status, detail) = match receipt.rang {
            true => (
                AGENT_MSG_STATUS_NOTIFIED,
                format!(
                    "Asked {name} in session {short} to file its letter; its next session starts on {harness} from it"
                ),
            ),
            false => (
                AGENT_MSG_STATUS_QUEUED,
                format!(
                    "{name}'s session {short} is busy; it will be asked to file its letter when it can take input, and its next session starts on {harness} from it"
                ),
            ),
        };
        Ok(CrewApplyResult {
            member: member.id,
            name,
            outcome: LETTER_REQUESTED.into(),
            session_id: Some(session),
            delivery_status: Some(status.into()),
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
        let marked =
            marked.map_err(|err| super::failed(&format!("record {name}'s harness switch"), err))?;
        if marked.switching_session != *session {
            return Err(format!(
                "{name}'s session changed from {} while its settings were applied; nothing was asked",
                session_id::short(session)
            )
            .into());
        }
        Ok(())
    }

    pub(super) async fn clear_crew_switching(&self, key: &str) {
        let clear = |member: &mut Member| {
            let switching = !member.switching_session.is_empty();
            member.switching_session = SessionID::new();
            switching
        };
        if let Err(err) = self.update_crew_member(key, clear).await {
            self.logf(&format!("crew: clearing {key}'s harness switch: {err}"));
        }
    }
}
