//! The drafts of chats, which the app and the phones of a profile share.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_links::homegateway::*;
use attn_protocol::{ChatDraft, ChatDraftPicture, Draft, DraftOwner};
use attn_store::{DraftError, Kind};

use crate::home_gateway::CHAT_DRAFTS_API;
use crate::prelude::*;
use attnd_base::asks::attachments::is_chat;
use attnd_base::asks::drafts::FOR_CHAT;
use attnd_base::phones::home_gateway_commands::chat_draft_save_unread;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::phones::home_gateway::PhoneConn;

pub fn register(f: &mut Features) {
    f.gateway(
        "chat_draft_save",
        chat_draft_save_unread,
        |d, conn, asked| async move { d.home_gateway_chat_draft_save(&conn, asked).await },
    );
}

fn of_chat(session: &str) -> DraftOwner {
    DraftOwner {
        kind: FOR_CHAT.into(),
        id: session.into(),
    }
}

fn gateway_draft(draft: Draft) -> HomeGatewayChatDraft {
    let written = draft.chat.unwrap_or_default();
    let pictures = written.pictures.into_iter().flatten();
    let pictures = pictures.map(|at| HomeGatewayChatDraftPicture {
        id: at.picture.id,
        width: at.picture.width,
        height: at.picture.height,
    });
    HomeGatewayChatDraft {
        session_id: draft.owner.id,
        generation: draft.generation,
        text: written.markdown.unwrap_or(written.text),
        pictures: pictures.collect(),
    }
}

#[methods]
impl Daemon {
    pub async fn home_gateway_send_drafts(&self, conn: &PhoneConn) -> Result<(), String> {
        if conn.api() < CHAT_DRAFTS_API {
            return Ok(());
        }
        let stored = self.store.drafts(&conn.phone.profile_id).await;
        let stored = stored.map_err(|err| err.to_string())?.into_iter();
        let drafts = stored.filter(|draft| draft.owner.kind == FOR_CHAT);
        conn.send(&HomeGatewayChatDrafts {
            drafts: drafts.map(gateway_draft).collect(),
            ..HomeGatewayChatDrafts::new()
        })
        .await
    }

    pub async fn home_gateway_send_draft_changes(&self, conn: &PhoneConn) -> Result<(), String> {
        let changed = conn.take_changed_drafts();
        if conn.api() < CHAT_DRAFTS_API {
            return Ok(());
        }
        for session in changed {
            let draft = self
                .store
                .draft(&conn.phone.profile_id, of_chat(&session))
                .await;
            let Some(draft) = draft.map_err(|err| err.to_string())? else {
                continue;
            };
            conn.send(&HomeGatewayChatDraftChanged {
                draft: gateway_draft(draft),
                ..HomeGatewayChatDraftChanged::new()
            })
            .await?;
        }
        Ok(())
    }

    async fn home_gateway_chat_draft_save(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayChatDraftSave,
    ) -> Result<(), String> {
        let profile = &conn.phone.profile_id;
        let owner = of_chat(&asked.session_id);
        let mut result = HomeGatewayChatDraftSaveResult {
            request_id: asked.request_id.clone(),
            generation: asked.generation,
            ..HomeGatewayChatDraftSaveResult::new()
        };
        match self.save_draft_of_phone(profile, asked).await {
            Ok(Ok(())) => {}
            Ok(Err(err)) => {
                result.error = Some(err.to_string());
                match err {
                    DraftError::Stale { generation } => {
                        (result.stale, result.generation) = (Some(true), generation);
                    }
                    DraftError::Store(err) if err.is(Kind::DraftOwnerGone) => {
                        result.closed = Some(true);
                    }
                    DraftError::Store(_) => result.closed = self.chat_closed(profile, &owner).await,
                }
            }
            Err(err) => {
                result.error = Some(err.to_string());
                result.closed = self.chat_closed(profile, &owner).await;
            }
        }
        conn.send(&result).await?;
        if result.error.is_none() {
            self.project_draft(profile, owner).await;
        }
        Ok(())
    }

    async fn chat_closed(&self, profile: &str, owner: &DraftOwner) -> Option<bool> {
        let session = self.store.for_profile(profile).session(&owner.id).await;
        (!session.is_some_and(|session| is_chat(&session))).then_some(true)
    }

    async fn save_draft_of_phone(
        self: &Arc<Self>,
        profile: &str,
        asked: HomeGatewayChatDraftSave,
    ) -> Result<Result<(), DraftError>, HandlerError> {
        let draft = Draft {
            owner: of_chat(&asked.session_id),
            generation: asked.generation,
            chat: self.chat_draft_from_phone(profile, asked).await?,
            ..Draft::default()
        };
        self.save_draft(profile, draft).await
    }

    async fn chat_draft_from_phone(
        &self,
        profile: &str,
        asked: HomeGatewayChatDraftSave,
    ) -> Result<Option<ChatDraft>, HandlerError> {
        if asked.text.is_empty() && asked.pictures.is_empty() {
            return Ok(None);
        }
        let mut pictures = Vec::new();
        for (number, id) in (1..).zip(&asked.pictures) {
            pictures.push(ChatDraftPicture {
                number,
                picture: self.chat_picture(profile, &asked.session_id, id).await?,
            });
        }
        Ok(Some(ChatDraft {
            markdown: Some(asked.text),
            pictures: Some(pictures).filter(|pictures| !pictures.is_empty()),
            ..ChatDraft::default()
        }))
    }
}
