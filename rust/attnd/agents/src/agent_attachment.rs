//! Saves a file that the user sent an agent.

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use attn_foundation::command::{AgentAttachmentArgs, Caller, HandlerError, Then};
use attn_protocol::{AttachmentGetMessage, AttachmentResult, ProfileRef, SessionID};
use attn_rt::golang::decode_base64;
use attn_rt::golang::filepath::dir;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::{CancelCtx, files};
use attn_transcript::prompts;

use crate::prelude::*;
use attnd_base::desktops_files::caller_paths::caller_destination;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("agent attachment", Daemon::run_agent_attachment);
}

/// A file beside the one the caller asked for, gone when dropped.
struct Download(PathBuf);

impl Download {
    async fn remove(mut self) {
        let path = std::mem::take(&mut self.0);
        files::outside(move |fs| {
            let _ = fs.remove_file(path);
        })
        .await;
    }
}

impl Drop for Download {
    fn drop(&mut self) {
        let path = std::mem::take(&mut self.0);
        if path.as_os_str().is_empty() {
            return;
        }
        files::clean_up_outside(move |fs| {
            let _ = fs.remove_file(path);
        });
    }
}

fn append(mut file: File, path: &Path, data: &[u8]) -> Result<File, PathError> {
    let written = file.write_all(data);
    written.map_err(|err| PathError::new("write", &path.to_string_lossy(), err))?;
    Ok(file)
}

#[methods]
impl Daemon {
    async fn run_agent_attachment(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: AgentAttachmentArgs,
    ) -> Result<Then, HandlerError> {
        let out = caller_destination("out", &args.out);
        let (out, _) = self.caller_path(&ctx, &caller, out).await?;
        let folder = dir(&out);
        let made = files::outside(move |fs| {
            let made = fs.create_temp(&folder, ".attn-attachment-");
            made.map_err(|err| PathError::new("open", &format!("{folder}/.attn-attachment-"), err))
        });
        let (file, path) = made.await?;
        let download = Download(path);
        let asked = AttachmentGetMessage {
            attachment_id: match args.quoted_attachment.is_empty() {
                true => args.attachment,
                false => args.quoted_attachment,
            },
            source_session_id: (!caller.session.is_empty()).then(|| SessionID::new(caller.session)),
            profile_id: (!caller.profile.is_empty()).then(|| ProfileRef::new(caller.profile)),
            ..AttachmentGetMessage::default()
        };
        let saved = self
            .save_attachment(&ctx, asked, file, &download.0, &out)
            .await;
        download.remove().await;
        saved?;
        let saved = [("path", &out[..])];
        Then::answer(&prompts::render_text(
            "session",
            "quick-capture-file-saved",
            &saved,
        ))
    }

    async fn save_attachment(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut asked: AttachmentGetMessage,
        mut file: File,
        held: &Path,
        out: &str,
    ) -> Result<(), HandlerError> {
        loop {
            let answer: AttachmentResult = self.call(ctx, asked.clone()).await?;
            let chunk = answer.download.ok_or("the home returned no file chunk")?;
            let data = decode_base64(&chunk.data_base64)?;
            let stuck = !chunk.eof && data.is_empty();
            if stuck || chunk.next_offset != asked.offset + data.len() as i64 {
                return Err("file download offset receipt disagrees with bytes".into());
            }
            let path = held.to_path_buf();
            file = files::outside(move |_| append(file, &path, &data)).await?;
            asked.offset = chunk.next_offset;
            if chunk.eof {
                break;
            }
        }
        let (held, link) = (held.to_path_buf(), out.to_string());
        files::outside(move |fs| {
            let named = held.to_string_lossy();
            let synced = file.sync_all();
            synced.map_err(|err| PathError::new("sync", &named, err).to_string())?;
            let closed = files::close(file);
            closed.map_err(|err| PathError::new("close", &named, err).to_string())?;
            let linked = fs.hard_link(&held, &link);
            linked.map_err(|err| format!("link {named} {link}: {}", os_error(&err)))
        })
        .await?;
        Ok(())
    }
}
