use std::sync::Arc;
use std::time::Duration;

use attn_documents::files::Address;
use attn_foundation::command::HandlerError;
use attn_harness::harness::NoChat;
use attn_links::homegateway::*;
use attn_protocol::{AttachmentOwner, AttachmentPutMessage, SessionID};
use attn_rt::golang::quote;

use crate::prelude::*;
use attnd_base::asks::attachments::is_chat;
use attnd_base::phones::home_gateway_commands::{
    attachment_discard_unread, attachment_put_unread, chat_file_bring_unread,
};
use attnd_base::phones::phone_picture::is_chat_picture_media_type;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const MAX_ATTACHMENT_BYTES: i64 = 50 << 20;
const CHAT_PICTURE_MAX_BYTES: i64 = 20 << 20;
const UNSENT_ATTACHMENT_KEPT: Duration = Duration::from_secs(60 * 60);
const UNSENT_ASK_ATTACHMENT_TIMER: &str = "unsentAskAttachment";
const BROUGHT_CHAT_FILE_TIMER: &str = "broughtChatFile";

pub fn register(f: &mut Features) {
    f.gateway(
        "attachment_put",
        attachment_put_unread,
        |d, conn, asked: HomeGatewayAttachmentPut| async move {
            let life = d.life.clone();
            life.go("homeGatewayAttachmentPut", async move {
                let request_id = asked.request_id.clone();
                let result = match d
                    .handle_phone_attachment_put(&conn.phone.profile_id, asked)
                    .await
                {
                    Ok(result) => result,
                    Err(err) => HomeGatewayAttachmentPutResult {
                        request_id,
                        error: Some(err.to_string()),
                        ..HomeGatewayAttachmentPutResult::new()
                    },
                };
                let _ = conn.send(&result).await;
            });
            Ok(())
        },
    );
    f.gateway(
        "attachment_discard",
        attachment_discard_unread,
        |d, conn, asked: HomeGatewayAttachmentDiscard| async move {
            let life = d.life.clone();
            life.go("homeGatewayAttachmentDiscard", async move {
                let request_id = asked.request_id.clone();
                let discarded = d
                    .phone_attachment_discard(&conn.phone.profile_id, &asked.attachment_id)
                    .await;
                let _ = conn
                    .send(&HomeGatewayAttachmentDiscardResult {
                        request_id,
                        error: discarded.err().map(|err| err.to_string()),
                        ..HomeGatewayAttachmentDiscardResult::new()
                    })
                    .await;
            });
            Ok(())
        },
    );
    f.gateway(
        "chat_file_bring",
        chat_file_bring_unread,
        |d, conn, asked: HomeGatewayChatFileBring| async move {
            let life = d.life.clone();
            life.go("homeGatewayChatFileBring", async move {
                let request_id = asked.request_id.clone();
                let (path, error) =
                    match d.phone_chat_file_bring(&conn.phone.profile_id, asked).await {
                        Ok(path) => (Some(path), None),
                        Err(err) => (None, Some(err.to_string())),
                    };
                let _ = conn
                    .send(&HomeGatewayChatFileBringResult {
                        request_id,
                        path,
                        error,
                        ..HomeGatewayChatFileBringResult::new()
                    })
                    .await;
            });
            Ok(())
        },
    );
}

#[methods]
impl Daemon {
    async fn handle_phone_attachment_put(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayAttachmentPut,
    ) -> Result<HomeGatewayAttachmentPutResult, HandlerError> {
        let owner_kind = match asked.owner.kind.as_str() {
            HOME_GATEWAY_ATTACHMENT_OWNER_KIND_CHAT => attn_protocol::AttachmentOwnerKind::Chat,
            HOME_GATEWAY_ATTACHMENT_OWNER_KIND_ASK => attn_protocol::AttachmentOwnerKind::Ask,
            other => {
                return Err(format!("invalid attachment owner kind {}", quote(other)).into());
            }
        };
        let request_id = asked.request_id;
        let owner_id = asked.owner.id;
        let attachment_id = asked.attachment_id;
        let is_first = asked.offset == 0;
        let is_ask = owner_kind == attn_protocol::AttachmentOwnerKind::Ask;
        let is_chat = owner_kind == attn_protocol::AttachmentOwnerKind::Chat;
        let put = AttachmentPutMessage {
            owner: AttachmentOwner {
                kind: owner_kind,
                id: owner_id.clone(),
            },
            attachment_id: attachment_id.clone(),
            name: asked.name,
            offset: asked.offset,
            data_base64: asked.data_base64,
            r#final: asked.is_last,
            ..AttachmentPutMessage::new()
        };
        let taken = self
            .phone_attachment_put(profile, put, MAX_ATTACHMENT_BYTES, CHAT_PICTURE_MAX_BYTES)
            .await?;
        if is_ask && is_first {
            self.discard_attachment_later(
                profile,
                attachment_id.clone(),
                UNSENT_ASK_ATTACHMENT_TIMER,
            );
        }
        let mut result = HomeGatewayAttachmentPutResult {
            request_id,
            next_offset: taken.next_offset,
            ..HomeGatewayAttachmentPutResult::new()
        };
        if let Some(attachment) = taken.attachment {
            result.bytes = Some(attachment.bytes);
            let is_picture = is_chat && is_chat_picture_media_type(&attachment.media_type);
            result.media_type = Some(attachment.media_type);
            if is_picture
                && let Ok(picture) = self.chat_picture(profile, &owner_id, &attachment.id).await
            {
                result.media_type = Some(picture.media_type);
                result.width = Some(picture.width);
                result.height = Some(picture.height);
            }
        }
        Ok(result)
    }

    async fn phone_chat_file_bring(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayChatFileBring,
    ) -> Result<String, HandlerError> {
        let session = self
            .store
            .for_profile(profile)
            .session(&asked.session_id)
            .await;
        let Some(session) = session.filter(is_chat) else {
            return Err(NoChat(SessionID::new(asked.session_id)).into());
        };
        self.verify_chat_file_to_bring(profile, &asked.session_id, &asked.attachment_id)
            .await?;
        let host = session.host.as_deref().unwrap_or_default();
        let at = Address::Attachment {
            id: asked.attachment_id.clone(),
        };
        let path = self
            .bring_file_to_host(self.life.ctx(), profile, at, host)
            .await
            .map_err(|err| err.to_string())?;
        self.discard_attachment_later(profile, asked.attachment_id, BROUGHT_CHAT_FILE_TIMER);
        Ok(path)
    }

    fn discard_attachment_later(self: &Arc<Self>, profile: &str, id: String, timer: &'static str) {
        let (d, profile) = (self.clone(), profile.to_string());
        self.life
            .after_func(&self.clock, timer, UNSENT_ATTACHMENT_KEPT, move || {
                Box::pin(async move {
                    let _ = d.phone_attachment_discard(&profile, &id).await;
                })
            })
            .detach();
    }
}
