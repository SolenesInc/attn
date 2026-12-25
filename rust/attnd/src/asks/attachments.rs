use std::fs::{FileTimes, OpenOptions};
use std::io::{ErrorKind, Read};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use attn_foundation::command::HandlerError;
use attn_foundation::{crashpoint, setting};
use attn_garden::profiles::Code;
use attn_harness::harness::NoChat;
use attn_modules::modules::pasted_picture;
use attn_protocol::{
    Attachment, AttachmentDiscardMessage, AttachmentGetMessage, AttachmentGetResult,
    AttachmentOwner, AttachmentPutMessage, AttachmentPutResult, ChatPicture, Session,
    SessionPlacePicture,
};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{ext, mkdir_all};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{decode_base64, mime, png, quote};
use attn_rt::pausepoint;
use attn_store::{
    ATTACHMENT_COMMITTED, ATTACHMENT_DISCARDED, ATTACHMENT_READY, ATTACHMENT_STAGED, Kind,
    StoreError, StoredAttachment,
};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use uuid::Uuid;

use super::ASK_GONE;
use crate::daemon::{Daemon, Features, Step};
use crate::pausepoints;
use crate::phones::{PHONE_PICTURE_SUFFIX, phone_picture};

pub const OF_ASK: &str = "ask";
pub const OF_ASK_RUN: &str = "ask_run";
pub const OF_CHAT: &str = "chat";
pub const OF_MODULE: &str = "module";
pub const OF_QUICK_CAPTURE: &str = "quick_capture";
pub const OF_TERMINAL: &str = "terminal";

/// How long a picture pasted into a module's field stays in its files folder.
const PASTED_KEPT: Duration = Duration::from_hours(24);

const CHUNK_BYTES: i64 = 32 * 1024;

pub fn register(f: &mut Features) {
    f.step(Step::RecoverAttachments, |d, _| async move {
        if let Err(err) = d.recover_attachments().await {
            d.logf(&format!("attachment recovery incomplete: {err}"));
        }
        Ok(())
    });
}

pub fn require_canonical_uuid(id: &str) -> Result<(), HandlerError> {
    match Uuid::try_parse(id) {
        Ok(parsed) if parsed.to_string() == id => Ok(()),
        _ => Err(format!(
            "quick capture and attachment IDs must be canonical UUIDs: {}",
            quote(id)
        )
        .into()),
    }
}

/// Where the bytes of an attachment are while they arrive, and once they are all here.
#[derive(Clone)]
pub struct Places {
    stage: PathBuf,
    pub file: PathBuf,
}

fn is_same(one: &AttachmentOwner, other: &AttachmentOwner) -> bool {
    one.kind == other.kind && one.id == other.id
}

/// Whether `owner` may name the attachment. A profile writes one quick capture at a time, and what is written can become
/// another capture, so a file belongs to whichever capture names it until one is sent with it.
pub fn uploaded_for(held: &StoredAttachment, owner: &AttachmentOwner) -> bool {
    is_same(&held.owner, owner)
        || held.state != ATTACHMENT_COMMITTED
            && held.owner.kind == OF_QUICK_CAPTURE
            && owner.kind == held.owner.kind
}

fn is_cross_profile(err: &StoreError) -> bool {
    err.is(Kind::Profile(Code::CrossProfile))
}

pub fn failed(op: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> PathError {
    let path = path.to_string_lossy().into_owned();
    move |err| PathError::new(op, &path, err)
}

/// For a step that takes two paths. Go's error names both.
pub fn failed_between(
    op: &'static str,
    from: &Path,
    to: &Path,
) -> impl FnOnce(std::io::Error) -> PathError {
    let paths = format!("{} {}", from.display(), to.display());
    move |err| PathError::new(op, &paths, err)
}

fn is_missing(err: &PathError) -> bool {
    err.err.kind() == ErrorKind::NotFound
}

fn folder(path: &Path) -> &Path {
    path.parent().unwrap_or(path)
}

fn sync_dir(fs: &Fs, path: &Path) -> Result<(), PathError> {
    let dir = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(failed("open", path))?;
    dir.sync_all().map_err(failed("sync", path))
}

fn sync_parents(fs: &Fs, path: &Path, root: &Path) -> Result<(), PathError> {
    for folder in path.ancestors() {
        sync_dir(fs, folder)?;
        if folder == root {
            break;
        }
    }
    Ok(())
}

fn make_folder_of(fs: &Fs, path: &Path) -> Result<(), PathError> {
    mkdir_all(fs, &folder(path).to_string_lossy(), 0o700)
}

/// The type and the size of a file.
fn attachment_file(fs: &Fs, path: &Path, name: &str) -> Result<(String, i64), PathError> {
    let file = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(failed("open", path))?;
    let size = file.metadata().map_err(failed("stat", path))?.len();
    let mut head = [0; mime::SNIFF_LEN];
    let read = file.read_at(&mut head, 0).map_err(failed("read", path))?;
    let mut media = mime::detect(&head[..read]);
    if media == "application/octet-stream" {
        let named = mime::by_extension(fs, ext(name));
        if !named.is_empty() {
            media = named;
        }
    }
    Ok((media.into(), size as i64))
}

/// The bytes that a client sends for an attachment, and where they belong.
struct Chunk {
    id: String,
    offset: i64,
    data: Vec<u8>,
}

/// Writes what the file does not hold yet and answers with its size. A file that is all here takes nothing more.
fn write_chunk(fs: &Fs, path: &Path, all_here: bool, chunk: &Chunk) -> Result<i64, HandlerError> {
    make_folder_of(fs, path)?;
    let mut how = OpenOptions::new();
    how.read(true).mode(0o600);
    if !all_here {
        how.write(true).create(true);
    }
    let file = fs.open(&how, path).map_err(failed("open", path))?;
    let size = file.metadata().map_err(failed("stat", path))?.len();
    let offset = chunk.offset as u64;
    if offset > size {
        return Err(format!("next_offset={size}, asked for {offset}").into());
    }
    let held = (size - offset).min(chunk.data.len() as u64) as usize;
    let (replayed, coming) = chunk.data.split_at(held);
    let mut prior = vec![0; held];
    file.read_exact_at(&mut prior, offset)
        .map_err(failed("read", path))?;
    if replayed != prior || all_here && !coming.is_empty() {
        let Chunk { id, offset, .. } = chunk;
        return Err(format!("attachment {id} conflicting bytes at offset {offset}").into());
    }
    file.write_all_at(coming, size)
        .map_err(failed("write", path))?;
    Ok(size as i64 + coming.len() as i64)
}

/// Moves a file whose bytes are all here to its place, and answers with its type and size.
fn install(
    fs: &Fs,
    places: &Places,
    name: &str,
    data_root: &Path,
    dated: Option<SystemTime>,
) -> Result<(String, i64), PathError> {
    let Places { stage, file } = places;
    let staged = fs
        .open(OpenOptions::new().read(true).write(true), stage)
        .map_err(failed("open", stage))?;
    staged.sync_all().map_err(failed("sync", stage))?;
    sync_parents(fs, folder(stage), data_root)?;
    let found = attachment_file(fs, stage, name)?;
    make_folder_of(fs, file)?;
    fs.rename(stage, file)
        .map_err(failed_between("rename", stage, file))?;
    if let Some(at) = dated {
        let times = FileTimes::new().set_accessed(at).set_modified(at);
        staged.set_times(times).map_err(failed("chtimes", file))?;
    }
    sync_dir(fs, folder(file))?;
    sync_dir(fs, folder(stage))?;
    Ok(found)
}

fn remove_files(fs: &Fs, places: &Places) -> Result<(), PathError> {
    let mut picture = places.file.clone().into_os_string();
    picture.push(PHONE_PICTURE_SUFFIX);
    for path in [&places.stage, &places.file, &picture.into()] {
        match fs.remove_file(path) {
            Err(err) if err.kind() != ErrorKind::NotFound => {
                return Err(failed("remove", path)(err));
            }
            _ => {}
        }
    }
    Ok(())
}

fn return_file(fs: &Fs, from: &Path, to: &Path) -> Result<(), PathError> {
    match fs.symlink_metadata(from) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        found => found.map_err(failed("lstat", from))?,
    };
    make_folder_of(fs, to)?;
    fs.rename(from, to)
        .map_err(failed_between("rename", from, to))?;
    sync_dir(fs, folder(to))?;
    sync_dir(fs, folder(from))
}

/// The paste of an owner is as old as its file, whose time is the home's clock when it landed.
fn pasted_after(fs: &Fs, places: &Places, oldest: SystemTime) -> Result<bool, PathError> {
    let changed = |path: &Path| {
        let found = fs.metadata(path).and_then(|found| found.modified());
        found.map_err(failed("stat", path))
    };
    let landed = match changed(&places.file) {
        Err(err) if is_missing(&err) => changed(&places.stage),
        landed => landed,
    };
    match landed {
        Ok(at) => Ok(at > oldest),
        Err(err) if is_missing(&err) => Ok(false),
        Err(err) => Err(err),
    }
}

impl Daemon {
    pub fn attachment_places(&self, held: &StoredAttachment) -> Places {
        let (profile, owner, id) = (&held.profile_id, &held.owner, &held.attachment.id);
        match &owner.kind[..] {
            OF_QUICK_CAPTURE => {
                let root = self.data_root.join("quick-captures").join(profile);
                Places {
                    stage: root
                        .join(".staging")
                        .join(&owner.id)
                        .join(format!("{id}.part")),
                    file: root.join(&owner.id).join(id),
                }
            }
            OF_MODULE => Places {
                file: (self.module_files_folder(profile, &owner.id)).join(pasted_picture(id)),
                ..self.stored_attachment_places(profile, id)
            },
            _ => self.stored_attachment_places(profile, id),
        }
    }

    fn stored_attachment_places(&self, profile: &str, id: &str) -> Places {
        let root = self.data_root.join("attachments").join(profile);
        Places {
            stage: root.join(".staging").join(format!("{id}.part")),
            file: root.join(id),
        }
    }

    async fn remove_attachment_files(&self, held: &StoredAttachment) -> Result<(), PathError> {
        let places = self.attachment_places(held);
        files::run(move |fs| remove_files(fs, &places)).await
    }

    /// Removes the pictures pasted into a module that are older than `PASTED_KEPT`, and their rows, as its next one arrives.
    async fn forget_old_pastes(
        &self,
        profile: &str,
        owner: &AttachmentOwner,
        arriving: &str,
    ) -> Result<(), HandlerError> {
        let oldest = self.clock.now() - PASTED_KEPT;
        let store = self.store.for_profile(profile);
        for held in store.attachments_owned_by(owner).await? {
            if held.attachment.id == arriving {
                continue;
            }
            let places = self.attachment_places(&held);
            if files::run(move |fs| pasted_after(fs, &places, oldest)).await? {
                continue;
            }
            self.remove_attachment_files(&held).await?;
            self.store.forget_attachment(&held.attachment.id).await?;
        }
        Ok(())
    }

    /// Removes every picture pasted for the owner, and their rows.
    pub async fn forget_pastes(
        &self,
        profile: &str,
        owner: &AttachmentOwner,
    ) -> Result<(), HandlerError> {
        let _held = self.asks.attachments.lock().await;
        let store = self.store.for_profile(profile);
        for held in store.attachments_owned_by(owner).await? {
            self.remove_attachment_files(&held).await?;
            self.store.forget_attachment(&held.attachment.id).await?;
        }
        Ok(())
    }

    pub async fn forget_session_pictures(&self, closed: &Session) {
        let owner = AttachmentOwner {
            kind: if is_chat(closed) {
                OF_CHAT
            } else {
                OF_TERMINAL
            }
            .into(),
            id: closed.id.to_string(),
        };
        if let Err(err) = self.forget_pastes(&closed.profile_id, &owner).await {
            self.logf(&format!(
                "attachments: removing the pictures pasted into the closed session {}: {err}",
                closed.id
            ));
        }
    }

    async fn check_attachment_owner(
        &self,
        profile: &str,
        owner: &AttachmentOwner,
    ) -> Result<(), HandlerError> {
        let store = self.store.for_profile(profile);
        let id = &owner.id;
        match &owner.kind[..] {
            OF_QUICK_CAPTURE => {
                require_canonical_uuid(id)?;
                match store.quick_capture(id).await {
                    Ok(_) => Err(format!("quick capture {id} is already saved").into()),
                    Err(_) => Ok(()),
                }
            }
            OF_ASK | OF_ASK_RUN => {
                let ask = match store.get_open_ask(id).await {
                    Err(err) if err.is(Kind::AskNotOpen) || is_cross_profile(&err) => {
                        return Err(ASK_GONE.into());
                    }
                    ask => self.read_ask(ask?).await?,
                };
                match ask.shown_in(profile) {
                    true => Ok(()),
                    false => Err(ASK_GONE.into()),
                }
            }
            OF_MODULE => {
                if !setting::parse_bool(&self.setting(&setting::MODULES_ENABLED)) {
                    return Err(format!(
                        "a picture pasted into a module needs the setting {} on",
                        setting::MODULES_ENABLED.key
                    )
                    .into());
                }
                self.require_running_module(profile, id).await
            }
            OF_CHAT => match store.session(id).await {
                Some(session) if is_chat(&session) => Ok(()),
                _ => Err(NoChat(id.as_str().into()).into()),
            },
            OF_TERMINAL => match store.session(id).await {
                Some(session) if !is_chat(&session) => Ok(()),
                _ => Err(format!("no terminal of session {id} takes a picture").into()),
            },
            kind => Err(format!("unknown attachment owner kind {}", quote(kind)).into()),
        }
    }

    pub async fn attachment_put(
        &self,
        profile: &str,
        m: AttachmentPutMessage,
    ) -> Result<AttachmentPutResult, HandlerError> {
        let id = m.attachment_id;
        require_canonical_uuid(&id)?;
        if m.offset < 0 {
            return Err(format!("offset must be nonnegative, asked for {}", m.offset).into());
        }
        let data =
            decode_base64(&m.data_base64).map_err(|err| format!("invalid file base64: {err}"))?;
        let _held = self.asks.attachments.lock().await;
        let store = self.store.for_profile(profile);
        let stored = store.attachment(&id).await?;
        pausepoint::at(pausepoints::ATTACHMENT_ROW_READ).await;
        let mut held = match stored {
            Some(held) => held,
            None if m.offset != 0 => {
                return Err(format!("next_offset=0, asked for {}", m.offset).into());
            }
            None => {
                self.stage_attachment(profile, &m.owner, &id, &m.name)
                    .await?
            }
        };
        if held.profile_id != profile || !uploaded_for(&held, &m.owner) {
            return Err(format!("attachment {id} belongs to another owner").into());
        }
        if held.attachment.name != m.name {
            return Err(format!("attachment {id} already has a different name").into());
        }
        if held.state == ATTACHMENT_DISCARDED {
            return Err(
                format!("attachment {id} was discarded; upload with a new identity").into(),
            );
        }
        let places = self.attachment_places(&held);
        if held.state == ATTACHMENT_STAGED {
            self.finish_cut_install(&mut held, &places).await?;
        }
        let all_here = held.state != ATTACHMENT_STAGED;
        let sent = data.len() as i64;
        let path = match all_here {
            true => places.file.clone(),
            false => places.stage.clone(),
        };
        let chunk = Chunk {
            id,
            offset: m.offset,
            data,
        };
        let size = files::run(move |fs| write_chunk(fs, &path, all_here, &chunk)).await?;
        if all_here {
            return Ok(AttachmentPutResult {
                next_offset: size,
                attachment: Some(held.attachment),
            });
        }
        held.attachment.bytes = size;
        self.save_uploaded_attachment(&held).await?;
        if !m.r#final {
            return Ok(AttachmentPutResult {
                next_offset: size,
                attachment: None,
            });
        }
        let end = m.offset + sent;
        if end != size {
            return Err(format!("final chunk ends at {end}, next_offset={size}").into());
        }
        let dated = (held.owner.kind == OF_MODULE).then(|| self.clock.now());
        let (root, name) = (self.data_root.clone(), m.name);
        let installed = files::run(move |fs| install(fs, &places, &name, &root, dated)).await;
        (held.attachment.media_type, held.attachment.bytes) = installed?;
        crashpoint::at("quick-capture-attachment-installed").await;
        held.state = ATTACHMENT_READY.into();
        self.save_uploaded_attachment(&held).await?;
        Ok(AttachmentPutResult {
            next_offset: held.attachment.bytes,
            attachment: Some(held.attachment),
        })
    }

    async fn stage_attachment(
        &self,
        profile: &str,
        owner: &AttachmentOwner,
        id: &str,
        name: &str,
    ) -> Result<StoredAttachment, HandlerError> {
        self.check_attachment_owner(profile, owner).await?;
        pausepoint::at(pausepoints::ATTACHMENT_OWNER_CHECKED).await;
        let staged = StoredAttachment {
            profile_id: profile.into(),
            owner: owner.clone(),
            attachment: Attachment {
                id: id.into(),
                name: name.into(),
                ..Attachment::default()
            },
            state: ATTACHMENT_STAGED.into(),
        };
        self.save_uploaded_attachment(&staged).await?;
        if owner.kind == OF_MODULE
            && let Err(err) = self.forget_old_pastes(profile, owner, id).await
        {
            self.logf(&format!(
                "attachments: removing old pictures pasted into module {}: {err}",
                owner.id
            ));
        }
        Ok(staged)
    }

    /// Records an attachment whose file the daemon put in place before it was stopped.
    async fn finish_cut_install(
        &self,
        held: &mut StoredAttachment,
        places: &Places,
    ) -> Result<(), HandlerError> {
        let (file, name) = (places.file.clone(), held.attachment.name.clone());
        let bytes = held.attachment.bytes;
        let found = files::run(move |fs| -> Result<Option<String>, HandlerError> {
            match fs.metadata(&file) {
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
                found => found.map_err(failed("stat", &file))?,
            };
            let (media, size) = attachment_file(fs, &file, &name)?;
            if size != bytes {
                return Err("finalized attachment byte receipt mismatch".into());
            }
            sync_dir(fs, folder(&file))?;
            Ok(Some(media))
        });
        if let Some(media) = found.await? {
            held.attachment.media_type = media;
            held.state = ATTACHMENT_READY.into();
            self.save_uploaded_attachment(held).await?;
        }
        Ok(())
    }

    /// Gives the files that a capture is sent with to it. Whoever calls it holds the attachments.
    pub(super) async fn give_files_to_capture(
        &self,
        profile: &str,
        capture: &str,
        ids: &[String],
    ) -> Result<(), HandlerError> {
        let owner = AttachmentOwner {
            kind: OF_QUICK_CAPTURE.into(),
            id: capture.into(),
        };
        let store = self.store.for_profile(profile);
        for id in ids {
            let Some(held) = store.attachment(id).await? else {
                continue;
            };
            if held.state != ATTACHMENT_READY
                || is_same(&held.owner, &owner)
                || !uploaded_for(&held, &owner)
            {
                continue;
            }
            let from = self.attachment_places(&held).file;
            let given = StoredAttachment {
                owner: owner.clone(),
                ..held
            };
            let to = self.attachment_places(&given).file;
            let linked = from.clone();
            files::run(move |fs| {
                make_folder_of(fs, &to)?;
                match fs.hard_link(&linked, &to) {
                    Err(err) if err.kind() != ErrorKind::AlreadyExists => {
                        Err(failed_between("link", &linked, &to)(err))
                    }
                    _ => sync_dir(fs, folder(&to)),
                }
            })
            .await?;
            store.give_attachment(id, &owner).await?;
            let removed =
                files::run(move |fs| fs.remove_file(&from).map_err(failed("remove", &from)));
            if let Err(err) = removed.await {
                self.logf(&format!("attachments: {id} now belongs to quick capture {capture}, and its earlier name stays: {err}"));
            }
        }
        Ok(())
    }

    async fn save_uploaded_attachment(&self, held: &StoredAttachment) -> Result<(), HandlerError> {
        let store = self.store.for_profile(&held.profile_id);
        match store.save_attachment(held.clone()).await {
            Err(err) if err.is(Kind::AttachmentNotSaved) => {
                if let Err(err) = self.remove_attachment_files(held).await {
                    self.logf(&format!(
                        "attachments: removing the bytes of the refused upload {}: {err}",
                        held.attachment.id
                    ));
                }
                Err(ASK_GONE.into())
            }
            saved => Ok(saved?),
        }
    }

    pub async fn finalized_attachment(
        &self,
        profile: &str,
        id: &str,
    ) -> Result<StoredAttachment, HandlerError> {
        let found = match self.store.for_profile(profile).attachment(id).await {
            Err(err) if is_cross_profile(&err) => None,
            found => found?,
        };
        found
            .filter(|held| [ATTACHMENT_READY, ATTACHMENT_COMMITTED].contains(&&held.state[..]))
            .ok_or_else(|| format!("attachment {id} is not finalized").into())
    }

    pub async fn attachment_download(
        &self,
        profile: &str,
        m: AttachmentGetMessage,
    ) -> Result<AttachmentGetResult, HandlerError> {
        require_canonical_uuid(&m.attachment_id)?;
        let _held = self.asks.attachments.lock().await;
        let held = self.finalized_attachment(profile, &m.attachment_id).await?;
        let (bytes, offset) = (held.attachment.bytes, m.offset);
        if offset < 0 || offset > bytes {
            return Err(format!("attachment bytes={bytes}, asked for offset {offset}").into());
        }
        let path = self.attachment_places(&held).file;
        let size = CHUNK_BYTES.min(bytes - offset);
        let data = files::run(move |fs| {
            let file = fs
                .open(OpenOptions::new().read(true), &path)
                .map_err(failed("open", &path))?;
            let mut data = vec![0; size as usize];
            match file.read_exact_at(&mut data, offset as u64) {
                Err(err) if err.kind() == ErrorKind::UnexpectedEof => Err("EOF".into()),
                read => {
                    read.map_err(failed("read", &path))?;
                    Ok::<_, HandlerError>(data)
                }
            }
        });
        let data_base64 = BASE64_STANDARD.encode(data.await?);
        let next_offset = offset + size;
        Ok(AttachmentGetResult {
            data_base64,
            next_offset,
            eof: next_offset == bytes,
        })
    }

    async fn chat_picture_file(
        &self,
        profile: &str,
        chat: &str,
        id: &str,
    ) -> Result<(String, PathBuf), HandlerError> {
        let found = match self.store.for_profile(profile).attachment(id).await {
            Err(err) if is_cross_profile(&err) => None,
            found => found?,
        };
        let pasted = found.filter(|held| {
            let owner = &held.owner;
            held.state == ATTACHMENT_READY && owner.kind == OF_CHAT && owner.id == chat
        });
        let held = pasted.ok_or_else(|| format!("the picture {id} is not in this chat"))?;
        let path = self.attachment_places(&held).file;
        Ok((held.attachment.media_type, path))
    }

    async fn read_chat_picture(
        &self,
        profile: &str,
        chat: &str,
        id: &str,
    ) -> Result<(ChatPicture, Vec<u8>), HandlerError> {
        let (media_type, path) = self.chat_picture_file(profile, chat, id).await?;
        let data = files::run(move |fs| {
            let mut file = fs
                .open(OpenOptions::new().read(true), &path)
                .map_err(failed("open", &path))?;
            let mut data = Vec::new();
            file.read_to_end(&mut data).map_err(failed("read", &path))?;
            Ok::<_, PathError>(data)
        });
        let data = data.await?;
        let (width, height) =
            png::size(&data).map_err(|err| format!("the picture {id} is not a PNG: {err}"))?;
        let picture = ChatPicture {
            id: id.into(),
            media_type,
            width,
            height,
        };
        Ok((picture, data))
    }

    /// The type and the file of a chat's picture as a phone gets it.
    pub async fn phone_chat_picture(
        &self,
        profile: &str,
        chat: &str,
        id: &str,
    ) -> Result<(String, PathBuf), HandlerError> {
        let _held = self.asks.attachments.lock().await;
        let (media_type, file) = self.chat_picture_file(profile, chat, id).await?;
        let smaller = files::run(move |fs| phone_picture(fs, &media_type, &file));
        Ok(smaller.await?)
    }

    pub async fn chat_picture(
        &self,
        profile: &str,
        chat: &str,
        id: &str,
    ) -> Result<ChatPicture, HandlerError> {
        let _held = self.asks.attachments.lock().await;
        let read = self.read_chat_picture(profile, chat, id).await;
        Ok(read?.0)
    }

    /// The pictures pasted into a chat that go with a message, as its harness takes them.
    #[expect(dead_code, reason = "no message is sent to a chat yet")]
    pub async fn chat_pictures(
        &self,
        profile: &str,
        chat: &str,
        ids: &[String],
    ) -> Result<Vec<SessionPlacePicture>, HandlerError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let _held = self.asks.attachments.lock().await;
        let mut pictures = Vec::new();
        for id in ids {
            let (picture, data) = self.read_chat_picture(profile, chat, id).await?;
            pictures.push(SessionPlacePicture {
                id: picture.id,
                media_type: picture.media_type,
                width: picture.width,
                height: picture.height,
                data_base64: BASE64_STANDARD.encode(data),
            });
        }
        Ok(pictures)
    }

    pub async fn attachment_discard(
        &self,
        profile: &str,
        m: AttachmentDiscardMessage,
    ) -> Result<(), HandlerError> {
        let id = m.attachment_id;
        require_canonical_uuid(&id)?;
        let _held = self.asks.attachments.lock().await;
        let store = self.store.for_profile(profile);
        let mut held = match store.attachment(&id).await {
            Err(err) if is_cross_profile(&err) => return Ok(()),
            found => match found? {
                Some(held) => held,
                None => return Ok(()),
            },
        };
        if held.state == ATTACHMENT_COMMITTED {
            return Err(format!("attachment {id} was already sent and cannot be removed").into());
        }
        held.state = ATTACHMENT_DISCARDED.into();
        match store.save_attachment(held.clone()).await {
            Err(err) if !err.is(Kind::AttachmentNotSaved) => return Err(err.into()),
            _ => {}
        }
        Ok(self.remove_attachment_files(&held).await?)
    }

    async fn recover_attachments(&self) -> Result<(), HandlerError> {
        let _held = self.asks.attachments.lock().await;
        self.return_files_to_their_captures().await?;
        for held in self.store.attachments_in(&[ATTACHMENT_DISCARDED]).await? {
            self.remove_attachment_files(&held).await?;
        }
        for mut held in self.store.attachments_in(&[ATTACHMENT_STAGED]).await? {
            if held.owner.kind == OF_ASK_RUN {
                held.state = ATTACHMENT_DISCARDED.into();
                self.store.save_attachment(held.clone()).await?;
                self.remove_attachment_files(&held).await?;
            } else {
                self.recover_staged_attachment(held).await?;
            }
        }
        Ok(())
    }

    async fn recover_staged_attachment(
        &self,
        mut held: StoredAttachment,
    ) -> Result<(), HandlerError> {
        enum Found {
            Staged(i64),
            Installed(String, i64, Result<(), PathError>),
        }
        let (places, name) = (self.attachment_places(&held), held.attachment.name.clone());
        let found = files::run(move |fs| {
            let Places { stage, file } = places;
            match attachment_file(fs, &file, &name) {
                Err(err) if is_missing(&err) => match fs.metadata(&stage) {
                    Err(err) if err.kind() == ErrorKind::NotFound => Ok(Found::Staged(0)),
                    found => {
                        let found = found.map_err(failed("stat", &stage))?;
                        Ok(Found::Staged(found.len() as i64))
                    }
                },
                found => {
                    let (media, size) = found?;
                    Ok::<_, PathError>(Found::Installed(media, size, sync_dir(fs, folder(&file))))
                }
            }
        });
        let Attachment { id, bytes, .. } = &held.attachment;
        match found.await? {
            Found::Staged(size) => held.attachment.bytes = size,
            Found::Installed(_, size, _) if size != *bytes => {
                self.logf(&format!(
                    "attachment recovery left {id} staged: expected {bytes} bytes, found {size}"
                ));
                return Ok(());
            }
            Found::Installed(_, _, Err(err)) => {
                self.logf(&format!(
                    "attachment recovery left {id} staged: sync directory: {err}"
                ));
                return Ok(());
            }
            Found::Installed(media, ..) => {
                held.attachment.media_type = media;
                held.state = ATTACHMENT_READY.into();
            }
        }
        Ok(self.store.save_attachment(held).await?)
    }

    async fn return_files_to_their_captures(&self) -> Result<(), HandlerError> {
        let states = [
            ATTACHMENT_STAGED,
            ATTACHMENT_READY,
            ATTACHMENT_COMMITTED,
            ATTACHMENT_DISCARDED,
        ];
        for held in self.store.attachments_in(&states).await? {
            if held.owner.kind != OF_QUICK_CAPTURE {
                continue;
            }
            let moved = self.stored_attachment_places(&held.profile_id, &held.attachment.id);
            let own = self.attachment_places(&held);
            files::run(move |fs| {
                return_file(fs, &moved.stage, &own.stage)?;
                return_file(fs, &moved.file, &own.file)
            })
            .await?;
        }
        Ok(())
    }

    /// Removes the files that went with asks which are gone. It holds the attachments itself.
    pub(super) async fn remove_discarded_ask_files(&self, ids: &[String]) {
        pausepoint::at(pausepoints::ASK_FILES_DISCARDING).await;
        let _held = self.asks.attachments.lock().await;
        let discarded = match self.store.discarded_attachments_of(OF_ASK, ids).await {
            Ok(discarded) => discarded,
            Err(err) => {
                return self.logf(&format!(
                    "asks: reading the discarded files of [{}]: {err}",
                    ids.join(" ")
                ));
            }
        };
        for held in discarded {
            if let Err(err) = self.remove_attachment_files(&held).await {
                self.logf(&format!(
                    "asks: removing the discarded file {}: {err}",
                    held.attachment.id
                ));
            }
        }
    }
}

pub fn is_chat(session: &Session) -> bool {
    session.kind == attn_foundation::protocol::SESSION_KIND_CHAT
}
