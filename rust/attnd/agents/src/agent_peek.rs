//! What an agent does now, for another agent or a person that only looks.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::{
    AgentPeekArgs, CODE_AMBIGUOUS_SESSION, CODE_CREW_MEMBER_ASLEEP, CODE_SESSION_NOT_FOUND, Caller,
    HandlerError, Then, refuse,
};
use attn_garden::crew::Member;
use attn_harness::harness::Kind;
use attn_protocol::{
    AgentPeekExit, AgentPeekResult, AgentPeekScreen, GetScreenSnapshotMessage,
    GetScreenSnapshotResultMessage, MonitorLastAssistantMessage, MonitorLastAssistantResult,
    ProfileRef, Session, TendedSeed, TerminalReadTextMessage, TerminalText,
};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;

use crate::prelude::*;
use attnd_base::agents::agent_peek::NoPeek;
use attnd_base::sessions::session_resolve::{NotOneSession, SessionMatch, several_named};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SCREEN_WITHIN: Duration = Duration::from_secs(3);

pub fn register(f: &mut Features) {
    f.catalog_legacy("agent peek", Daemon::run_agent_peek);
}

#[methods]
impl NoPeek {
    fn refusal(self, target: &str) -> HandlerError {
        let quoted = quote(target);
        let (code, message) = match self {
            NoPeek::Failed(err) => return err,
            NoPeek::NotOne(NotOneSession::Failed(err)) => return err.into(),
            NoPeek::NotOne(NotOneSession::NotFound) => (
                CODE_SESSION_NOT_FOUND,
                format!(
                    "no session or crew member matches {quoted}; `{{attn agent list}}` names sessions and `{{attn crew list}}` names members"
                ),
            ),
            NoPeek::NotOne(NotOneSession::SeveralNamed(sessions)) => {
                (CODE_AMBIGUOUS_SESSION, several_named(target, &sessions))
            }
            NoPeek::NotOne(NotOneSession::Ambiguous) => (
                CODE_AMBIGUOUS_SESSION,
                format!(
                    "{quoted} matches more than one session; give more of the full id (`{{attn agent list --json}}` carries full ids)"
                ),
            ),
            NoPeek::Asleep => (
                CODE_CREW_MEMBER_ASLEEP,
                format!(
                    "{target} is between sessions; `{{attn agent peek}}` never starts a session for a crew member. `{{attn crew start {target}}}` starts one"
                ),
            ),
        };
        refuse(code, message).into()
    }
}

#[methods]
impl Daemon {
    async fn run_agent_peek(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: AgentPeekArgs,
    ) -> Result<Then, HandlerError> {
        let target = args.target.trim();
        let seen = match self.agent_peek_target(&caller, target).await {
            Ok(session) if !caller.sees(session.profile_id.as_str()) => {
                Err(NotOneSession::NotFound.into())
            }
            seen => seen,
        };
        let session = seen.map_err(|err| err.refusal(target))?;
        self.require_session_host(session.id.as_str()).await?;
        let mut tended = self.tended_seeds(session.profile_id.as_str()).await?;
        let tended = tended.remove(&session.id).unwrap_or_default();
        Then::answer(&self.peek_at(&ctx, session, tended).await)
    }

    /// The open session that the words name for a caller. A member who is in no session is asleep.
    pub async fn agent_peek_target(
        &self,
        caller: &Caller,
        target: &str,
    ) -> Result<Session, NoPeek> {
        let target = target.trim();
        if target.is_empty() {
            return Err(NotOneSession::NotFound.into());
        }
        if let Some(open) = self
            .store
            .across_profiles("both callers drop a session of another profile")
            .session(target)
            .await
        {
            return Ok(open);
        }
        let named = ProfileRef::new(&caller.profile);
        let asked = self.resolve_garden_profile(&caller.session, &named, "");
        let profile = match asked.await {
            Ok(profile) => profile.id,
            Err(err) => {
                match self.resolve_live_session(target, &caller.profile).await {
                    Err(NotOneSession::NotFound) => {}
                    found => return self.open_session_found(found?).await,
                }
                if self.names_member_of_a_live_profile(target).await? {
                    let message = format!("crew names resolve in a profile: {err}");
                    return Err(NoPeek::Failed(message.into()));
                }
                let named = self.live_session_named(target, &caller.profile).await?;
                return self.open_session_found(named).await;
            }
        };
        if let Some(member) = self.member_to_peek(profile.as_str(), target).await? {
            let store = self.store.for_profile(profile.as_str());
            let session = store.session(member.binding_session.as_str()).await;
            return session.ok_or(NoPeek::Asleep);
        }
        let found = match self.resolve_live_session(target, profile.as_str()).await {
            Err(NotOneSession::NotFound) => {
                self.live_session_named(target, profile.as_str()).await?
            }
            found => found?,
        };
        self.open_session_found(found).await
    }

    async fn open_session_found(&self, found: SessionMatch) -> Result<Session, NoPeek> {
        let session = self
            .store
            .across_profiles("both callers drop a session of another profile")
            .session(&found.id)
            .await;
        session.ok_or(NotOneSession::NotFound.into())
    }

    async fn member_to_peek(&self, profile: &str, named: &str) -> Result<Option<Member>, NoPeek> {
        self.crew_member_in(profile, named).await.map_err(|err| {
            self.logf(&format!(
                "agent peek crew resolution: target={} err={err}",
                quote(named)
            ));
            NoPeek::Failed("internal_error".into())
        })
    }

    async fn names_member_of_a_live_profile(&self, named: &str) -> Result<bool, NoPeek> {
        let live = self.store.list_profiles(false).await.map_err(|err| {
            self.logf(&format!(
                "agent peek crew resolution: target={} err={err}",
                quote(named)
            ));
            NoPeek::Failed("internal_error".into())
        })?;
        for profile in live {
            if self
                .member_to_peek(profile.id.as_str(), named)
                .await?
                .is_some()
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    async fn peek_at(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: Session,
        tended_seeds: Vec<TendedSeed>,
    ) -> AgentPeekResult {
        let shown = self.session_for_broadcast(session.clone()).await;
        let profile = self.store.get_profile(shown.profile_id.as_str()).await;
        let last = MonitorLastAssistantMessage {
            session_id: session.id.clone(),
            ..MonitorLastAssistantMessage::default()
        };
        let last: Result<MonitorLastAssistantResult, _> = self.call(ctx, last).await;
        let last = last.map(|answer| answer.text).unwrap_or_default();
        let mut screen = self.peek_at_screen(ctx, &session).await;
        let store = self.store.for_profile(session.profile_id.as_str());
        let ended = store.session_exit_screen(session.id.as_str()).await;
        let exit = ended.map(|ended| {
            if screen.is_none() && !ended.text.trim().is_empty() {
                screen = Some(AgentPeekScreen {
                    text: ended.text,
                    cols: ended.cols,
                    rows: ended.rows,
                    ..AgentPeekScreen::default()
                });
            }
            AgentPeekExit {
                code: ended.exit_code,
                at: ended.exited_at,
                signal: Some(ended.exit_signal).filter(|signal| !signal.is_empty()),
            }
        });
        AgentPeekResult {
            session_id: shown.id,
            label: shown.label,
            agent: shown.agent,
            state: shown.state.as_str().to_owned(),
            state_since: shown.state_since,
            last_seen: shown.last_seen,
            state_reason: shown.state_reason,
            turn_owed: shown.turn_owed,
            crew_member: shown.crew_member,
            crew_member_name: shown.crew_member_name,
            profile_name: profile.ok().map(|profile| profile.name),
            last_assistant_message: Some(last).filter(|last| !last.trim().is_empty()),
            screen,
            exit,
            tended_seeds,
        }
    }

    async fn peek_at_screen(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &Session,
    ) -> Option<AgentPeekScreen> {
        let (ctx, _limit) = ctx.with_timeout(SCREEN_WITHIN);
        let terminal = self.primary_terminal(session.id.as_str()).await;
        let asked = GetScreenSnapshotMessage {
            id: terminal.clone(),
            ..GetScreenSnapshotMessage::default()
        };
        let snapshot: GetScreenSnapshotResultMessage = match self.call(&ctx, asked).await {
            Ok(snapshot) => snapshot,
            Err(err) => {
                self.logf(&format!(
                    "agent peek snapshot unavailable: session={} err={err}",
                    session.id
                ));
                return None;
            }
        };
        let asked = TerminalReadTextMessage {
            terminal_id: terminal,
            mode: attn_protocol::TerminalReadMode::Screen,
            ..TerminalReadTextMessage::default()
        };
        let read: TerminalText = self.call(&ctx, asked).await.ok()?;
        if read.text.is_empty() {
            return None;
        }
        let adapter = self.adapter_of(
            &session.agent,
            Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal),
        );
        let suggests = adapter
            .screen_reader()
            .is_some_and(|reader| reader.shows_composer_suggestion(&snapshot));
        Some(AgentPeekScreen {
            text: read.text,
            cols: snapshot.cols.unwrap_or_default(),
            rows: snapshot.rows.unwrap_or_default(),
            composer_suggestion: suggests.then_some(true),
        })
    }
}
