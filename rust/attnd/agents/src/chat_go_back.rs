//! Going on from an earlier place of a chat.

use std::sync::Arc;

use attn_foundation::setting;
use attn_foundation::setting::CHAT_GO_BACK_ENABLED;
use attn_harness::harness::{FilesOf, OldClient};
use attn_protocol::{
    ChatBringBackMessage, ChatFileDiff, ChatFileDiffMessage, ChatNoteMessage, ChatNoteResult,
    ChatPointFiles, ChatPointFilesMessage, ChatTree, ChatTreeMessage,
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
    f.commands.machine(true, Daemon::chat_tree);
    f.commands.machine(true, Daemon::chat_file_diff);
}

const NAMES_ONE: &str = "name either a message or a place of the chat";

fn files_of(
    message: Option<i64>,
    place: Option<i64>,
    restored: Option<i64>,
) -> Result<FilesOf, PartError> {
    match (message, place, restored) {
        (Some(_), None, None) => Err(PartError::from(attn_harness::Error::from(OldClient))),
        (None, Some(place), None) => Ok(FilesOf::Place(place)),
        (None, None, Some(restored)) => Ok(FilesOf::Restored(restored)),
        _ => Err(NAMES_ONE.into()),
    }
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
        _: CancelCtx,
        _: ChatBringBackMessage,
    ) -> Result<Nothing, PartError> {
        self.require_go_back()?;
        Err(OldClient.into())
    }

    async fn note_chat_turns(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatNoteMessage,
    ) -> Result<ChatNoteResult, PartError> {
        self.require_go_back()?;
        let chat = self.chat_of(&m.session_id).await?;
        let place = match (m.back_to, m.place) {
            (Some(_), None) => return Err(OldClient.into()),
            (None, Some(place)) => place,
            _ => return Err(NAMES_ONE.into()),
        };
        let note = chat.note(&ctx, &m.session_id, place).await?;
        Ok(ChatNoteResult { note })
    }

    async fn chat_point_files(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatPointFilesMessage,
    ) -> Result<ChatPointFiles, PartError> {
        self.require_go_back()?;
        let chat = self.chat_of(&m.session_id).await?;
        let of = files_of(m.back_to, m.place, m.restored)?;
        chat.point_files(&ctx, &m.session_id, of).await
    }

    async fn chat_tree(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatTreeMessage,
    ) -> Result<ChatTree, PartError> {
        self.require_go_back()?;
        let chat = self.chat_of(&m.session_id).await?;
        chat.tree(&ctx, &m.session_id).await
    }

    async fn chat_file_diff(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatFileDiffMessage,
    ) -> Result<ChatFileDiff, PartError> {
        self.require_go_back()?;
        let chat = self.chat_of(&m.session_id).await?;
        let of = files_of(None, m.place, m.restored)?;
        chat.file_diff(&ctx, &m.session_id, of, &m.path).await
    }
}
