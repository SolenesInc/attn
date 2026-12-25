//! What a phone asks of a chat: to answer a call, to stop or go on, its pictures, and the rules that let calls run.

use std::sync::Arc;

use attn_documents::livedoc::Time;
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::MAX_FRAME_ID;
use attn_harness::harness::NoChat;
use attn_links::homegateway::*;
use attn_protocol::{
    ApprovalRule, ChatApproveMessage, ChatContinueMessage, ChatStopMessage, ChatStopTarget, Command,
};
use attn_rt::files;
use attn_rt::golang::parse_rfc3339;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Serialize;

use super::home_gateway::PhoneConn;
use super::home_gateway_asks::image_chunk;
use super::home_gateway_commands::{
    NOTHING, chat_approve_unread, chat_picture_unread, chat_result_unread, chat_rows_unread,
    chat_watch_unread,
};
use crate::daemon::{Daemon, Features, Nothing};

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
                ..
            } = asked;
            let reason = d.refuse_chat_watch(&conn, &courier, &session_id).await;
            let ended = HomeGatewayCourierEnded {
                courier,
                reason,
                ..HomeGatewayCourierEnded::new()
            };
            conn.send(&ended).await
        },
    );
    f.gateway(
        "courier_ack",
        NOTHING,
        |_, _, _: HomeGatewayCourierAck| async { Ok(()) },
    );
    f.gateway(
        "courier_close",
        NOTHING,
        |_, _, _: HomeGatewayCourierClose| async { Ok(()) },
    );
    f.gateway("chat_rows", chat_rows_unread, |d, conn, asked| async move {
        let HomeGatewayChatRows {
            request_id,
            session_id,
            ..
        } = asked;
        let error = d.refuse_chat_rows(&conn, &request_id, &session_id).await;
        let refused = HomeGatewayChatRowsResult {
            request_id,
            error,
            ..HomeGatewayChatRowsResult::new()
        };
        conn.send(&refused).await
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
    /// Why no courier carries the chat to the phone. No chat runs yet, so there is always a reason.
    async fn refuse_chat_watch(&self, conn: &PhoneConn, courier: &str, session: &str) -> String {
        if courier.len() > MAX_FRAME_ID {
            return format!("a courier id is at most {MAX_FRAME_ID} bytes");
        }
        self.refuse_chat(conn, session).await
    }

    /// Why the phone gets no rows of the chat. No chat runs yet, so there is always a reason.
    async fn refuse_chat_rows(&self, conn: &PhoneConn, request: &str, session: &str) -> String {
        if request.is_empty() {
            return "chat_rows needs a request_id".into();
        }
        if request.len() > MAX_FRAME_ID {
            return format!("a chat_rows request id is at most {MAX_FRAME_ID} bytes");
        }
        self.refuse_chat(conn, session).await
    }

    async fn refuse_chat(&self, conn: &PhoneConn, session: &str) -> String {
        let reached = self.chat_profile_for(&conn.phone.profile_id, session).await;
        let refused = reached.err().unwrap_or_else(|| NoChat(session.into()));
        refused.to_string()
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
