//! What a phone asks of a chat: to answer a call, to stop or go on, its pictures, and the rules that let calls run.

use std::collections::VecDeque;
use std::sync::Arc;

use attn_documents::livedoc::Time;
use attn_foundation::command::HandlerError;
use attn_links::homegateway::*;
use attn_protocol::{
    ApprovalRule, ChatApproveMessage, ChatContinueMessage, ChatRowsMessage, ChatStopMessage,
    ChatStopTarget, ChatWatchMessage, Command, CourierEndedEvent,
};
use attn_rt::golang::parse_rfc3339;
use attn_rt::receive::Client;
use attn_rt::{BoxFuture, files, pausepoint};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::Notify;

use super::home_gateway::PhoneConn;
use super::home_gateway_asks::image_chunk;
use super::home_gateway_commands::{
    NOTHING, chat_approve_unread, chat_picture_unread, chat_result_unread, chat_rows_unread,
    chat_watch_unread, frame_of,
};
use crate::agents::{ChatViewer, ChatWatches, ack_courier_of, close_courier_of};
use crate::daemon::{Daemon, Features, Nothing};
use crate::pausepoints;

pub fn register(f: &mut Features) {
    f.gateway(
        "chat_approve",
        chat_approve_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayChatApprove", async move {
                d.home_gateway_chat_approve(&conn, asked).await;
            });
            Ok(())
        },
    );
    f.gateway(
        "chat_watch",
        chat_watch_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatWatch {
                courier,
                session_id,
                resume,
                ..
            } = asked;
            let watch = ChatWatchMessage {
                courier,
                session_id,
                resume,
                ..ChatWatchMessage::new()
            };
            d.watch_chat_from(&conn, conn.arrival(), watch).await;
            Ok(())
        },
    );
    f.gateway("courier_ack", NOTHING, |_, conn, asked| async move {
        let HomeGatewayCourierAck {
            courier, applied, ..
        } = asked;
        ack_courier_of(&conn, courier, applied).await;
        Ok(())
    });
    f.gateway("courier_close", NOTHING, |_, conn, asked| async move {
        let HomeGatewayCourierClose { courier, .. } = asked;
        close_courier_of(&conn, courier).await;
        Ok(())
    });
    f.gateway("chat_rows", chat_rows_unread, |d, conn, asked| async move {
        d.home_gateway_chat_rows(&conn, asked);
        Ok(())
    });
    f.gateway(
        "chat_stop",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatStop {
                request_id,
                session_id,
                target,
                ..
            } = asked;
            let stop = ChatStopMessage {
                request_id: request_id.clone(),
                session_id: session_id.clone(),
                target: Some(ChatStopTarget {
                    conversation: target.conversation,
                    entry: target.entry,
                }),
                ..ChatStopMessage::new()
            };
            d.home_gateway_answer_chat(conn, session_id, request_id, stop)
                .await
        },
    );
    f.gateway(
        "chat_continue",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatContinue {
                request_id,
                session_id,
                ..
            } = asked;
            let go_on = ChatContinueMessage {
                request_id: request_id.clone(),
                session_id: session_id.clone(),
                ..ChatContinueMessage::new()
            };
            d.home_gateway_answer_chat(conn, session_id, request_id, go_on)
                .await
        },
    );
    f.gateway(
        "chat_picture",
        chat_picture_unread,
        |d, conn, asked| async move {
            let life = d.life.clone();
            life.go("homeGatewayChatPicture", async move {
                let _ = d.home_gateway_chat_picture(&conn, asked).await;
            });
            Ok(())
        },
    );
    f.gateway(
        "approval_rules",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayApprovalRules { request_id, .. } = asked;
            let store = d.store.for_profile(&conn.phone.profile_id);
            let rules = store.approval_rules().await;
            conn.send(&chat_result(request_id, rules)).await
        },
    );
    f.gateway(
        "approval_rule_revoke",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayApprovalRuleRevoke { request_id, id, .. } = asked;
            let store = d.store.for_profile(&conn.phone.profile_id);
            let revoked = store.revoke_approval_rule(&id).await;
            conn.send(&chat_result(request_id, revoked.map(|()| Vec::new())))
                .await
        },
    );
}

/// The chat bytes held for a phone that stopped reading, past which its link ends. The phone connects again and resumes.
/// Unacknowledged courier messages add at most the courier's send-ahead and one message per chat watched. Across the 7
/// chats in a production log, the largest default page was 143 KB deflated and the largest whole chat 146 KB (2026-12-22).
const QUEUE_TRIPWIRE: usize = 8 << 20;

#[derive(Default)]
struct Queued {
    messages: VecDeque<Vec<u8>>,
    bytes: usize,
    behind: bool,
}

/// The chat messages on their way to a phone. A courier adds to it without waiting for the phone.
#[derive(Default)]
pub struct PhoneQueue {
    queued: Mutex<Queued>,
    arrived: Notify,
    /// Told when the phone has stopped reading. Nothing is held for it from then on.
    pub behind: Notify,
}

impl PhoneQueue {
    fn add(&self, message: Vec<u8>) {
        let mut queued = self.queued.lock();
        if queued.behind {
            return;
        }
        if queued.bytes > QUEUE_TRIPWIRE {
            queued.messages = VecDeque::new();
            queued.behind = true;
            self.behind.notify_one();
            pausepoint::at_blocking(pausepoints::HOME_GATEWAY_PHONE_BEHIND);
            return;
        }
        queued.bytes += message.len();
        queued.messages.push_back(message);
        self.arrived.notify_one();
    }

    fn take(&self) -> Option<Vec<u8>> {
        let mut queued = self.queued.lock();
        let message = queued.messages.pop_front()?;
        queued.bytes -= message.len();
        Some(message)
    }
}

impl PhoneConn {
    /// Sends what is queued until the phone leaves.
    pub async fn send_queued(&self) {
        loop {
            tokio::select! {
                _ = self.ctx.done() => return,
                () = self.chat_queue.arrived.notified() => {}
            }
            while let Some(message) = self.chat_queue.take() {
                if self.send_frame(&message).await.is_err() {
                    return;
                }
            }
        }
    }
}

impl ChatViewer for PhoneConn {
    fn chats(&self) -> &ChatWatches {
        &self.chats
    }

    fn send_courier_frame(self: &Arc<Self>, _: &Daemon, frame: Vec<u8>) {
        self.chat_queue.add(frame);
    }

    fn send_courier_event(self: &Arc<Self>, d: &Daemon, ended: CourierEndedEvent) {
        let ended = HomeGatewayCourierEnded {
            courier: ended.courier,
            reason: ended.reason,
            outpost: ended.outpost,
            ..HomeGatewayCourierEnded::new()
        };
        d.queue_for_phone(self, &ended);
    }

    fn chat_opened(self: &Arc<Self>, _: &Arc<Daemon>) -> BoxFuture<()> {
        Box::pin(async {})
    }
}

fn chat_result(
    request_id: String,
    rules: Result<Vec<ApprovalRule>, impl ToString>,
) -> HomeGatewayChatResult {
    let (rules, error) = match rules {
        Ok(rules) => (rules, None),
        Err(err) => (Vec::new(), Some(err.to_string())),
    };
    let rules = rules.into_iter().map(|rule| HomeGatewayApprovalRule {
        id: rule.id,
        tool: rule.tool,
        pattern: rule.pattern,
        scope: rule.scope,
        made_in: rule.made_in,
        made_at: parse_rfc3339(&rule.made_at)
            .map(Time::from)
            .unwrap_or_default(),
    });
    HomeGatewayChatResult {
        request_id,
        error,
        rules: rules.collect(),
        ..HomeGatewayChatResult::new()
    }
}

impl Daemon {
    fn queue_for_phone(&self, conn: &PhoneConn, message: &impl Serialize) {
        match frame_of(message) {
            Ok(frame) => conn.chat_queue.add(frame),
            Err(err) => self.logf(&format!("Home Gateway: phone {}: {err}", conn.phone.id)),
        }
    }

    fn home_gateway_chat_rows(self: &Arc<Self>, conn: &Arc<PhoneConn>, asked: HomeGatewayChatRows) {
        let refuse = |d: &Daemon, conn: &PhoneConn, request_id: String, error: String| {
            let refused = HomeGatewayChatRowsResult {
                request_id,
                error,
                ..HomeGatewayChatRowsResult::new()
            };
            d.queue_for_phone(conn, &refused);
        };
        let request = asked.request_id;
        if request.is_empty() {
            return refuse(self, conn, request, "chat_rows needs a request_id".into());
        }
        let rows = ChatRowsMessage {
            session_id: asked.session_id,
            request_id: Some(request.clone()),
            from: asked.from,
            to: asked.to,
            limit: asked.limit,
            work: asked.work,
            waiting: asked.waiting,
            ..ChatRowsMessage::new()
        };
        let (d, conn) = (self.clone(), conn.clone());
        self.life.go("chatRows", async move {
            let profile = &conn.phone.profile_id;
            match d.framed_chat_rows(&conn.ctx, profile, rows).await {
                Ok(Some(frame)) => conn.chat_queue.add(frame),
                Ok(None) => {}
                Err(err) => refuse(&d, &conn, request, err.to_string()),
            }
        });
    }

    async fn home_gateway_chat_approve(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayChatApprove,
    ) {
        let request_id = asked.request_id.clone();
        let answered = self.approve_from_phone(conn, asked).await;
        let result = HomeGatewayChatApproveResult {
            request_id,
            error: answered.err().map(|err| err.to_string()),
            ..HomeGatewayChatApproveResult::new()
        };
        let _ = conn.send(&result).await;
    }

    async fn approve_from_phone(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayChatApprove,
    ) -> Result<(), HandlerError> {
        let id = &asked.session_id;
        let store = self.store.for_profile(&conn.phone.profile_id);
        if store.session(id).await.is_none() {
            let why = format!("session {id} is not a session of this pairing's profile");
            return Err(why.into());
        }
        let approval = ChatApproveMessage {
            request_id: asked.request_id,
            session_id: asked.session_id,
            call: asked.call,
            choice: asked.choice,
            patterns: Some(asked.patterns).filter(|patterns| !patterns.is_empty()),
            words: asked.words,
            ..ChatApproveMessage::new()
        };
        self.answer_chat_call(self.life.ctx(), approval).await
    }

    async fn home_gateway_answer_chat<M>(
        self: Arc<Self>,
        conn: Arc<PhoneConn>,
        session: String,
        request_id: String,
        asked: M,
    ) -> Result<(), String>
    where
        M: Command + Serialize + Send + Sync + 'static,
    {
        let profile = &conn.phone.profile_id;
        if let Err(err) = self.chat_profile_for(profile, &session).await {
            return conn.send(&chat_result(request_id, Err(err))).await;
        }
        let life = self.life.clone();
        life.go("homeGatewayAnswerChat", async move {
            let answered = self.call::<_, Nothing>(self.life.ctx(), asked).await;
            let result = chat_result(request_id, answered.map(|_| Vec::new()));
            let _ = conn.send(&result).await;
        });
        Ok(())
    }

    async fn home_gateway_chat_picture(
        &self,
        conn: &PhoneConn,
        asked: HomeGatewayChatPicture,
    ) -> Result<(), String> {
        let (request_id, offset) = (asked.request_id, asked.offset);
        let read = async {
            let (mime_type, file) = self
                .phone_chat_picture(&conn.phone.profile_id, &asked.session_id, &asked.picture_id)
                .await?;
            let name = format!("the picture {}", asked.picture_id);
            let read = files::run(move |fs| image_chunk(fs, &file, &name, offset));
            let (chunk, size) = read.await?;
            Ok::<_, HandlerError>((mime_type, chunk, size))
        };
        match read.await {
            Ok((mime_type, chunk, size)) => {
                conn.send(&HomeGatewayChatPictureChunk {
                    request_id,
                    offset,
                    size,
                    mime_type,
                    data_base64: BASE64_STANDARD.encode(chunk),
                    ..HomeGatewayChatPictureChunk::new()
                })
                .await
            }
            Err(err) => {
                conn.send(&HomeGatewayChatPictureError {
                    request_id,
                    message: err.to_string(),
                    ..HomeGatewayChatPictureError::new()
                })
                .await
            }
        }
    }
}
