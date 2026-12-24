use std::io::{ErrorKind, Write};

use attn_protocol::{ChatPicture, SessionPlacePicture};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig, STANDARD};
use base64::{DecodeError, Engine};

use super::Chat;
use crate::Error;

/// Where the machine that runs a chat keeps the pictures the person sent to it, until the chat closes. They stay on that
/// machine when the home moves, as the chat does.
pub fn pictures_dir(data_root: &str, chat: &str) -> String {
    filepath::join(&[data_root, "chat-pictures", chat])
}

/// Go's decoder passes over line breaks, and does not mind bits that are left over.
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
);

impl Chat {
    pub fn picture_path(&self, id: &str) -> String {
        filepath::join(&[&pictures_dir(self.log_dir(), self.id()), id])
    }

    /// Writes the pictures of an input to files. A picture kept already stays as it is.
    pub async fn keep_pictures(
        &self,
        sent: Vec<SessionPlacePicture>,
    ) -> Result<Vec<ChatPicture>, Error> {
        let chat = self.clone();
        let keep = move |fs: &Fs| {
            let mut kept = Vec::with_capacity(sent.len());
            for picture in sent {
                keep_picture(fs, &chat.picture_path(&picture.id), &picture.data_base64)
                    .map_err(|err| format!("keep the picture {}: {err}", picture.id))?;
                kept.push(ChatPicture {
                    id: picture.id,
                    media_type: picture.media_type,
                    width: picture.width,
                    height: picture.height,
                });
            }
            Ok(kept)
        };
        files::run(keep).await
    }

    /// A kept picture's bytes in base64, as an agent takes them.
    pub async fn read_picture(&self, id: &str) -> Result<String, Error> {
        let path = self.picture_path(id);
        let read = files::run(move |fs| {
            let read = fs.read(&path);
            read.map_err(|err| PathError::new("open", &path, err))
        });
        Ok(STANDARD.encode(read.await?))
    }
}

fn keep_picture(fs: &Fs, path: &str, encoded: &str) -> Result<(), Error> {
    match fs.metadata(path) {
        Ok(_) => return Ok(()),
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(PathError::new("stat", path, err).into()),
    }
    let encoded = encoded.replace(['\r', '\n'], "");
    let data = LENIENT.decode(&encoded).map_err(|err| {
        let at = match err {
            DecodeError::InvalidByte(at, _) => at,
            _ => encoded.len(),
        };
        format!("illegal base64 data at input byte {at}")
    })?;
    let folder = filepath::dir(path);
    filepath::mkdir_all(fs, &folder, 0o700)?;
    let (mut file, unfinished) = fs
        .create_temp(&folder, ".unfinished-")
        .map_err(|err| PathError::new("open", &folder, err))?;
    let named = unfinished.to_string_lossy();
    let written = file.write_all(&data);
    drop(file);
    let kept = match written {
        Ok(()) => fs
            .rename(&unfinished, path)
            .map_err(|err| format!("rename {named} {path}: {}", os_error(&err)).into()),
        Err(err) => Err(PathError::new("write", &named, err).into()),
    };
    if kept.is_err() {
        let _ = fs.remove_file(&unfinished);
    }
    kept
}
