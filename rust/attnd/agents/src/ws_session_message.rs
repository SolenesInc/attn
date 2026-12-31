//! The latest messages of a session's agent, which the app annotates.

use std::sync::Arc;

use attn_protocol::{
    MonitorAssistantWindowMessage, MonitorAssistantWindowResult, SessionID, SessionMessage,
    SessionMessageWindowStatus, SessionMessagesGetMessage, SessionMessagesGetResultMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::zero_if_null;
use attn_rt::receive::{From, Holds, PartError, Recovery, Rules, in_order_beside, within_profile};
use serde::Deserialize;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// Go's own numbers, which its transcript reader applies.
const MESSAGE_MAX_CHARS: usize = 64 * 1024;

const WINDOW_MESSAGES: usize = 32;

const WINDOW_MAX_CHARS: usize = 256 * 1024;

const NOT_WATCHED: &str = "live transcript watching is unavailable for this session";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::get_session_messages,
        Holds,
        within_profile(|d: &Daemon, profile, m: &SessionMessagesGetMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &SessionMessagesGetMessage, refusal| {
                let refused = SessionMessagesGetResultMessage {
                    error: Some(refusal.reason().into()),
                    ..unread_messages(&m.request_id, m.session_id.as_str())
                };
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
}

/// Go's harness.AssistantWindow as its JSON, which names each field as Go does.
#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
pub struct Window {
    status: SessionMessageWindowStatus,
    #[serde(deserialize_with = "zero_if_null")]
    messages: Vec<WindowMessage>,
    report: WindowReport,
    detail: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct WindowMessage {
    key: String,
    content: String,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct WindowReport {
    dropped_oversize: usize,
    largest_dropped: usize,
    dropped_old: usize,
    omitted_prefix: bool,
}

impl WindowReport {
    fn truncated(&self) -> bool {
        self.omitted_prefix || self.dropped_oversize > 0 || self.dropped_old > 0
    }
}

fn unread_messages(request: &str, session: &str) -> SessionMessagesGetResultMessage {
    SessionMessagesGetResultMessage {
        request_id: request.into(),
        session_id: SessionID::new(session.trim()),
        status: attn_protocol::SessionMessageWindowStatus::Unavailable,
        ..SessionMessagesGetResultMessage::default()
    }
}

#[methods]
impl Daemon {
    async fn get_session_messages(self: Arc<Self>, from: From<Self>, m: SessionMessagesGetMessage) {
        let id = m.session_id.as_str().trim();
        if self.outpost_of_session(id).await.is_none() {
            return self.answer_session_messages(from, m).await;
        }
        let order = self.session_order(id);
        let (life, client) = (self.life.clone(), from.client.clone());
        in_order_beside(&life, &client, &order, async move {
            self.answer_session_messages(from, m).await;
        })
        .await;
    }

    async fn answer_session_messages(
        self: &Arc<Self>,
        from: From<Self>,
        m: SessionMessagesGetMessage,
    ) {
        let mut result = unread_messages(&m.request_id, m.session_id.as_str());
        if let Err(err) = self
            .read_session_messages(&from.client.selected_profile(), &mut result)
            .await
        {
            result.error = Some(err.to_string());
        }
        self.send_to_client(&from.client, &result);
    }

    async fn read_session_messages(
        self: &Arc<Self>,
        profile: &str,
        result: &mut SessionMessagesGetResultMessage,
    ) -> Result<(), PartError> {
        let id = result.session_id.clone();
        if id.is_empty() {
            return Err("session_messages_get: session_id is required".into());
        }
        let store = self.store.for_profile(profile);
        let Some(session) = store.session(id.as_str()).await else {
            return Err(format!("session_messages_get: unknown session {id}").into());
        };
        let asked = MonitorAssistantWindowMessage {
            session_id: id.clone(),
            ..MonitorAssistantWindowMessage::default()
        };
        let answer: MonitorAssistantWindowResult =
            self.call(&CancelCtx::background(), asked).await?;
        let window: Window = serde_json::from_str(&answer.window)?;
        result.success = true;
        if !answer.available {
            result.detail = Some(NOT_WATCHED.into());
            self.logf(&format!(
                "session_messages_get: {id}: {NOT_WATCHED} (agent={} dir={})",
                session.agent, session.directory
            ));
            return Ok(());
        }
        self.log_window(id.as_str(), &window);
        result.status = window.status;
        result.detail = Some(window.detail).filter(|detail| !detail.is_empty());
        result.truncated = window.report.truncated();
        let messages = window.messages.into_iter().map(|message| SessionMessage {
            key: message.key,
            markdown: message.content,
        });
        result.messages = messages.collect();
        Ok(())
    }

    fn log_window(&self, id: &str, window: &Window) {
        let report = &window.report;
        if report.dropped_oversize > 0 {
            self.logf(&format!(
                "session_messages_get: {id}: dropped {} message(s) over the {MESSAGE_MAX_CHARS}-char per-message cap (largest {} chars); annotations cannot address a partial message",
                report.dropped_oversize, report.largest_dropped
            ));
        }
        if report.dropped_old > 0 {
            let held = window.messages.len();
            self.logf(&format!(
                "session_messages_get: {id}: window held {held} of {} message(s); caps are {WINDOW_MESSAGES} messages / {WINDOW_MAX_CHARS} chars",
                held + report.dropped_old
            ));
        }
        if report.omitted_prefix {
            self.logf(&format!(
                "session_messages_get: {id}: annotatable window began at the bounded transcript tail"
            ));
        }
    }
}
