//! The copies of the images that an ask shows. Once saved they never change, and they go with the ask.

use std::collections::HashSet;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use attn_asks::ask;
use attn_foundation::command::{CommandError, HandlerError, RefusalCode};
use attn_foundation::protocol::RefusedError;
use attn_protocol::ProfileErrorCode;
use attn_protocol::go_values::ASK_MAX_IMAGE_BYTES;
use attn_rt::files;
use attn_rt::files::{Fs, close};
use attn_rt::golang::decode_base64;
use attn_rt::golang::filepath::{ext, join, mkdir_all};
use attn_rt::golang::text::{PathError, to_lower};
use attn_store::{Ask, Kind};
use sha2::{Digest, Sha256};

use crate::prelude::*;
use attnd_base::asks::attachments::{failed, failed_between};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    f.step(
        Step::CopyImagesOfAsksOpenedBeforeImagesTravelled,
        |d, _| async move {
            d.copy_images_of_asks_opened_before_images_travelled().await;
            Ok(())
        },
    );
}

pub struct AskImage {
    path: String,
    data: Vec<u8>,
}

pub fn parse_ask_images(images: &[attn_protocol::AskImage]) -> Result<Vec<AskImage>, CommandError> {
    let mut parsed = Vec::with_capacity(images.len());
    for image in images {
        let data = decode_base64(&image.data_base64)
            .map_err(|err| CommandError::usage(format!("ask image {}: {err}", image.path)))?;
        parsed.push(AskImage {
            path: image.path.clone(),
            data,
        });
    }
    let total: usize = parsed.iter().map(|image| image.data.len()).sum();
    if total > ASK_MAX_IMAGE_BYTES as usize {
        return Err(CommandError::usage(format!(
            "an ask's images hold at most max_ask_image_bytes={} together; these {} images hold {total} bytes",
            ASK_MAX_IMAGE_BYTES,
            parsed.len()
        )));
    }
    Ok(parsed)
}

fn refused(text: String) -> CommandError {
    RefusedError::new(RefusalCode::InvalidInput.as_str(), text).into()
}

/// Go's errors.Join of what went wrong and what cleaning up after it met.
fn joined(err: &PathError, cleaning: Result<(), PathError>) -> HandlerError {
    match cleaning {
        Ok(()) => err.to_string().into(),
        Err(also) => format!("{err}\n{also}").into(),
    }
}

/// The folder with the images of one ask.
#[derive(Clone)]
pub struct ImagesFolder {
    ask: String,
    path: PathBuf,
}

impl ImagesFolder {
    fn name_of(image: &str) -> String {
        let digest = Sha256::digest(image);
        let hash: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        hash + &to_lower(ext(image))
    }

    fn file(&self, image: &str) -> PathBuf {
        self.path.join(ImagesFolder::name_of(image))
    }

    fn refuse_images_that_replace_saved_ones(
        &self,
        fs: &Fs,
        adding: &[AskImage],
    ) -> Result<(), CommandError> {
        for image in adding {
            let file = self.file(&image.path);
            match fs.read(&file) {
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(CommandError::internal(
                        "check ask images",
                        failed("open", &file)(err),
                    ));
                }
                Ok(saved) if saved == image.data => {}
                Ok(_) => {
                    return Err(refused(format!(
                        "{} already holds a different image at {}, and an ask's images never change once saved; save the new image under another name",
                        self.ask, image.path
                    )));
                }
            }
        }
        Ok(())
    }

    fn refuse_images_past_the_asks_limit(
        &self,
        fs: &Fs,
        adding: &[AskImage],
    ) -> Result<(), CommandError> {
        let replaced: HashSet<String> = (adding.iter())
            .map(|image| ImagesFolder::name_of(&image.path))
            .collect();
        let mut total: u64 = adding.iter().map(|image| image.data.len() as u64).sum();
        let kept = match fs.read_dir(&self.path) {
            Err(err) if err.kind() == ErrorKind::NotFound => Vec::new(),
            kept => kept.map_err(|err| {
                CommandError::internal("check ask images", failed("open", &self.path)(err))
            })?,
        };
        for entry in kept {
            let is_replaced = replaced.contains(&*entry.file_name().to_string_lossy());
            match entry.metadata() {
                Ok(info) if info.is_file() && !is_replaced => total += info.len(),
                _ => {}
            }
        }
        if total > ASK_MAX_IMAGE_BYTES as u64 {
            return Err(refused(format!(
                "an ask's images hold at most max_ask_image_bytes={} ({} MiB) together, its amendments' included; with these {} images {} would hold {total} bytes. Show fewer or smaller images",
                ASK_MAX_IMAGE_BYTES,
                ASK_MAX_IMAGE_BYTES >> 20,
                adding.len(),
                self.ask
            )));
        }
        Ok(())
    }

    fn write_all(&self, fs: &Fs, images: &[AskImage]) -> Result<(), HandlerError> {
        for image in images {
            if let Err(err) = self.write(fs, image) {
                return Err(match self.remove(fs) {
                    Ok(()) => err,
                    Err(also) => format!("{err}\n{also}").into(),
                });
            }
        }
        Ok(())
    }

    /// Answers the files that the ask did not hold before.
    fn add_all(&self, fs: &Fs, images: &[AskImage]) -> Result<Vec<PathBuf>, HandlerError> {
        let mut added = Vec::new();
        for image in images {
            let file = self.file(&image.path);
            let held = is_there(fs, &file);
            if let Err(err) = self.write(fs, image) {
                return Err(match self.remove_added(fs, &added) {
                    Ok(()) => err,
                    Err(also) => format!("{err}\n{also}").into(),
                });
            }
            if !held {
                added.push(file);
            }
        }
        Ok(added)
    }

    fn remove_added(&self, fs: &Fs, added: &[PathBuf]) -> Result<(), HandlerError> {
        let mut failures = Vec::new();
        for file in added {
            match fs.remove_file(file) {
                Err(err) if err.kind() != ErrorKind::NotFound => {
                    failures.push(failed("remove", file)(err).to_string());
                }
                _ => {}
            }
        }
        if fs.read_dir(&self.path).is_ok_and(|left| left.is_empty())
            && let Err(err) = fs.remove_dir(&self.path)
        {
            failures.push(failed("remove", &self.path)(err).to_string());
        }
        match failures.is_empty() {
            true => Ok(()),
            false => Err(failures.join("\n").into()),
        }
    }

    fn write(&self, fs: &Fs, image: &AskImage) -> Result<(), HandlerError> {
        mkdir_all(fs, &self.path.to_string_lossy(), 0o700)?;
        let (mut staged, path) = fs
            .create_temp(&self.path, ".staged-")
            .map_err(failed("open", &self.path.join(".staged-*")))?;
        let saved = self.file(&image.path);
        let written = staged
            .write_all(&image.data)
            .map_err(failed("write", &path));
        let closed = close(staged).map_err(failed("close", &path));
        let renamed = written.and(closed).and_then(|()| {
            fs.rename(&path, &saved)
                .map_err(failed_between("rename", &path, &saved))
        });
        renamed.map_err(|err| joined(&err, fs.remove_file(&path).map_err(failed("remove", &path))))
    }

    fn remove(&self, fs: &Fs) -> Result<(), PathError> {
        match fs.remove_dir_all(&self.path) {
            Err(err) if err.kind() != ErrorKind::NotFound => {
                Err(failed("unlinkat", &self.path)(err))
            }
            _ => Ok(()),
        }
    }
}

/// Whether the path is taken by something, also when it cannot be read.
fn is_there(fs: &Fs, path: &Path) -> bool {
    !matches!(fs.metadata(path), Err(err) if err.kind() == ErrorKind::NotFound)
}

#[methods]
impl Daemon {
    fn ask_images(&self, ask: &str) -> ImagesFolder {
        let asks = self.data_dir.join("asks");
        ImagesFolder {
            ask: ask.into(),
            path: join(&[&asks.to_string_lossy(), ask]).into(),
        }
    }

    pub(super) async fn write_ask_images(
        &self,
        ask: &str,
        images: Vec<AskImage>,
    ) -> Result<(), HandlerError> {
        let folder = self.ask_images(ask);
        files::run(move |fs| folder.write_all(fs, &images)).await
    }

    /// Adds the images of an amendment. The outer error refuses them, the inner one says that they were not saved.
    pub(super) async fn add_ask_images(
        &self,
        ask: &str,
        images: Vec<AskImage>,
    ) -> Result<Result<Vec<PathBuf>, HandlerError>, CommandError> {
        let folder = self.ask_images(ask);
        files::run(move |fs| {
            folder.refuse_images_that_replace_saved_ones(fs, &images)?;
            folder.refuse_images_past_the_asks_limit(fs, &images)?;
            Ok(folder.add_all(fs, &images))
        })
        .await
    }

    pub(super) async fn remove_added_ask_images(
        &self,
        ask: &str,
        added: Vec<PathBuf>,
    ) -> Result<(), HandlerError> {
        let folder = self.ask_images(ask);
        files::run(move |fs| folder.remove_added(fs, &added)).await
    }

    pub(super) async fn forget_ask_images(&self, asks: &[String]) {
        for ask in asks {
            let folder = self.ask_images(ask);
            if let Err(err) = files::run(move |fs| folder.remove(fs)).await {
                self.logf(&format!("asks: removing the images of {ask}: {err}"));
            }
        }
    }

    /// The ask, when the profile sees it.
    pub async fn ask_shown_to(&self, id: &str, profile: &str) -> Result<Ask, HandlerError> {
        let gone = || format!("ask {id} is gone");
        let stored = match self.store.for_profile(profile).get_ask(id).await {
            Err(err)
                if err.is(Kind::AskGone)
                    || err.is(Kind::Profile(ProfileErrorCode::CrossProfile)) =>
            {
                return Err(gone().into());
            }
            stored => stored?,
        };
        let shown = self.read_ask(stored).await?;
        match shown.shown_in(profile) {
            true => Ok(shown.stored),
            false => Err(gone().into()),
        }
    }

    /// The media type and the file of the copy that an ask holds of an image.
    pub async fn ask_image_copy(
        &self,
        ask: &str,
        image: &str,
    ) -> Result<(&'static str, PathBuf), HandlerError> {
        let media_type = ask::image_type(image)
            .ok_or_else(|| format!("{image} is not a supported image type"))?;
        let file = self.ask_images(ask).file(image);
        let looked = file.clone();
        match files::run(move |fs| fs.metadata(&looked).map(drop)).await {
            Err(err) if err.kind() == ErrorKind::NotFound => {
                Err(format!("ask {ask} holds no copy of {image}").into())
            }
            found => {
                found.map_err(failed("stat", &file))?;
                Ok((media_type, file))
            }
        }
    }

    async fn copy_images_of_asks_opened_before_images_travelled(&self) {
        let asks = match self.store.asks().await {
            Ok(asks) => asks,
            Err(err) => return self.logf(&format!("copy images of earlier asks: {err}")),
        };
        for stored in asks {
            let Ok(parts) = ask::read(&stored.markdown, UNIX_EPOCH) else {
                continue;
            };
            for image in ask::image_paths(&parts, &stored.base_dir) {
                let folder = self.ask_images(&stored.id);
                let copied = folder.file(&image);
                if files::run(move |fs| is_there(fs, &copied)).await {
                    continue;
                }
                let from = image.clone();
                let Ok(data) = files::outside(move |fs| fs.read(&from)).await else {
                    continue;
                };
                let copy = AskImage {
                    path: image.clone(),
                    data,
                };
                if let Err(err) = files::run(move |fs| folder.write(fs, &copy)).await {
                    self.logf(&format!("copy image {image} of ask {}: {err}", stored.id));
                }
            }
        }
    }
}
