//! What a phone asks of a chat: to answer a call, to stop or go on, its pictures, and the rules that let calls run.

use std::sync::Arc;

use attn_documents::livedoc::Time;
use attn_foundation::command::HandlerError;
use attn_links::homegateway::*;
use attn_protocol::{
    ApprovalRule, ChatApproveMessage, ChatBackgroundMessage, ChatContinueMessage,
    ChatDismissFailureMessage, ChatFailure, ChatFileDiffMessage, ChatModelMessage, ChatNoteMessage,
    ChatNoteResult, ChatPointFilesMessage, ChatRowsMessage, ChatStopMessage, ChatStopTarget,
    ChatTreeMessage, ChatWatchMessage, Command, SessionID,
};
use attn_rt::files;
use attn_rt::golang::parse_rfc3339;
use attn_rt::receive::{Client, PartError};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::home_gateway_asks::image_chunk;
use crate::old_phones::chat_go_back;
use crate::prelude::*;
use attnd_api::agents::chat_watch::{ack_courier_of, close_courier_of};
use attnd_base::agents::chat_page::PageAsked;
use attnd_base::conversations::chat_failure::failure_of;
use attnd_base::daemon::route::Nothing;
use attnd_base::phones::home_gateway_commands::{
    NOTHING, chat_approve_unread, chat_picture_unread, chat_result_unread, chat_rows_unread,
    chat_watch_unread,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;
use attnd_state::phones::home_gateway_chat::PhoneQueue;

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
                session_id: SessionID::new(session_id),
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
        if chat_go_back::has_retired_aside(&asked) {
            d.refuse_chat_page(
                &conn,
                asked.request_id,
                chat_go_back::retired_error().to_string(),
            );
            return Ok(());
        }
        let HomeGatewayChatRows { request_id, .. } = asked;
        let rows = ChatRowsMessage {
            session_id: SessionID::new(asked.session_id),
            request_id: Some(request_id),
            from: asked.from,
            to: asked.to,
            limit: asked.limit,
            work: asked.work,
            waiting: asked.waiting,
            place: asked.place,
            ..ChatRowsMessage::new()
        };
        d.home_gateway_chat_page(&conn, PageAsked::Rows(rows));
        Ok(())
    });
    f.gateway("chat_tree", chat_rows_unread, |d, conn, asked| async move {
        let HomeGatewayChatTree {
            request_id,
            session_id,
            ..
        } = asked;
        let tree = ChatTreeMessage {
            request_id,
            session_id: SessionID::new(session_id),
            ..ChatTreeMessage::new()
        };
        d.home_gateway_chat_page(&conn, PageAsked::Tree(tree));
        Ok(())
    });
    f.gateway(
        "chat_file_diff",
        chat_rows_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatFileDiff {
                request_id,
                session_id,
                place,
                restored,
                path,
                ..
            } = asked;
            let diff = ChatFileDiffMessage {
                request_id,
                session_id: SessionID::new(session_id),
                place,
                restored,
                path,
                ..ChatFileDiffMessage::new()
            };
            d.home_gateway_chat_page(&conn, PageAsked::FileDiff(diff));
            Ok(())
        },
    );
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
                session_id: SessionID::new(&session_id),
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
        "chat_call_stop",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatCallStop {
                request_id,
                session_id,
                call,
                ..
            } = asked;
            let stop = ChatStopMessage {
                request_id: request_id.clone(),
                session_id: SessionID::new(&session_id),
                call: Some(call),
                ..ChatStopMessage::new()
            };
            d.home_gateway_answer_chat(conn, session_id, request_id, stop)
                .await
        },
    );
    f.gateway(
        "chat_background",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatBackground {
                request_id,
                session_id,
                call,
                ..
            } = asked;
            let background = ChatBackgroundMessage {
                request_id: request_id.clone(),
                session_id: SessionID::new(&session_id),
                call,
                ..ChatBackgroundMessage::new()
            };
            d.home_gateway_answer_chat(conn, session_id, request_id, background)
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
                session_id: SessionID::new(&session_id),
                ..ChatContinueMessage::new()
            };
            d.home_gateway_answer_chat(conn, session_id, request_id, go_on)
                .await
        },
    );
    f.gateway(
        "chat_dismiss_failure",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatDismissFailure {
                request_id,
                session_id,
                target,
                ..
            } = asked;
            let dismiss = ChatDismissFailureMessage {
                request_id: request_id.clone(),
                session_id: SessionID::new(&session_id),
                target,
                ..ChatDismissFailureMessage::new()
            };
            d.home_gateway_answer_chat(conn, session_id, request_id, dismiss)
                .await
        },
    );
    f.gateway(
        "chat_model",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatModel {
                request_id,
                session_id,
                agent,
                model,
                effort,
                ..
            } = asked;
            let pick = ChatModelMessage {
                request_id: request_id.clone(),
                session_id: SessionID::new(&session_id),
                harness: agent.filter(|agent| !agent.is_empty()),
                model,
                effort: effort.filter(|effort| !effort.is_empty()),
                ..ChatModelMessage::new()
            };
            d.home_gateway_answer_chat(conn, session_id, request_id, pick)
                .await
        },
    );
    f.gateway(
        "chat_note",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatNote {
                request_id,
                session_id,
                place,
                ..
            } = asked;
            let Some(place) = place else {
                return conn
                    .send(&chat_result(request_id, Err(chat_go_back::retired_error())))
                    .await;
            };
            let note = ChatNoteMessage {
                request_id: request_id.clone(),
                session_id: SessionID::new(&session_id),
                place,
                ..ChatNoteMessage::new()
            };
            let written = |request_id, wrote: ChatNoteResult| HomeGatewayChatResult {
                request_id,
                note: Some(wrote.note),
                ..HomeGatewayChatResult::new()
            };
            d.home_gateway_tell_chat(conn, session_id, request_id, note, written)
                .await
        },
    );
    f.gateway(
        "chat_point_files",
        chat_result_unread,
        |d, conn, asked| async move {
            let HomeGatewayChatPointFiles {
                request_id,
                session_id,
                place,
                restored,
                ..
            } = asked;
            if place.or(restored).is_none() {
                return conn
                    .send(&chat_result(request_id, Err(chat_go_back::retired_error())))
                    .await;
            }
            let point = ChatPointFilesMessage {
                request_id,
                session_id: SessionID::new(session_id),
                place,
                restored,
                ..ChatPointFilesMessage::new()
            };
            d.home_gateway_chat_page(&conn, PageAsked::Files(point));
            Ok(())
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

#[methods]
impl PhoneQueue {
    fn take(&self) -> Option<Vec<u8>> {
        let mut queued = self.queued.lock();
        let message = queued.messages.pop_front()?;
        queued.bytes -= message.len();
        Some(message)
    }
}

#[methods]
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

pub(crate) fn phone_failure(failure: ChatFailure) -> HomeGatewayChatFailure {
    HomeGatewayChatFailure {
        kind: failure.kind.as_str().to_owned(),
        text: failure.text,
        details: failure.details,
        steps: failure
            .steps
            .into_iter()
            .map(|step| step.as_str().to_owned())
            .collect(),
        model: failure.model,
        limit: failure.limit,
        resets_at: failure.resets_at,
    }
}

pub(crate) fn chat_result(
    request_id: String,
    rules: Result<Vec<ApprovalRule>, impl Into<PartError>>,
) -> HomeGatewayChatResult {
    let (rules, failure) = match rules {
        Ok(rules) => (rules, None),
        Err(err) => (Vec::new(), Some(failure_of(&err.into()))),
    };
    let rules = rules.into_iter().map(|rule| HomeGatewayApprovalRule {
        id: rule.id,
        tool: rule.tool,
        pattern: rule.pattern,
        scope: rule.scope.to_string(),
        made_in: rule.made_in.into_inner(),
        made_at: parse_rfc3339(&rule.made_at)
            .map(Time::from)
            .unwrap_or_default(),
    });
    HomeGatewayChatResult {
        request_id,
        error: failure.as_ref().map(|failure| failure.said().into()),
        rules: rules.collect(),
        ..HomeGatewayChatResult::new()
    }
}

#[methods]
impl Daemon {
    fn refuse_chat_page(&self, conn: &PhoneConn, request_id: String, error: String) {
        let refused = HomeGatewayChatRowsResult {
            request_id,
            error,
            ..HomeGatewayChatRowsResult::new()
        };
        self.queue_for_phone(conn, &refused);
    }

    fn home_gateway_chat_page(self: &Arc<Self>, conn: &Arc<PhoneConn>, asked: PageAsked) {
        let request = asked.request().to_string();
        if request.is_empty() {
            let command = asked.command();
            return self.refuse_chat_page(conn, request, format!("{command} needs a request_id"));
        }
        let (d, conn) = (self.clone(), conn.clone());
        self.life.go("chatPage", async move {
            let profile = &conn.phone.profile_id;
            match d.framed_chat_page(&conn.ctx, profile, asked).await {
                Ok(Some(frame)) => conn.chat_queue.add(frame),
                Ok(None) => {}
                Err(err) => d.refuse_chat_page(&conn, request, err.to_string()),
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
            error: answered.err().map(|err| failure_of(&err).said().into()),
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
            session_id: SessionID::new(asked.session_id),
            call: asked.call,
            choice: attn_protocol::ChatApprovalChoice::from_wire(asked.choice),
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
        let done = |request_id, _: Nothing| HomeGatewayChatResult {
            request_id,
            ..HomeGatewayChatResult::new()
        };
        self.home_gateway_tell_chat(conn, session, request_id, asked, done)
            .await
    }

    async fn home_gateway_tell_chat<M, R>(
        self: Arc<Self>,
        conn: Arc<PhoneConn>,
        session: String,
        request_id: String,
        asked: M,
        result: fn(String, R) -> HomeGatewayChatResult,
    ) -> Result<(), String>
    where
        M: Command + Serialize + Send + Sync + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        let profile = &conn.phone.profile_id;
        if let Err(err) = self.chat_profile_for(profile, &session).await {
            return conn.send(&chat_result(request_id, Err(err))).await;
        }
        let life = self.life.clone();
        life.go("homeGatewayAnswerChat", async move {
            let answered = self.call::<_, R>(self.life.ctx(), asked).await;
            let result = match answered {
                Ok(answer) => result(request_id, answer),
                Err(err) => chat_result(request_id, Err(err)),
            };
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
