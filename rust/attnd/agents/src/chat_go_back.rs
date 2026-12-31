//! Going on from an earlier place of a chat.

use std::sync::Arc;

use attn_harness::harness::FilesOf;
use attn_protocol::{
    ChatFileDiff, ChatFileDiffMessage, ChatNoteMessage, ChatNoteResult, ChatPointFiles,
    ChatPointFilesMessage, ChatTree, ChatTreeMessage,
};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::note_chat_turns);
    f.commands.machine(false, Daemon::chat_point_files);
    f.commands.machine(true, Daemon::chat_tree);
    f.commands.machine(true, Daemon::chat_file_diff);
}

fn files_of(place: Option<i64>, restored: Option<i64>) -> Result<FilesOf, PartError> {
    match (place, restored) {
        (Some(place), None) => Ok(FilesOf::Place(place)),
        (None, Some(restored)) => Ok(FilesOf::Restored(restored)),
        _ => Err("name either a place of the chat or a message that moved files".into()),
    }
}

#[methods]
impl Daemon {
    async fn note_chat_turns(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatNoteMessage,
    ) -> Result<ChatNoteResult, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        let note = chat.note(&ctx, m.session_id.as_str(), m.place).await?;
        Ok(ChatNoteResult { note })
    }

    async fn chat_point_files(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatPointFilesMessage,
    ) -> Result<ChatPointFiles, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        let of = files_of(m.place, m.restored)?;
        chat.point_files(&ctx, m.session_id.as_str(), of).await
    }

    async fn chat_tree(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatTreeMessage,
    ) -> Result<ChatTree, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        chat.tree(&ctx, m.session_id.as_str()).await
    }

    async fn chat_file_diff(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: ChatFileDiffMessage,
    ) -> Result<ChatFileDiff, PartError> {
        let chat = self.chat_of(m.session_id.as_str()).await?;
        let of = files_of(m.place, m.restored)?;
        chat.file_diff(&ctx, m.session_id.as_str(), of, &m.path)
            .await
    }
}
