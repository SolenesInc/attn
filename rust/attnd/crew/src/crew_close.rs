use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_foundation::who::Address;
use attn_garden::crew::Member;
use attn_garden::inbox::{Item, NOTICE, Receipt};
use attn_protocol::{
    AgentMsgStatus, CrewCloseMessage, CrewCloseResult, CrewCloseResultMessage, ProfileRef,
    SessionID, session_id,
};
use attn_rt::receive::{Beside, From, Recovery, Refusal, Rules, within_profile};
use attn_terminals::ptybackend;
use attn_transcript::prompts::render_text;

use crate::prelude::*;
use attnd_base::crew::members::CrewAsker;
use attnd_base::daemon::command_scope::profile_asked;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::crew_close_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &CrewCloseMessage| {
            Box::pin(d.require_crew_request(
                profile,
                profile_asked(&m.profile_id),
                m.source_session_id.as_ref().map(SessionID::as_str),
                &m.member,
            ))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(
                |d: &Daemon, client: &Arc<WsClient>, m: &CrewCloseMessage, refusal: &Refusal| {
                    let refused = CrewCloseResultMessage {
                        request_id: m.request_id.clone().unwrap_or_default(),
                        error: Some(refusal.reason().into()),
                        ..CrewCloseResultMessage::new()
                    };
                    d.send_to_client(client, &refused);
                },
            ),
            ..Rules::default()
        },
    );
}

/// What attn tells the agent of a session.
pub(super) fn notice(session: &str, text: String) -> Item {
    notice_with_id(session, text, &uuid::Uuid::new_v4().to_string())
}

/// Sending it again with the same id sends nothing.
fn notice_with_id(session: &str, text: String, id: &str) -> Item {
    Item {
        id: id.into(),
        to: Address::session(session),
        kind: NOTICE.into(),
        text,
        hint: String::new(),
        source: String::new(),
        key: String::new(),
        notice: None,
    }
}

#[methods]
impl Daemon {
    async fn crew_close_app(self: Arc<Self>, from: From<Self>, m: CrewCloseMessage) {
        let mut answer = CrewCloseResultMessage::new();
        answer.request_id = m.request_id.unwrap_or_default();
        let asker = CrewAsker {
            session: m
                .source_session_id
                .map(SessionID::into_inner)
                .unwrap_or_default(),
            profile: ProfileRef::new(&from.profile),
        };
        match self.crew_close(&asker, &m.member).await {
            Ok(closed) => {
                answer.success = true;
                answer.member = Some(closed.member);
                answer.session_id = closed.session_id;
                answer.already_closed = Some(closed.already_closed);
                answer.delivery_status = closed.delivery_status;
                answer.detail = Some(closed.detail);
            }
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    /// Asks a member that is in a session to file its letter and end it.
    pub async fn crew_close(
        &self,
        asker: &CrewAsker,
        named: &str,
    ) -> Result<CrewCloseResult, HandlerError> {
        let _starting = self.crew.starts.lock().await;
        let member = self.crew_asked_member(asker, named).await?;
        let request = uuid::Uuid::new_v4().to_string();
        self.close_crew_member(member, &request).await
    }

    /// Asks once for each `request`. The caller holds the lock of the starts.
    pub(super) async fn close_crew_member(
        &self,
        member: Member,
        request: &str,
    ) -> Result<CrewCloseResult, HandlerError> {
        let session = match self.crew_live_session(&member).await? {
            Ok(session) => session,
            Err(between) => {
                return Ok(CrewCloseResult {
                    member: member.id,
                    name: member.name,
                    already_closed: true,
                    detail: format!("{between}; no close request was sent"),
                    ..CrewCloseResult::default()
                });
            }
        };
        let asked = self.ask_crew_to_close(&member, &session, request);
        let receipt = asked.await?;
        let (status, detail) = match receipt.rang {
            true => (
                AgentMsgStatus::Notified,
                format!(
                    "asked {} in session {} to write its handoff and file it with `attn handoff`",
                    member.name,
                    session_id::short(session.as_str())
                ),
            ),
            false => (AgentMsgStatus::Queued, receipt.detail),
        };
        Ok(CrewCloseResult {
            member: member.id,
            name: member.name,
            already_closed: false,
            session_id: Some(session),
            delivery_status: Some(status),
            detail,
        })
    }

    pub async fn request_crew_close(
        &self,
        member: &Member,
        session: &SessionID,
    ) -> Result<Receipt, HandlerError> {
        let request = uuid::Uuid::new_v4().to_string();
        self.ask_crew_to_close(member, session, &request).await
    }

    async fn ask_crew_to_close(
        &self,
        member: &Member,
        session: &SessionID,
        request: &str,
    ) -> Result<Receipt, HandlerError> {
        self.clear_crew_switching(&member.id).await;
        let carries = self
            .session_carries_agent_tools(session.as_str())
            .await
            .to_string();
        let prompt = render_text("crew", "close-requested", &[("agent_tools", &carries)]);
        let sent = self
            .send_to_inbox(notice_with_id(session.as_str(), prompt, request))
            .await;
        sent.map_err(|err| {
            attnd_base::crew::failed(&format!("record {}'s close request", member.name), err)
        })
    }

    /// The session that the member is in, or why it is in none. A session that ended by itself loses the member here.
    pub(super) async fn crew_live_session(
        &self,
        member: &Member,
    ) -> Result<Result<SessionID, String>, HandlerError> {
        let name = &member.name;
        let session = SessionID::new(member.binding_session.as_str().trim());
        if session.is_empty() {
            return Ok(Err(format!("{name} is between sessions")));
        }
        let short = session_id::short(session.as_str());
        let live = self
            .crew_session_actually_live(&member.profile_id, &session)
            .await;
        let live = live.map_err(|err| {
            attnd_base::crew::failed(&format!("check {name}'s bound session {short}"), err.into())
        })?;
        if live {
            return Ok(Ok(session));
        }
        let released = self
            .release_crew_binding(&member.id, session.as_str())
            .await;
        released.map_err(|err| {
            attnd_base::crew::failed(&format!("release {name}'s exited session {short}"), err)
        })?;
        self.note_crew_exited_session(&member.id, session.as_str());
        Ok(Err(format!(
            "{name} is between sessions; previous session {short} had exited and its binding was released"
        )))
    }

    async fn crew_session_actually_live(
        &self,
        profile: &str,
        id: &SessionID,
    ) -> Result<bool, ptybackend::Error> {
        let Some(session) = self.store.for_profile(profile).session(id.as_str()).await else {
            return Ok(false);
        };
        if session.kind == attn_protocol::SessionKind::Chat {
            return Ok(self.session_live(id.as_str()).await);
        }
        let terminal = self.primary_terminal(id.as_str()).await;
        let ctx = attn_rt::CancelCtx::background();
        match self.backend.session_info(&ctx, terminal.as_str()).await {
            Ok(info) => Ok(info.running),
            Err(err) if err.gone() => Ok(false),
            Err(err) => Err(err),
        }
    }
}
