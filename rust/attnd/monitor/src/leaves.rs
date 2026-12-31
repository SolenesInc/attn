//! What a session's monitor answers on the machine that runs it, to the home and to the machine itself.

use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::Error;
use attn_harness::chatlog::{Failure, FailureKind, RequestStatus, StoredRequest};
use attn_harness::harness::{AssistantWindow, ConversationRef, Kind};
use attn_protocol::{
    AgentTurnOutcome, LinkRenameMessage, MonitorAssistantWindowMessage,
    MonitorAssistantWindowResult, MonitorCommandKind, MonitorCommandMessage, MonitorCommandResult,
    MonitorLastAssistantMessage, MonitorLastAssistantResult, MonitorReadErrorKind,
    MonitorStateTraceMessage, MonitorStateTraceResult, MonitorTranscriptPageMessage,
    MonitorTranscriptPageResult, PullRequestLinkMessage, PullRequestLinkResult, Session, SessionID,
    SessionLedgerEntry, SessionPlaceMessage, SessionPlaceResult, SessionPullRequestSaveMessage,
    TranscriptActivityMessage, TranscriptActivityResult,
};
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_session_monitor::{
    AgentTurnAction, Attempt, CommandKind, Delivery, InputError, Monitor, PullRequest, Stage,
};
use attn_store::SessionPullRequestRecord;
use attn_transcript::transcript;
use attn_transcript::transcript::{EventPage, PageOptions};

use crate::commit::pull_request_fact;
use crate::parse_time;
use crate::prelude::*;
use crate::trace::Traced;
use attnd_base::daemon::route::Nothing;
use attnd_base::machines::outpost_terminal::Origin;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const PAGE_SIZE: usize = 200;

const LAST_MESSAGE_MAX_CHARS: usize = 64 * 1024;

const NOT_FOUND: &str = "session_not_found";

pub(super) fn register(f: &mut Features) {
    let commands = &mut f.commands;
    commands.machine(false, |d: Arc<Daemon>, ctx, m| async move {
        d.run_monitor_command(&ctx, m).await
    });
    commands.machine(false, |d: Arc<Daemon>, ctx, m| async move {
        d.place_session_input(&ctx, m).await
    });
    commands.machine(false, |d: Arc<Daemon>, ctx, m| async move {
        d.change_pull_request_link(&ctx, m).await
    });
    commands.machine(false, |d: Arc<Daemon>, ctx, m| async move {
        let from = d.origin_of(&ctx);
        d.save_session_pull_request(from.as_deref(), m).await?;
        Ok(Nothing {})
    });
    commands.machine(false, |d: Arc<Daemon>, _, m| async move {
        d.rename_link(m).await?;
        Ok(Nothing {})
    });
    commands.machine(true, |d: Arc<Daemon>, ctx, m| async move {
        d.read_transcript_activity(&ctx, m).await
    });
    commands.machine(true, |d: Arc<Daemon>, ctx, m| async move {
        d.read_monitor_assistant_window(&ctx, m).await
    });
    commands.machine(true, |d: Arc<Daemon>, _, m| async move {
        d.read_monitor_state_trace(m).await
    });
    commands.machine(true, |d: Arc<Daemon>, ctx, m| async move {
        d.read_monitor_transcript_page(&ctx, m).await
    });
    commands.machine(true, |d: Arc<Daemon>, ctx, m| async move {
        d.read_monitor_last_assistant(&ctx, m).await
    });
}

fn turn_action(action: Option<AgentTurnAction>) -> Result<AgentTurnAction, Error> {
    match action {
        Some(AgentTurnAction::Open) => Ok(AgentTurnAction::Open),
        Some(AgentTurnAction::Settle) => Ok(AgentTurnAction::Settle),
        other => Err(format!(
            "unknown agent turn action {}",
            golang::quote(other.as_ref().map_or("", AgentTurnAction::as_str))
        )
        .into()),
    }
}

fn last_runes(text: &str, limit: usize) -> &str {
    let mut starts = text.char_indices().rev().map(|(at, _)| at);
    let cut = limit.checked_sub(1).and_then(|before| starts.nth(before));
    &text[cut.unwrap_or_default()..]
}

#[methods]
impl Daemon {
    fn monitor_that_runs(&self, session: &str) -> Result<Arc<Monitor>, Error> {
        let monitor = self.session_monitor(session);
        monitor.ok_or_else(|| format!("session {session}: no monitor runs it").into())
    }

    pub(crate) async fn run_monitor_command(
        self: &Arc<Self>,
        _: &CancelCtx,
        m: MonitorCommandMessage,
    ) -> Result<MonitorCommandResult, Error> {
        let session = m.session_id.as_str();
        let monitor = self.monitor_that_runs(session)?;
        let of_session = |err: Error| format!("session {session}: {err}");
        let now = self.clock.wall();
        let applied = MonitorCommandResult {
            applied: true,
            ..MonitorCommandResult::default()
        };
        let kind = match m.kind {
            MonitorCommandKind::AgentTurn => {
                let action = turn_action(m.action)?;
                let outcome: AgentTurnOutcome = monitor.agent_turn(action, now).await?;
                return Ok(MonitorCommandResult {
                    outcome: Some(outcome),
                    ..applied
                });
            }
            MonitorCommandKind::Surface => {
                let opened = monitor.surface(now).await.map_err(of_session)?;
                return Ok(MonitorCommandResult {
                    opened_at: Some(golang::rfc3339_nano(opened)),
                    ..applied
                });
            }
            MonitorCommandKind::CancelCountdown => {
                return Ok(MonitorCommandResult {
                    applied: monitor.answer_countdown().await.answered,
                    ..applied
                });
            }
            MonitorCommandKind::Settle => CommandKind::Settle,
            MonitorCommandKind::HandBack => CommandKind::HandBack,
            MonitorCommandKind::Snooze => CommandKind::Snooze,
            MonitorCommandKind::Wake => CommandKind::Wake,
            MonitorCommandKind::Unrecognized(kind) => {
                return Err(format!("unknown monitor command {}", golang::quote(&kind)).into());
            }
        };
        let turn = parse_time(m.turn.as_deref().unwrap_or_default())?;
        let until = parse_time(m.until.as_deref().unwrap_or_default())?;
        monitor
            .execute(kind, turn, until, now)
            .await
            .map_err(of_session)?;
        Ok(applied)
    }

    pub(crate) async fn monitor_command(
        self: &Arc<Self>,
        session: &str,
        kind: &str,
        until: Option<SystemTime>,
        action: &str,
    ) -> Result<MonitorCommandResult, Error> {
        let turn = self.store.turn_stamps(session).await.opened_at;
        let command = MonitorCommandMessage {
            cmd: "monitor_command".into(),
            session_id: SessionID::new(session),
            kind: MonitorCommandKind::from_wire(kind),
            turn: Some(golang::rfc3339_nano(turn.unwrap_or_else(golang::zero_time))),
            until: until.map(golang::rfc3339_nano),
            action: (!action.is_empty()).then(|| AgentTurnAction::from_wire(action)),
        };
        self.call(&CancelCtx::background(), command).await
    }

    pub(crate) async fn place_session_input(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: SessionPlaceMessage,
    ) -> Result<SessionPlaceResult, Error> {
        let (session, rings) = (m.session_id.clone(), m.ring.is_some());
        let delivery = Delivery::from_message(m);
        if let Some(request_id) = delivery.client_request_id()
            && self.chat_of(session.as_str()).await.is_ok()
        {
            let log = self.open_chat_log().await?;
            log.asked(session.as_str());
            if let Ok(Some(existing)) = log.chat(session.as_str()).request(request_id).await {
                return Ok(attempt_of_stored(existing).result());
            }
        }
        let _switching = match delivery.place {
            Some(_) => Some(
                ctx.wait(self.chats.switching.lock(session.to_string()))
                    .await?,
            ),
            None => None,
        };
        let terminal = self.primary_terminal(session.as_str()).await;
        let monitor = self
            .monitor_in_terminal(terminal.as_str(), session.as_str())
            .await;
        let monitor = monitor.ok_or_else(|| format!("session {session}: no monitor runs it"))?;
        if _switching.is_some() {
            self.relearn_monitor_adapter_locked(session.as_str()).await;
        } else {
            self.relearn_monitor_adapter(ctx, session.as_str()).await?;
        }
        let placed = monitor.place(ctx, delivery).await;
        if rings {
            pausepoint::at(pausepoints::RING_PLACEMENT_ANSWERING).await;
        } else {
            pausepoint::at(pausepoints::CHAT_SEND_ANSWERING).await;
        }
        Ok(placed.result())
    }

    /// An error is of the call: the delivery is deferred, and nobody knows whether the machine placed it.
    pub(crate) async fn place_delivery(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        delivery: &Delivery,
    ) -> Attempt {
        match self.call(ctx, delivery.message(session)).await {
            Ok(placed) => Attempt::from_result(placed),
            Err(err) => Attempt::deferred(InputError::CallFailed(err.to_string())),
        }
    }

    pub(crate) async fn change_pull_request_link(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: PullRequestLinkMessage,
    ) -> Result<PullRequestLinkResult, Error> {
        let answer = |applied| Ok(PullRequestLinkResult { applied });
        let monitor = self.monitor_that_runs(m.session_id.as_str())?;
        if m.kind == attn_protocol::PullRequestLinkKind::Forget {
            return answer(monitor.forget_pull_request(&m.pr_id).await);
        }
        let link = PullRequest {
            repository: m.repository.unwrap_or_default(),
            number: m.number.unwrap_or_default(),
            url: m.url.unwrap_or_default(),
            ..PullRequest::default()
        };
        if monitor.report_pull_request(&m.pr_id, link.clone()).await {
            return answer(true);
        }
        let current = self.session_monitor(m.session_id.as_str());
        if current.is_some_and(|current| Arc::ptr_eq(&current, &monitor)) {
            return answer(false);
        }
        let save = SessionPullRequestSaveMessage {
            cmd: "session_pull_request_save".into(),
            session_id: m.session_id,
            pr_id: m.pr_id,
            repository: link.repository,
            number: link.number,
            url: link.url,
        };
        let Nothing {} = self.call(ctx, save).await?;
        answer(true)
    }

    /// `from` is the machine that asks, when another one does.
    pub(crate) async fn save_session_pull_request(
        self: &Arc<Self>,
        from: Option<&Origin>,
        m: SessionPullRequestSaveMessage,
    ) -> Result<(), Error> {
        let session = &m.session_id;
        if let Some(from) = from
            && self.session_host(session.as_str()).await != from.host
        {
            return Err(format!("session {session} does not run on {}", from.name).into());
        }
        let fact = pull_request_fact(session.as_str(), &m.pr_id);
        let record = SessionPullRequestRecord {
            session_id: session.clone(),
            pr_id: m.pr_id.clone(),
            repository: m.repository,
            number: m.number,
            url: m.url,
            ..SessionPullRequestRecord::default()
        };
        let now = self.clock.wall();
        let recorded = self
            .store
            .record_session_pull_request(record, now, vec![fact])
            .await
            .map_err(|err| format!("pull request {}: {err}", m.pr_id))?;
        if recorded {
            self.announce_committed().await;
        }
        Ok(())
    }

    pub(crate) async fn rename_link(&self, m: LinkRenameMessage) -> Result<(), Error> {
        let (agent, kind, _) = self.store.session_lifetime(m.session_id.as_str()).await;
        let kind = Kind::from_wire(&kind).unwrap_or(Kind::Terminal);
        let adapter = self.adapter_of(&agent, kind);
        if let Some(renamer) = adapter.renamer() {
            renamer.rename(m.session_id.as_str(), &m.label).await;
        }
        Ok(())
    }

    // What an agent and its user said, read where the transcript is.

    pub(crate) async fn read_transcript_activity(
        &self,
        ctx: &CancelCtx,
        m: TranscriptActivityMessage,
    ) -> Result<TranscriptActivityResult, Error> {
        let conversation = match self.monitor_transcript_session(m.session_id.as_str()).await {
            Some(session) => self.ledger_conversation(&session).await,
            None => ConversationRef {
                session: m.session_id,
                ..ConversationRef::default()
            },
        };
        let conversations = self.conversations_of(&conversation).await;
        let cursor = m.cursor.unwrap_or_default();
        conversations
            .activity(ctx, &conversation, m.kind.as_str(), &cursor)
            .await
    }

    pub(crate) async fn read_monitor_assistant_window(
        &self,
        ctx: &CancelCtx,
        m: MonitorAssistantWindowMessage,
    ) -> Result<MonitorAssistantWindowResult, Error> {
        let session = self
            .store
            .across_profiles("reads the session to build its assistant window")
            .session(m.session_id.as_str())
            .await
            .ok_or(NOT_FOUND)?;
        let (window, available) = self.assistant_window(ctx, &session).await;
        Ok(MonitorAssistantWindowResult {
            available,
            window: golang::json(&window)?,
        })
    }

    pub(crate) async fn read_monitor_state_trace(
        &self,
        m: MonitorStateTraceMessage,
    ) -> Result<MonitorStateTraceResult, Error> {
        let observed = match self.session_monitor(m.session_id.as_str()) {
            Some(monitor) => monitor.trace_snapshot().await,
            None => Vec::new(),
        };
        let observed: Vec<Traced> = observed.into_iter().map(Traced::from).collect();
        Ok(MonitorStateTraceResult {
            observations: golang::json(&observed)?,
        })
    }

    pub(crate) async fn read_monitor_transcript_page(
        &self,
        ctx: &CancelCtx,
        m: MonitorTranscriptPageMessage,
    ) -> Result<MonitorTranscriptPageResult, Error> {
        let session = self.monitor_transcript_session(m.session_id.as_str()).await;
        let session = session.ok_or(NOT_FOUND)?;
        let options = PageOptions {
            forward: m.forward.unwrap_or_default(),
            cursor: m.cursor.as_deref().unwrap_or_default(),
            query: m.query.as_deref().unwrap_or_default(),
            limit: PAGE_SIZE,
            ..PageOptions::default()
        };
        let page = match self.transcript_page(ctx, &session, options).await {
            Ok(page) => page,
            Err(err) => {
                let kind = err.downcast_ref::<transcript::Error>();
                let kind = kind.map_or(MonitorReadErrorKind::TranscriptUnavailable, |err| {
                    MonitorReadErrorKind::from_wire(err.kind())
                });
                return Ok(MonitorTranscriptPageResult {
                    error_kind: Some(kind),
                    page: None,
                });
            }
        };
        Ok(MonitorTranscriptPageResult {
            error_kind: None,
            page: Some(golang::json(&page)?),
        })
    }

    pub(crate) async fn read_monitor_last_assistant(
        &self,
        ctx: &CancelCtx,
        m: MonitorLastAssistantMessage,
    ) -> Result<MonitorLastAssistantResult, Error> {
        let session = self.monitor_transcript_session(m.session_id.as_str()).await;
        let conversation = self.ledger_conversation(&session.ok_or(NOT_FOUND)?).await;
        let conversations = self.conversations_of(&conversation).await;
        let chat = self.kind_of(conversation.session.as_str()).await == Kind::Chat;
        let limit = if chat {
            i64::MAX as usize
        } else {
            LAST_MESSAGE_MAX_CHARS
        };
        let reply = conversations.last_reply(ctx, &conversation, limit).await?;
        if !chat {
            return Ok(MonitorLastAssistantResult {
                first_line: None,
                text: reply,
            });
        }
        Ok(MonitorLastAssistantResult {
            first_line: Some(attn_documents::bot::first_line(&reply)),
            text: last_runes(&reply, LAST_MESSAGE_MAX_CHARS).into(),
        })
    }

    pub(crate) async fn transcript_page(
        &self,
        ctx: &CancelCtx,
        session: &SessionLedgerEntry,
        options: PageOptions<'_>,
    ) -> Result<EventPage, Error> {
        let conversation = self.ledger_conversation(session).await;
        let conversations = self.conversations_of(&conversation).await;
        conversations.page(ctx, &conversation, options).await
    }

    pub(crate) async fn ledger_conversation(
        &self,
        session: &SessionLedgerEntry,
    ) -> ConversationRef {
        let id = &session.id;
        let profile = match session.profile_id.as_str() {
            "" => self.session_profile_owner(id.as_str()).await,
            profile => profile.into(),
        };
        let mut conversation = self
            .store
            .across_profiles("reads the session's bound conversation for transcript lookup")
            .session_conversation(id.as_str())
            .await
            .native_id;
        if conversation.is_empty()
            && let Some(loaded) = self.store.load_runtime_record(id.as_str()).await
            && !loaded.home_id.is_empty()
        {
            conversation = loaded.record.conversation.native_id;
        }
        ConversationRef {
            harness: session.agent.clone(),
            session: id.clone(),
            profile,
            id: conversation,
            ..ConversationRef::default()
        }
    }

    /// The conversation of a session that runs on this machine.
    pub(crate) async fn conversation_here(&self, session: &str) -> Option<ConversationRef> {
        if !self.session_place(session).await.is_here() && !self.copied_session(session).await {
            return None;
        }
        let entry = self.monitor_transcript_session(session).await?;
        Some(self.ledger_conversation(&entry).await)
    }

    /// A session that the home copied here is known by its records alone.
    pub(crate) async fn monitor_transcript_session(&self, id: &str) -> Option<SessionLedgerEntry> {
        if let Some(session) = self
            .store
            .across_profiles("reads the ledger entry for a session's transcript")
            .session_ledger_entry(id)
            .await
        {
            return Some(session);
        }
        let loaded = self.store.load_runtime_record(id).await?;
        let copied = !loaded.home_id.is_empty() && !loaded.agent.is_empty();
        copied.then(|| SessionLedgerEntry {
            id: SessionID::new(id),
            agent: loaded.agent,
            ..SessionLedgerEntry::default()
        })
    }

    pub(crate) async fn assistant_window(
        &self,
        ctx: &CancelCtx,
        session: &Session,
    ) -> (AssistantWindow, bool) {
        let bound = self
            .store
            .across_profiles("reads the session's bound conversation for its assistant window")
            .session_conversation(session.id.as_str())
            .await;
        let conversation = ConversationRef {
            harness: session.agent.clone(),
            session: session.id.clone(),
            profile: session.profile_id.to_string(),
            id: bound.native_id,
            ..ConversationRef::default()
        };
        let conversations = self.conversations_of(&conversation).await;
        conversations.window(ctx, &conversation).await
    }
}

fn attempt_of_stored(req: StoredRequest) -> Attempt {
    let mut attempt = Attempt::default();
    match req.status {
        RequestStatus::Done | RequestStatus::Pending => {
            attempt.stage = Stage::Placed;
        }
        RequestStatus::Refused | RequestStatus::Failed => {
            let failure = req
                .failure
                .clone()
                .unwrap_or_else(|| Failure::new(FailureKind::Unknown, req.error().to_string()));
            attempt.stage = Stage::Failed;
            attempt.err = Some(InputError::Refused(failure.to_string(), failure));
        }
    }
    attempt
}
