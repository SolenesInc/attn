use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::{
    AttachmentDiscardMessage, AttachmentOwner, AttachmentPutMessage, AttachmentResultMessage,
    DraftFile,
};
use base64::Engine;
use rune::{ClipboardContent, FileDialogOptions, Image, Tx};

use super::Stop;
use crate::State;
use crate::markdown::images::Pictures;
use crate::requests::Failure;

/// The bytes one upload request carries, as Quick Capture's do.
pub(crate) const CHUNK: u64 = 524_288;

/// The side of a pasted image's tile in the tray.
pub(crate) const TILE: (f32, f32) = (84.0, 58.0);

const PASTED: &str = "Pasted screenshot.png";

enum Source {
    Path(PathBuf),
    Png(Arc<[u8]>),
    Daemon,
}

#[derive(Clone, Debug, PartialEq)]
enum Upload {
    Running,
    Done,
    Failed(String),
}

pub(crate) struct File {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub picture: Option<Image>,
    pub stop: Stop,
    source: Source,
    upload: Upload,
}

impl File {
    pub(super) fn named_by_draft(id: &str, stop: Stop) -> File {
        File {
            id: id.to_owned(),
            name: "File".into(),
            size: 0,
            picture: None,
            stop,
            source: Source::Daemon,
            upload: Upload::Failed("it has not finished uploading".into()),
        }
    }

    pub(super) fn resume_from_path(&mut self, path: &Path) {
        self.name = file_name(path);
        self.size = path.metadata().map_or(0, |meta| meta.len());
        self.source = Source::Path(path.to_owned());
        self.upload = Upload::Running;
    }

    pub(super) fn resume_from_png(&mut self, png: Arc<[u8]>, pictures: &Pictures) {
        self.name = PASTED.into();
        self.size = png.len() as u64;
        self.picture = pictures.of_png(png.clone(), TILE.0.max(TILE.1));
        self.source = Source::Png(png);
        self.upload = Upload::Running;
    }

    /// Where a file still on its way is on this machine.
    pub(super) fn coming_from(&self) -> Option<&Path> {
        match &self.source {
            Source::Path(path) if self.uploading() => Some(path),
            _ => None,
        }
    }

    pub(super) fn coming_png(&self) -> Option<&[u8]> {
        match &self.source {
            Source::Png(png) if self.uploading() => Some(png),
            _ => None,
        }
    }

    /// Takes what the daemon says of this file. Answers whether that changed it.
    pub(super) fn arrived(&mut self, held: &[DraftFile]) -> bool {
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
        }
        named || ended
    }

    pub(crate) fn uploading(&self) -> bool {
        self.upload == Upload::Running
    }

    pub(crate) fn failed(&self) -> Option<&str> {
        match &self.upload {
            Upload::Failed(why) => Some(why),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Into {
    Field,
    Sheet,
}

pub(crate) fn paste(
    state: &mut State,
    ask: &str,
    to: &Stop,
    content: &ClipboardContent,
    into: Into,
) -> bool {
    if !content.files().is_empty() {
        let files = content.files().iter().map(|p| on_disk(p)).collect();
        add(state, ask, to, files);
        return true;
    }
    if into == Into::Field && !content.text().is_empty() {
        return false;
    }
    if let Some(image) = content.image() {
        let png: Arc<[u8]> = image.png().into();
        add(state, ask, to, vec![(PASTED.into(), Source::Png(png))]);
        return true;
    }
    false
}

pub(crate) fn dropped(state: &mut State, ask: &str, to: &Stop, paths: &[PathBuf]) {
    let files = paths.iter().map(|p| on_disk(p)).collect();
    add(state, ask, to, files);
}

pub(crate) fn pick(ask: &str, to: Stop, tx: &mut Tx) {
    let ask = ask.to_owned();
    let options = FileDialogOptions {
        title: "Attach a file to your answer".into(),
        ..FileDialogOptions::default()
    };
    tx.open_file(options, move |state: &mut State, chosen, _| match chosen {
        Ok(Some(path)) => add(state, &ask, &to, vec![on_disk(&path)]),
        Ok(None) => {}
        Err(why) => state.window.asks.error = Some((ask, format!("Cannot choose a file: {why}"))),
    });
}

fn on_disk(path: &Path) -> (String, Source) {
    (file_name(path), Source::Path(path.to_owned()))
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

fn add(state: &mut State, ask: &str, to: &Stop, files: Vec<(String, Source)>) {
    for (name, source) in files {
        let size = match &source {
            Source::Path(path) => match file_size(path, &name) {
                Ok(size) => size,
                Err(why) => {
                    state.window.asks.error = Some((ask.to_owned(), why));
                    continue;
                }
            },
            Source::Png(png) => png.len() as u64,
            Source::Daemon => continue,
        };
        let picture = match &source {
            Source::Png(png) => state.pictures.of_png(png.clone(), TILE.0.max(TILE.1)),
            Source::Path(_) | Source::Daemon => None,
        };
        state.draft(ask).files.push(File {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            size,
            picture,
            stop: to.clone(),
            source,
            upload: Upload::Running,
        });
    }
}

pub(crate) fn remove(state: &mut State, ask: &str, id: &str, tx: &mut Tx) {
    let Some(draft) = state.window.asks.drafts.get_mut(ask) else {
        return;
    };
    let Some(at) = draft.files.iter().position(|f| f.id == id) else {
        return;
    };
    let removed = draft.files.remove(at);
    let carried = draft.keeping.carries(&removed.id);
    if !removed.uploading() {
        discard(state, ask.to_owned(), removed.id, tx);
    } else if !carried {
        discard_upload(state, &removed.id, tx);
    }
    super::uploaded(state, ask, tx);
}

fn discard(state: &mut State, ask: String, id: String, tx: &mut Tx) {
    state.ask(
        |request_id| AttachmentDiscardMessage {
            request_id: Some(request_id),
            attachment_id: id,
            ..AttachmentDiscardMessage::new()
        },
        move |state, answer, _| {
            if let Err(why) = answer.outcome() {
                state.window.asks.error = Some((ask, format!("Cannot remove the file: {why}")));
            }
        },
        tx,
    );
}

pub(crate) fn discard_upload(state: &mut State, id: &str, tx: &mut Tx) {
    state.ask(
        |request_id| AttachmentDiscardMessage {
            request_id: Some(request_id),
            attachment_id: id.to_owned(),
            ..AttachmentDiscardMessage::new()
        },
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn read_png(png: Arc<[u8]>) -> ReadChunk {
    Box::new(move |_, offset| {
        let start = (offset as usize).min(png.len());
        let end = (start + CHUNK as usize).min(png.len());
        Ok(png[start..end].to_vec())
    })
}

pub(crate) type ReadChunk = Box<dyn Fn(&State, u64) -> Result<Vec<u8>, String>>;

pub(crate) type Ended = Box<dyn Fn(&mut State, Uploaded, &mut Tx)>;

pub(crate) struct Chunked {
    pub(crate) owner: AttachmentOwner,
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) size: u64,
    pub(crate) wanted: Box<dyn Fn(&State) -> bool>,
    pub(crate) read: ReadChunk,
    pub(crate) ended: Ended,
}

pub(crate) enum Uploaded {
    Done,
    Failed(Failure),
    Unwanted,
}

pub(crate) fn upload(state: &mut State, file: Rc<Chunked>, offset: u64, tx: &mut Tx) {
    if !(file.wanted)(state) {
        return (file.ended)(state, Uploaded::Unwanted, tx);
    }
    let bytes = match (file.read)(state, offset) {
        Ok(bytes) => bytes,
        Err(why) => {
            let refused = Uploaded::Failed(Failure::Refused(why));
            return (file.ended)(state, refused, tx);
        }
    };
    let message = AttachmentPutMessage {
        owner: file.owner.clone(),
        attachment_id: file.id.clone(),
        name: file.name.clone(),
        offset: offset as i64,
        data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        r#final: offset + CHUNK >= file.size,
        ..AttachmentPutMessage::new()
    };
    state.ask(
        |request_id| AttachmentPutMessage {
            request_id: Some(request_id),
            ..message
        },
        move |state, answer, tx| {
            if !(file.wanted)(state) {
                return (file.ended)(state, Uploaded::Unwanted, tx);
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
                .map(|upload| upload.next_offset.max(0) as u64);
            match next {
                Ok(next) if next < file.size => upload(state, file, next, tx),
                Ok(_) => (file.ended)(state, Uploaded::Done, tx),
                Err(why) => (file.ended)(state, Uploaded::Failed(why), tx),
            }
        },
        tx,
    );
}

pub(super) fn put(state: &mut State, ask: String, id: String, tx: &mut Tx) {
    let Some(file) = held(state, &ask, &id) else {
        return discard(state, ask, id, tx);
    };
    let (name, size) = (file.name.clone(), file.size);
    let (a, i) = (ask.clone(), id.clone());
    let wanted = Box::new(move |state: &State| held(state, &a, &i).is_some());
    let (a, i) = (ask.clone(), id.clone());
    let read =
        Box::new(
            move |state: &State, offset: u64| match held(state, &a, &i).map(|f| &f.source) {
                Some(Source::Path(path)) => read_chunk(path, offset),
                Some(Source::Png(png)) => {
                    let start = (offset as usize).min(png.len());
                    let end = (start + CHUNK as usize).min(png.len());
                    Ok(png[start..end].to_vec())
                }
                _ => Err("the daemon already holds it".to_owned()),
            },
        );
    let (a, i) = (ask.clone(), id.clone());
    let ended = Box::new(move |state: &mut State, how: Uploaded, tx: &mut Tx| {
        if let Some(draft) = state.window.asks.drafts.get_mut(&a) {
            draft.keeping.transfer_ended(&i);
        }
        match how {
            Uploaded::Done => {
                set(state, &a, &i, Upload::Done);
                super::uploaded(state, &a, tx);
            }
            Uploaded::Failed(Failure::Lost(_)) => {}
            Uploaded::Failed(Failure::Refused(why)) => failed(state, &a, &i, why, tx),
            Uploaded::Unwanted => discard(state, a.clone(), i.clone(), tx),
        }
    });
    let owner = AttachmentOwner {
        kind: "ask".into(),
        id: ask,
    };
    let chunked = Chunked {
        owner,
        id,
        name,
        size,
        wanted,
        read,
        ended,
    };
    upload(state, Rc::new(chunked), 0, tx);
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

fn held<'a>(state: &'a State, ask: &str, id: &str) -> Option<&'a File> {
    state
        .window
        .asks
        .drafts
        .get(ask)?
        .files
        .iter()
        .find(|f| f.id == id)
}

fn set(state: &mut State, ask: &str, id: &str, upload: Upload) {
    let draft = state.window.asks.drafts.get_mut(ask);
    if let Some(file) = draft.and_then(|d| d.files.iter_mut().find(|f| f.id == id)) {
        file.upload = upload;
    }
}

fn failed(state: &mut State, ask: &str, id: &str, why: String, tx: &mut Tx) {
    if let Some(file) = held(state, ask, id) {
        let said = format!("Cannot attach {}: {why}", file.name);
        state.window.asks.error = Some((ask.to_owned(), said));
    }
    set(state, ask, id, Upload::Failed(why));
    super::uploaded(state, ask, tx);
}
