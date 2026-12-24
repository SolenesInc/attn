use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::{
    AttachmentDiscardMessage, AttachmentOwner, AttachmentPutMessage, AttachmentResultMessage,
    DraftFile,
};
use base64::Engine;
use rune::{Image, Tx};

use crate::State;
use crate::draft_keeping::{Keeper, Kept};
use crate::draft_local::{LocalCopy, Place};
use crate::requests::Failure;

/// The bytes one upload request carries.
const CHUNK: u64 = 524_288;

/// The side of a pasted image's tile in a tray.
pub(crate) const TILE: (f32, f32) = (84.0, 58.0);

const PASTED: &str = "Pasted screenshot.png";

#[derive(Clone)]
pub(crate) enum Source {
    Path(PathBuf),
    Png(Arc<[u8]>),
    Daemon,
}

impl Source {
    fn read(&self, offset: u64) -> Result<Vec<u8>, String> {
        match self {
            Source::Path(path) => read_chunk(path, offset),
            Source::Png(png) => Ok(png_chunk(png, offset)),
            Source::Daemon => Err("this machine does not have it".to_owned()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Upload {
    Running,
    Done,
    Failed(String),
}

/// A file attached to something the user writes, which goes up while they write.
pub(crate) struct File {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) media_type: String,
    pub(crate) picture: Option<Image>,
    source: Source,
    upload: Upload,
}

impl File {
    pub(crate) fn on_disk(path: &Path) -> Result<File, String> {
        let name = file_name(path);
        let size = file_size(path, &name)?;
        Ok(File {
            id: uuid::Uuid::new_v4().to_string(),
            media_type: media_type(path, &name),
            name,
            size,
            picture: None,
            source: Source::Path(path.to_owned()),
            upload: Upload::Running,
        })
    }

    pub(crate) fn pasted(png: Arc<[u8]>, picture: Option<Image>) -> File {
        File {
            id: uuid::Uuid::new_v4().to_string(),
            name: PASTED.into(),
            size: png.len() as u64,
            media_type: "image/png".into(),
            picture,
            source: Source::Png(png),
            upload: Upload::Running,
        }
    }

    pub(crate) fn named_by_draft(id: &str) -> File {
        File {
            id: id.to_owned(),
            name: "File".into(),
            size: 0,
            media_type: String::new(),
            picture: None,
            source: Source::Daemon,
            upload: Upload::Failed("it has not finished uploading".into()),
        }
    }

    /// Goes on with what an earlier run of the app left of it on this machine.
    pub(crate) fn resume(
        &mut self,
        place: &Place,
        copy: &LocalCopy,
        picture: impl Fn(Arc<[u8]>) -> Option<Image>,
    ) {
        let id = std::mem::take(&mut self.id);
        if let Some(path) = copy.sources.get(&id) {
            *self = File {
                name: file_name(path),
                size: path.metadata().map_or(0, |meta| meta.len()),
                media_type: media_type(path, &file_name(path)),
                source: Source::Path(path.clone()),
                upload: Upload::Running,
                ..File::named_by_draft(&id)
            };
        } else if copy.uploading.contains(&id)
            && let Ok(png) = std::fs::read(place.bytes_at(&id))
        {
            let png: Arc<[u8]> = png.into();
            *self = File::pasted(png.clone(), picture(png));
        }
        self.id = id;
    }

    /// Takes what the daemon says of this file. Answers whether that changed it.
    fn arrived(&mut self, held: &[DraftFile]) -> bool {
        let Some(held) = held.iter().find(|file| file.attachment.id == self.id) else {
            return false;
        };
        let named = matches!(self.source, Source::Daemon) && self.name != held.attachment.name;
        if named {
            self.name.clone_from(&held.attachment.name);
            self.size = held.attachment.bytes.max(0) as u64;
        }
        let ended = held.ready && self.upload != Upload::Done;
        if ended {
            self.upload = Upload::Done;
            self.media_type.clone_from(&held.attachment.media_type);
        }
        named || ended
    }

    /// Sends a file that failed once more, when this machine still has it.
    pub(crate) fn try_again(&mut self) {
        if self.failed().is_some() && !matches!(self.source, Source::Daemon) {
            self.upload = Upload::Running;
        }
    }

    pub(crate) fn source(&self) -> &Source {
        &self.source
    }

    pub(crate) fn image(&self) -> bool {
        self.media_type.starts_with("image/")
    }

    pub(crate) fn uploading(&self) -> bool {
        self.upload == Upload::Running
    }

    /// Whether this machine has it and the daemon does not, also after the daemon refused it.
    pub(crate) fn only_here(&self) -> bool {
        self.upload != Upload::Done && !matches!(self.source, Source::Daemon)
    }

    pub(crate) fn failed(&self) -> Option<&str> {
        match &self.upload {
            Upload::Failed(why) => Some(why),
            _ => None,
        }
    }
}

/// A draft with files, which go up while it is written.
pub(crate) trait Attaching: Kept {
    fn files(&self) -> impl Iterator<Item = &File>;

    fn files_mut(&mut self) -> impl Iterator<Item = &mut File>;

    fn owner(&self, id: &str) -> AttachmentOwner;

    /// Hears that a file is no longer on its way.
    fn settled(keeper: &mut Self::Keeper, id: &str, tx: &mut Tx);

    /// Says what went wrong with a file.
    fn say(keeper: &mut Self::Keeper, id: &str, said: String);
}

/// What the files of a draft came to since it was last followed.
#[derive(Default)]
pub(crate) struct Moved {
    pub(crate) arrived: bool,
    coming: Vec<String>,
}

/// Follows the files of a draft whose daemon is there. `held` is what it has of them.
pub(crate) fn follow_files<K: Attaching>(kept: &mut K, held: &[DraftFile]) -> Moved {
    let mut moved = Moved::default();
    for file in kept.files_mut() {
        moved.arrived |= file.arrived(held);
        if file.uploading() {
            moved.coming.push(file.id.clone());
        }
    }
    moved.coming.retain(|id| kept.keeping_mut().carry(id));
    moved
}

/// Sends up what [`follow_files`] found on its way.
pub(crate) fn carry_on<K: Attaching>(keeper: &mut K::Keeper, id: &str, moved: Moved, tx: &mut Tx) {
    for file in moved.coming {
        put::<K>(keeper, id, &file, tx);
    }
    if moved.arrived {
        K::settled(keeper, id, tx);
    }
}

/// A copy of a draft that names what is still to go up.
pub(crate) fn copy_with_files<K: Attaching>(kept: &K, copy: LocalCopy) -> LocalCopy {
    let mut copy = copy;
    for file in kept.files().filter(|file| file.only_here()) {
        match &file.source {
            Source::Path(path) => _ = copy.sources.insert(file.id.clone(), path.clone()),
            Source::Png(_) => _ = copy.uploading.insert(file.id.clone()),
            Source::Daemon => {}
        }
    }
    copy
}

pub(crate) fn pasted<K: Attaching>(kept: &K) -> Vec<(&str, &[u8])> {
    (kept.files().filter(|file| file.only_here()))
        .filter_map(|file| match &file.source {
            Source::Png(png) => Some((file.id.as_str(), &**png)),
            Source::Path(_) | Source::Daemon => None,
        })
        .collect()
}

/// Lets go of a file the user took off a draft. One on its way goes when its upload ends.
pub(crate) fn let_go<K: Attaching>(keeper: &mut K::Keeper, id: &str, removed: &File, tx: &mut Tx) {
    let carried = K::find(keeper, id).is_some_and(|kept| kept.keeping().carries(&removed.id));
    if !carried {
        discard::<K>(keeper, id, &removed.id, tx);
    }
}

fn discard<K: Attaching>(keeper: &mut K::Keeper, id: &str, file: &str, tx: &mut Tx) {
    let id = id.to_owned();
    keeper.ask(
        |request_id| discarding(request_id, file),
        move |keeper, answer, _| {
            if let Err(Failure::Refused(why)) = answer.settled() {
                K::say(keeper, &id, format!("Cannot remove the file: {why}"));
            }
        },
        tx,
    );
}

fn discarding(request_id: String, id: &str) -> AttachmentDiscardMessage {
    AttachmentDiscardMessage {
        request_id: Some(request_id),
        attachment_id: id.to_owned(),
        ..AttachmentDiscardMessage::new()
    }
}

pub(crate) fn discard_upload(state: &mut State, id: &str, tx: &mut Tx) {
    state.ask(|request_id| discarding(request_id, id), |_, _, _| {}, tx);
}

fn file_mut<'a, K: Attaching>(
    keeper: &'a mut K::Keeper,
    id: &str,
    file: &str,
) -> Option<&'a mut File> {
    (K::find(keeper, id)?.files_mut()).find(|held| held.id == file)
}

fn put<K: Attaching>(keeper: &mut K::Keeper, id: &str, file: &str, tx: &mut Tx) {
    let Some(kept) = K::find(keeper, id) else {
        return;
    };
    let owner = kept.owner(id);
    let Some(held) = kept.files().find(|held| held.id == file) else {
        return;
    };
    let source = held.source.clone();
    let (at, wanted) = (id.to_owned(), file.to_owned());
    let (from, sent) = (at.clone(), wanted.clone());
    let chunked = Chunked {
        owner,
        id: held.id.clone(),
        name: held.name.clone(),
        size: held.size,
        wanted: Box::new(move |keeper| file_mut::<K>(keeper, &at, &wanted).is_some()),
        read: Box::new(move |offset| source.read(offset)),
        ended: Box::new(move |keeper, how, tx| ended::<K>(keeper, (&from, &sent), how, tx)),
    };
    upload(keeper, Rc::new(chunked), 0, tx);
}

fn ended<K: Attaching>(
    keeper: &mut K::Keeper,
    (id, file): (&str, &str),
    how: Uploaded,
    tx: &mut Tx,
) {
    if let Some(kept) = K::find(keeper, id) {
        kept.keeping_mut().transfer_ended(file);
    }
    let upload = match how {
        Uploaded::Failed(Failure::Lost(_)) => return,
        Uploaded::Unwanted => return discard::<K>(keeper, id, file, tx),
        Uploaded::Done => Upload::Done,
        Uploaded::Failed(Failure::Refused(why)) => Upload::Failed(why),
    };
    let Some(held) = file_mut::<K>(keeper, id, file) else {
        return;
    };
    held.upload = upload;
    if let Some(why) = held.failed() {
        let said = format!("Cannot attach {}: {why}", held.name);
        K::say(keeper, id, said);
    }
    K::settled(keeper, id, tx);
}

pub(crate) type ReadChunk = Box<dyn Fn(u64) -> Result<Vec<u8>, String>>;

pub(crate) type Ended<S> = Box<dyn Fn(&mut S, Uploaded, &mut Tx)>;

pub(crate) struct Chunked<S = State> {
    pub(crate) owner: AttachmentOwner,
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) wanted: Box<dyn Fn(&mut S) -> bool>,
    pub(crate) read: ReadChunk,
    pub(crate) ended: Ended<S>,
}

pub(crate) enum Uploaded {
    Done,
    Failed(Failure),
    Unwanted,
}

pub(crate) fn upload<S: Keeper>(keeper: &mut S, file: Rc<Chunked<S>>, offset: u64, tx: &mut Tx) {
    if !(file.wanted)(keeper) {
        return (file.ended)(keeper, Uploaded::Unwanted, tx);
    }
    let bytes = match (file.read)(offset) {
        Ok(bytes) => bytes,
        Err(why) => {
            let refused = Uploaded::Failed(Failure::Refused(why));
            return (file.ended)(keeper, refused, tx);
        }
    };
    let last = offset + CHUNK >= file.size;
    let message = AttachmentPutMessage {
        owner: file.owner.clone(),
        attachment_id: file.id.clone(),
        name: file.name.clone(),
        offset: offset as i64,
        data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        r#final: last,
        ..AttachmentPutMessage::new()
    };
    keeper.ask(
        |request_id| AttachmentPutMessage {
            request_id: Some(request_id),
            ..message
        },
        move |keeper, answer, tx| {
            if !(file.wanted)(keeper) {
                return (file.ended)(keeper, Uploaded::Unwanted, tx);
            }
            let next = answer
                .settled()
                .and_then(|reply| {
                    reply
                        .parse::<AttachmentResultMessage>()
                        .and_then(|m| m.result)
                        .and_then(|r| r.upload)
                        .ok_or_else(|| Failure::Refused("the daemon sent no upload receipt".into()))
                })
                .map(|held| {
                    let whole = last || held.attachment.is_some();
                    (held.next_offset.max(0) as u64, whole)
                });
            match next {
                Ok((next, whole)) if next < file.size || !whole => upload(keeper, file, next, tx),
                Ok(_) => (file.ended)(keeper, Uploaded::Done, tx),
                Err(why) => (file.ended)(keeper, Uploaded::Failed(why), tx),
            }
        },
        tx,
    );
}

pub(crate) fn read_png(png: Arc<[u8]>) -> ReadChunk {
    Box::new(move |offset| Ok(png_chunk(&png, offset)))
}

fn png_chunk(png: &[u8], offset: u64) -> Vec<u8> {
    let start = (offset as usize).min(png.len());
    let end = (start + CHUNK as usize).min(png.len());
    png[start..end].to_vec()
}

pub(crate) fn read_chunk(path: &Path, offset: u64) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let io = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::File::open(path).map_err(io)?;
    file.seek(SeekFrom::Start(offset)).map_err(io)?;
    let mut bytes = Vec::new();
    file.take(CHUNK).read_to_end(&mut bytes).map_err(io)?;
    Ok(bytes)
}

pub(crate) fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || "Dropped file".to_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

pub(crate) fn file_size(path: &Path, name: &str) -> Result<u64, String> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_file() => Ok(meta.len()),
        Ok(_) => Err(format!("Cannot attach {name}: it is a folder")),
        Err(why) => Err(format!("Cannot attach {name}: {why}")),
    }
}

fn media_type(path: &Path, name: &str) -> String {
    use std::io::Read;
    let mut head = [0u8; 12];
    let read = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    let head = &head[..read];
    let by_bytes = if head.starts_with(b"\x89PNG") {
        Some("image/png")
    } else if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF8") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else if head.starts_with(b"%PDF") {
        Some("application/pdf")
    } else {
        None
    };
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    let by_name = match extension.as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("pdf") => "application/pdf",
        Some("txt" | "md") => "text/plain",
        _ => "application/octet-stream",
    };
    by_bytes.unwrap_or(by_name).to_owned()
}
