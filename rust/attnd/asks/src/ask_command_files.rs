use std::sync::Arc;

use attn_documents::files::{Address, File, Viewer};
use attn_foundation::command::HandlerError;
use attn_protocol::{Attachment, AttachmentDiscardMessage, AttachmentOwner, AttachmentPutMessage};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;
use attn_store::{ATTACHMENT_COMMITTED, ATTACHMENT_READY};
use base64::prelude::{BASE64_STANDARD, Engine};
use futures_util::StreamExt;
use uuid::Uuid;

use crate::attachments::OF_ASK_RUN;
use crate::prelude::*;
use attnd_base::asks::ask_command_runs::AskCommandOpen;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// A carry holds one chunk. In Go, from oma to ai-sandbox, 37 and 60 MiB files added about 10 MiB to the home daemon's RSS
/// and 2 MiB to the outpost's, at 17.5 MiB/s (2026-12-08).
const CHUNK_BYTES: u64 = 1 << 20;

/// The largest real recording is 36.7 MiB (2026-12-08). 64 MiB takes about 4 s at 17.5 MiB/s.
const LIMIT: u64 = 64 << 20;

#[methods]
impl Daemon {
    async fn open_ask_command_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        open: &AskCommandOpen,
        profile: &str,
    ) -> Result<Arc<dyn File>, HandlerError> {
        let command = &open.command;
        let named = &command.file;
        let name = match named.strip_prefix('~') {
            Some(below) if below.is_empty() || below.starts_with('/') => {
                let machine = self.machine_for(&command.host);
                filepath::join(&[&self.machine_home(machine.id()).await?, below])
            }
            _ if filepath::is_abs(named) => named.clone(),
            _ => filepath::join(&[&command.folder, named]),
        };
        let at = Address::Path {
            host: command.host.clone(),
            path: name,
        };
        let by = Viewer {
            profile_id: profile.into(),
        };
        Ok(self.addressed_files().await.open(ctx, &by, &at).await?)
    }

    /// Copies the file that the run made to the home, as an attachment of its ask.
    pub(super) async fn carry_ask_command_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        open: &AskCommandOpen,
        profile: &str,
    ) -> Result<Attachment, HandlerError> {
        let id = Uuid::new_v4().to_string();
        let carried = self.carry_into(ctx, open, profile, &id).await;
        if carried.is_err() {
            let unfinished = AttachmentDiscardMessage {
                attachment_id: id.clone(),
                ..AttachmentDiscardMessage::new()
            };
            if let Err(err) = self.attachment_discard(profile, unfinished).await {
                self.logf(&format!(
                    "ask commands: discarding the unfinished carry {id}: {err}"
                ));
            }
        }
        carried
    }

    async fn carry_into(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        open: &AskCommandOpen,
        profile: &str,
        id: &str,
    ) -> Result<Attachment, HandlerError> {
        let file = self.open_ask_command_file(ctx, open, profile).await?;
        let mut left = file.info().bytes;
        if left > LIMIT {
            return Err(format!(
                "it holds {:.1} MiB, and attn carries a file of at most {} MiB",
                left as f64 / (1 << 20) as f64,
                LIMIT >> 20
            )
            .into());
        }
        let mut content = file.read(ctx, 0, left).await?;
        let mut read = Vec::new();
        let mut offset = 0;
        loop {
            let size = left.min(CHUNK_BYTES) as usize;
            while read.len() < size {
                let part = content.next().await.ok_or("unexpected EOF")??;
                read.extend_from_slice(&part);
            }
            let rest = read.split_off(size);
            left -= size as u64;
            let put = AttachmentPutMessage {
                attachment_id: id.into(),
                owner: AttachmentOwner {
                    kind: OF_ASK_RUN.into(),
                    id: open.stored.id.clone(),
                },
                name: filepath::base(&open.command.file).into(),
                offset,
                data_base64: BASE64_STANDARD.encode(&read),
                r#final: left == 0,
                ..AttachmentPutMessage::new()
            };
            let carried = self.attachment_put(profile, put).await?;
            if left == 0 {
                return self.commit_carried_file(profile, id).await;
            }
            offset = carried.next_offset;
            read = rest;
        }
    }

    async fn commit_carried_file(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<Attachment, HandlerError> {
        let _held = self.asks.attachments.lock().await;
        let store = self.store.for_profile(profile);
        let ready = store
            .attachment(id)
            .await?
            .filter(|held| held.profile_id == profile && held.state == ATTACHMENT_READY);
        let Some(mut held) = ready else {
            return Err(format!("attachment {id} is not ready").into());
        };
        held.state = ATTACHMENT_COMMITTED.into();
        store.save_attachment(held.clone()).await?;
        Ok(held.attachment)
    }
}
