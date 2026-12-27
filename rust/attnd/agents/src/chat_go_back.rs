//! Going back to an earlier message of a chat, and bringing back the turns that left.

use std::sync::Arc;

use attn_foundation::setting;
use attn_foundation::setting::CHAT_GO_BACK_ENABLED;
use attn_protocol::{
    ChatBringBackMessage, ChatNoteMessage, ChatNoteResult, ChatPointFiles, ChatPointFilesMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::bring_chat_back);
    f.commands.machine(false, Daemon::note_chat_turns);
    f.commands.machine(false, Daemon::chat_point_files);
}

#[methods]
impl Daemon {
    pub(super) fn require_go_back(&self) -> Result<(), PartError> {
        if setting::parse_bool(&self.setting(&CHAT_GO_BACK_ENABLED)) {
            return Ok(());
        }
        let key = &CHAT_GO_BACK_ENABLED.key;
        Err(format!("going back in a chat is off: turn on {key}").into())
    }

    async fn bring_chat_back(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatBringBackMessage,
    ) -> Result<Nothing, PartError> {
        self.require_go_back()?;
        let switching = self.chats.switching.lock(m.session_id.to_string());
        let _switching = ctx.wait(switching).await?;
        let chat = self.chat_of(&m.session_id).await?;
        chat.bring_back(&ctx, &m.session_id, &m.request_id, m.go_back)
            .await?;
        Ok(Nothing {})
    }

    async fn note_chat_turns(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatNoteMessage,
    ) -> Result<ChatNoteResult, PartError> {
        self.require_go_back()?;
        let chat = self.chat_of(&m.session_id).await?;
        let note = chat.note(&ctx, &m.session_id, m.back_to).await?;
        Ok(ChatNoteResult { note })
    }

    async fn chat_point_files(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatPointFilesMessage,
    ) -> Result<ChatPointFiles, PartError> {
        self.require_go_back()?;
        let chat = self.chat_of(&m.session_id).await?;
        chat.point_files(&ctx, &m.session_id, m.back_to).await
    }
}
