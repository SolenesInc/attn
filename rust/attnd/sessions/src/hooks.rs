//! What the hooks of an agent's program report over the socket.

use std::sync::Arc;

use attn_harness::Error;
use attn_harness::harness::{Kind, Move, Prompt, Reporter, ToolUse, Turn, TurnEvent};
use attn_protocol::SessionState;
use attn_protocol::{
    BackgroundTaskStartedMessage, ClaudeModReachChange, ClaudeModReachReportMessage,
    FilesEditedMessage, SetSessionResumeIDMessage, StateMessage, StopMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_rt::receive::{PartError, Recovery, SocketCaller, within_profile};
use attn_rt::socket::Conn;
use attn_session_monitor::{Origin, STATE_SOURCE_HOOK};
use serde_json::{Value, json};

use crate::prelude::*;
use attnd_api::repositories::worktree_recovery::while_connected;
use attnd_base::daemon::route::Nothing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const DOCUMENTS: [&str; 3] = [".md", ".markdown", ".attndoc"];

macro_rules! of_terminal {
    ($message:ty) => {
        within_profile(|d: &Daemon, profile, m: &$message| {
            Box::pin(d.require_terminal_in_profile(profile, m.id.as_str()))
        })
    };
}

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.socket(
        Daemon::state_reported,
        of_terminal!(StateMessage),
        Recovery::Served,
    );
    c.socket_conn(
        Daemon::observe_agent_conversation,
        of_terminal!(SetSessionResumeIDMessage),
        Recovery::Served,
    );
    c.socket(
        |d: Arc<Daemon>, _, stop: StopMessage| async move {
            d.stop_hook_reported(stop).await;
            ok()
        },
        of_terminal!(StopMessage),
        Recovery::Served,
    );
    c.socket(
        Daemon::files_edited,
        of_terminal!(FilesEditedMessage),
        Recovery::Served,
    );
    c.socket(
        Daemon::background_task_started,
        of_terminal!(BackgroundTaskStartedMessage),
        Recovery::Served,
    );
    c.machine(false, Daemon::receive_claude_mod_reach_report);
}

fn ok() -> Value {
    json!({"ok": true})
}

fn answered(done: Result<(), Error>) -> Value {
    match done {
        Ok(()) => ok(),
        Err(err) => json!({"ok": false, "error": err.to_string()}),
    }
}

fn hook_turn(state: &str) -> Turn {
    match SessionState::parse_known(state) {
        Some(SessionState::Working) => Turn::Running,
        Some(SessionState::PendingApproval) => Turn::Approval,
        Some(SessionState::WaitingInput) => Turn::Question,
        Some(SessionState::Idle) => Turn::Ended,
        _ => Turn::default(),
    }
}

#[methods]
impl Daemon {
    async fn state_reported(self: Arc<Self>, _: SocketCaller, m: StateMessage) -> Value {
        let session = self.session_in_terminal(m.id.as_str()).await;
        self.logf(&format!("hook evidence: id={session} state={}", m.state));
        self.trace_permission_mode(&session, m.permission_mode.as_deref().unwrap_or_default());
        let origin = Origin {
            source: STATE_SOURCE_HOOK.into(),
            ..Origin::default()
        };
        self.trace_state_evidence(&session, origin, &m.state);
        let from = Reporter::Terminal(m.id);
        let event = TurnEvent {
            turn: hook_turn(&m.state),
            ..TurnEvent::default()
        };
        self.turn_reported(&from, self.clock.wall(), event).await;
        let hook = m.hook_event.unwrap_or_default();
        let submitted = equal_fold(hook.trim(), "user_prompt_submit");
        match m.prompt.filter(|text| submitted && !text.trim().is_empty()) {
            Some(text) => {
                let prompt = Prompt {
                    text,
                    live: true,
                    titles: true,
                    ..Prompt::default()
                };
                self.prompt_reported(&from, self.clock.wall(), prompt).await;
            }
            None => self.touch_session(&session).await,
        }
        ok()
    }

    async fn files_edited(self: Arc<Self>, _: SocketCaller, m: FilesEditedMessage) -> Value {
        let session = self.session_in_terminal(m.id.as_str()).await;
        let paths = m.paths.iter().map(|path| path.trim());
        let documents = paths.filter(|path| {
            path.starts_with('/') && DOCUMENTS.contains(&&*to_lower(filepath::ext(path)))
        });
        let edited_files: Vec<String> = documents.map(Into::into).collect();
        if edited_files.is_empty() {
            return ok();
        }
        let used = ToolUse {
            edited_files,
            ..ToolUse::default()
        };
        answered(self.tool_reported(&session, used).await)
    }

    async fn background_task_started(
        self: Arc<Self>,
        _: SocketCaller,
        m: BackgroundTaskStartedMessage,
    ) -> Value {
        let session = self.session_in_terminal(m.id.as_str()).await;
        let task = m.task_id.trim();
        if !task.is_empty()
            && let Some(monitor) = self.monitor_in_terminal(m.id.as_str(), &session).await
        {
            monitor.record_background_launch(task, self.clock.wall());
        }
        ok()
    }

    async fn starts_fork(&self, terminal: &str, source: &str) -> bool {
        let session = self.session_in_terminal(terminal).await;
        let Some(session) = self
            .store
            .across_profiles("check harness fork signal for terminal session")
            .session(&session)
            .await
        else {
            return false;
        };
        let kind = Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal);
        !source.is_empty() && source == self.signals_of(&session.agent, kind).fork_start
    }

    async fn observe_agent_conversation(
        self: Arc<Self>,
        _: SocketCaller,
        m: SetSessionResumeIDMessage,
        mut conn: Conn,
    ) {
        let moved = while_connected(&self, &mut conn, async |ctx| {
            self.conversation_observed(&ctx, m).await
        });
        let moved = moved.await;
        let _ = conn.send(&answered(moved)).await;
    }

    async fn conversation_observed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        m: SetSessionResumeIDMessage,
    ) -> Result<(), Error> {
        let terminal = m.id.as_str().trim();
        let said = |text: Option<String>| text.unwrap_or_default().trim().to_string();
        let moved = Move {
            conversation: m.resume_session_id.trim().into(),
            path: m
                .transcript_path
                .map(|path| path.trimmed().into_unverified_string())
                .unwrap_or_default(),
            run: said(m.lifecycle_id),
            forked: self.starts_fork(terminal, &said(m.source)).await,
            ..Move::default()
        };
        if terminal.is_empty() {
            return Err("missing id".into());
        }
        if moved.conversation.is_empty() {
            return Err("missing resume_session_id".into());
        }
        match self.conversation_moved(terminal, moved).await? {
            Some(taken) => taken(ctx.clone()).await,
            None => Ok(()),
        }
    }

    async fn receive_claude_mod_reach_report(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ClaudeModReachReportMessage,
    ) -> Result<Nothing, PartError> {
        if m.change == ClaudeModReachChange::FirstPollMissed {
            let reason = m.reason.unwrap_or_default();
            self.tender_resume_mod_missed(&ctx, &m.session_id, &reason)
                .await;
        } else {
            self.kick_session_inbox_addresses(m.session_id);
        }
        Ok(Nothing {})
    }
}
