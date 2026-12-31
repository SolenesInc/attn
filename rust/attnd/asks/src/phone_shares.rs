use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_links::homegateway::*;
use attn_protocol::go_values::CREW_KEY_REF_PREFIX;
use attn_protocol::{
    AttachmentDiscardMessage, AttachmentOwner, AttachmentPutMessage, QuickCaptureMailbox,
    QuickCaptureSendMessage, SessionID,
};

use crate::prelude::*;
use attnd_base::phones::home_gateway_commands::{
    share_discard_unread, share_file_unread, share_send_unread,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const SHARED_FILE_BYTES: i64 = 50 << 20;
const UNSENT_FILE_KEPT: Duration = Duration::from_secs(60 * 60);
const UNSENT_FILE_TIMER: &str = "unsentSharedFile";

pub fn register(f: &mut Features) {
    f.gateway(
        "share_file",
        share_file_unread,
        |d, conn, asked: HomeGatewayShareFile| async move {
            let life = d.life.clone();
            life.go("homeGatewayShareFile", async move {
                let request_id = asked.request_id.clone();
                let taken = d.take_shared_file(&conn.phone.profile_id, asked).await;
                let (next_offset, error) = match taken {
                    Ok(next_offset) => (next_offset, None),
                    Err(err) => (0, Some(err.to_string())),
                };
                let _ = conn
                    .send(&HomeGatewayShareFileResult {
                        request_id,
                        next_offset,
                        error,
                        ..HomeGatewayShareFileResult::new()
                    })
                    .await;
            });
            Ok(())
        },
    );
    f.gateway(
        "share_send",
        share_send_unread,
        |d, conn, asked: HomeGatewayShareSend| async move {
            let life = d.life.clone();
            life.go("homeGatewayShareSend", async move {
                let request_id = asked.request_id.clone();
                let sent = d.send_shared(&conn.phone.profile_id, asked).await;
                let _ = conn
                    .send(&HomeGatewayShareSendResult {
                        request_id,
                        error: sent.err().map(|err| err.to_string()),
                        ..HomeGatewayShareSendResult::new()
                    })
                    .await;
            });
            Ok(())
        },
    );
    f.gateway(
        "share_discard",
        share_discard_unread,
        |d, conn, asked: HomeGatewayShareDiscard| async move {
            let life = d.life.clone();
            life.go("homeGatewayShareDiscard", async move {
                let request_id = asked.request_id.clone();
                let discarded = d.discard_shared(&conn.phone.profile_id, asked).await;
                let _ = conn
                    .send(&HomeGatewayShareDiscardResult {
                        request_id,
                        error: discarded.err().map(|err| err.to_string()),
                        ..HomeGatewayShareDiscardResult::new()
                    })
                    .await;
            });
            Ok(())
        },
    );
}

#[methods]
impl Daemon {
    async fn take_shared_file(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayShareFile,
    ) -> Result<i64, HandlerError> {
        let sent = (asked.data_base64.len() / 4 * 3) as i64;
        if asked.offset + sent > SHARED_FILE_BYTES + 2 {
            return Err(format!(
                "the file is larger than {} MB, the most that a phone can share",
                SHARED_FILE_BYTES >> 20
            )
            .into());
        }
        let put = AttachmentPutMessage {
            owner: AttachmentOwner {
                kind: attn_protocol::AttachmentOwnerKind::QuickCapture,
                id: asked.share_id,
            },
            attachment_id: asked.file_id,
            name: asked.name,
            offset: asked.offset,
            data_base64: asked.data_base64,
            r#final: asked.is_last,
            ..AttachmentPutMessage::new()
        };
        let (is_first, file) = (put.offset == 0, put.attachment_id.clone());
        let taken = self.attachment_put(profile, put).await?;
        if is_first {
            self.discard_if_unsent(profile, file);
        }
        Ok(taken.next_offset)
    }

    fn discard_if_unsent(self: &Arc<Self>, profile: &str, file: String) {
        let (d, profile) = (self.clone(), profile.to_string());
        let discard = AttachmentDiscardMessage {
            attachment_id: file,
            ..AttachmentDiscardMessage::new()
        };
        self.life
            .after_func(
                &self.clock,
                UNSENT_FILE_TIMER,
                UNSENT_FILE_KEPT,
                move || {
                    Box::pin(async move {
                        let _ = d.attachment_discard(&profile, discard).await;
                    })
                },
            )
            .detach();
    }

    async fn send_shared(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayShareSend,
    ) -> Result<(), HandlerError> {
        let mailbox = match (asked.crew_member, asked.session_id) {
            (Some(member), None) => {
                let keyed = format!("{CREW_KEY_REF_PREFIX}{member}");
                let member = self.crew_member_in(profile, &keyed).await?;
                let member = member.ok_or("this crew member is no longer in this profile")?;
                QuickCaptureMailbox {
                    kind: attn_protocol::QuickCaptureMailboxKind::CrewMember,
                    member_id: Some(member.id),
                    session_id: None,
                }
            }
            (None, Some(session)) => QuickCaptureMailbox {
                kind: attn_protocol::QuickCaptureMailboxKind::Session,
                member_id: None,
                session_id: Some(SessionID::new(session)),
            },
            _ => return Err("name one crew member or one session".into()),
        };
        let module = match asked.module {
            Some(name) => Some(self.running_module(profile, &name).await?.manifest.title),
            None => None,
        };
        let capture = QuickCaptureSendMessage {
            capture_id: asked.share_id,
            mailbox,
            content: asked.text,
            attachment_ids: asked.file_ids,
            module,
            ..QuickCaptureSendMessage::new()
        };
        self.send_quick_capture(profile, capture).await?;
        Ok(())
    }

    async fn discard_shared(
        &self,
        profile: &str,
        asked: HomeGatewayShareDiscard,
    ) -> Result<(), HandlerError> {
        for id in asked.file_ids {
            let discard = AttachmentDiscardMessage {
                attachment_id: id,
                ..AttachmentDiscardMessage::new()
            };
            self.attachment_discard(profile, discard).await?;
        }
        Ok(())
    }
}
