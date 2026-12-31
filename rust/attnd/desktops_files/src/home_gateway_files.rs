//! The files that a phone opens: what an ask, a chat, a seed, a surface or a module's data links there, read in chunks.

use std::sync::Arc;

use attn_asks::ask::link_targets;
use attn_documents::files::{Address, Content, Error, File, Info};
use attn_foundation::filetypes;
use attn_foundation::protocol::{FRAME_FILE_CHUNK, RequestFrame};
use attn_foundation::setting::MODULES_ENABLED;
use attn_git::checkout::LocalPath;
use attn_harness::chatlog::Data;
use attn_harness::harness::NoChat;
use attn_links::bridge;
use attn_links::bridge::RejectReason;
use attn_links::homegateway::*;
use attn_network::cloudlink::MAX_MESSAGE_BYTES;
use attn_protocol::{
    ChatLinkPathMessage, ChatLinkPathResult, Command, FileAddress, FileOwner, ModuleFileAddress,
    SeedFileAddress, SessionID,
};
use attn_rt::golang::png;
use attn_rt::golang::url::path_unescape;
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, files, golang};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{StreamExt, stream};

use crate::file_copies::{ask_references, chat_link_path};
use crate::files::OpenFile;
use crate::prelude::*;
use attnd_base::asks::attachments::is_chat;
use attnd_base::desktops_files::file_copies::LinkedFile;
use attnd_base::phones::awaited::PHONE_PICTURE_SUFFIX;
use attnd_base::phones::home_gateway_commands::{NOTHING, file_unread};
use attnd_base::phones::phone_picture::{
    PHONE_PICTURE_BYTES, PHONE_PICTURE_PIXELS, encode_phone_picture,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::desktops_files::home_gateway_files::PhoneFiles;
use attnd_state::phones::home_gateway::PhoneConn;

/// Of 6,781 PNGs in seeds two are 102.7 million pixels and the next largest 32.8 million. Making a phone's copy of those
/// took 1,118 MB for 3.1 s and 545 MB for 1.1 s.
const PHONE_READS_PICTURE_PIXELS: i64 = 48 << 20;

const NOTHING_LINKS_IT: &str = "no link here leads to that file";

#[methods]
impl PhoneFiles {
    fn add(&self, file: Arc<dyn File>) -> String {
        let mut held = self.0.lock();
        held.opened += 1;
        let id = held.opened.to_string();
        held.open.insert(id.clone(), file);
        id
    }

    fn get(&self, id: &str) -> Option<Arc<dyn File>> {
        self.0.lock().open.get(id).cloned()
    }

    fn close(&self, id: &str) {
        self.0.lock().open.remove(id);
    }
}

pub fn register(f: &mut Features) {
    f.gateway("file_open", file_unread, |d, conn, asked| async move {
        let life = d.life.clone();
        life.go("homeGatewayFileOpen", async move {
            d.home_gateway_file_open(&conn, asked).await;
        });
        Ok(())
    });
    f.gateway("file_chunk", file_unread, |d, conn, asked| async move {
        d.life.go("homeGatewayFileChunk", async move {
            let asked: HomeGatewayFileChunk = asked;
            let _ = match phone_file_chunk(&conn, &asked).await {
                Ok(frame) => conn.send_frame(&frame).await,
                Err(why) => conn.send(&unread(asked.request_id, &why)).await,
            };
        });
        Ok(())
    });
    f.gateway("file_close", NOTHING, |_, conn, asked| async move {
        let asked: HomeGatewayFileClose = asked;
        conn.files.close(&asked.file);
        Ok(())
    });
    f.commands.machine(true, Daemon::read_chat_link_path);
}

fn unread(request_id: String, why: &Error) -> HomeGatewayFileError {
    HomeGatewayFileError {
        request_id,
        message: why.to_string(),
        ..HomeGatewayFileError::new()
    }
}

fn refused(why: impl ToString) -> Error {
    Error::Other(why.to_string())
}

async fn phone_file_chunk(
    conn: &PhoneConn,
    asked: &HomeGatewayFileChunk,
) -> Result<Vec<u8>, Error> {
    let closed = || Error::Other("this file is closed; open its link again".into());
    let file = conn.files.get(&asked.file).ok_or_else(closed)?;
    let header = RequestFrame {
        request_id: asked.request_id.clone(),
        body: &[],
    };
    let mut frame = header.encode(FRAME_FILE_CHUNK)?;
    let most = MAX_MESSAGE_BYTES - frame.len();
    let asked_for = usize::try_from(asked.length).unwrap_or(0);
    if !(1..=most).contains(&asked_for) {
        let length = asked.length;
        return Err(format!("one read of a file is 1 to {most} bytes, not {length}").into());
    }
    let Ok(from) = u64::try_from(asked.offset) else {
        let Info { name, bytes, .. } = file.info();
        let (length, from) = (asked.length, asked.offset);
        return Err(format!("{name} holds {bytes} bytes, not {length} from {from}").into());
    };
    let mut content = file.read(&conn.ctx, from, asked_for as u64).await?;
    let whole = frame.len() + asked_for;
    frame.reserve_exact(asked_for);
    while let Some(read) = content.next().await {
        frame.extend_from_slice(&read?);
    }
    match frame.len() == whole {
        true => Ok(frame),
        false => Err(Error::Changed),
    }
}

#[methods]
impl Daemon {
    async fn home_gateway_file_open(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: HomeGatewayFileOpen,
    ) {
        let _ = match self.open_for_phone(conn, &asked).await {
            Ok(opened) => conn.send(&opened).await,
            Err(why) => conn.send(&unread(asked.request_id, &why)).await,
        };
    }

    async fn open_for_phone(
        self: &Arc<Self>,
        conn: &PhoneConn,
        asked: &HomeGatewayFileOpen,
    ) -> Result<HomeGatewayFileOpened, Error> {
        let opened = self.open_linked_file(conn, &asked.shown_by, &asked.target);
        let OpenFile { at, mut file, kept } = opened.await?;
        let mut kind = phone_file_kind(file.info());
        if kind == HOME_GATEWAY_FILE_KIND_PICTURE {
            (file, kind) = self.phone_sized_picture(&conn.ctx, file).await?;
        }
        let info = file.info().clone();
        let session_path = match (&asked.shown_by.session_id, &asked.shown_by.entry_id) {
            (Some(session), Some(_)) if kept.is_none() => {
                let profile = &conn.phone.profile_id;
                self.keep_followed_link(profile, session, &info.path).await
            }
            (Some(_), None) => Some(asked.target.clone()),
            _ => None,
        };
        Ok(HomeGatewayFileOpened {
            request_id: asked.request_id.clone(),
            file: conn.files.add(file),
            media_type: phone_media_type(&info, kind).into(),
            name: info.name,
            kind: kind.into(),
            bytes: info.bytes as i64,
            version: info.version,
            notebook_path: match (&asked.shown_by.notebook, at) {
                (Some(_), Address::NotebookFile { path, .. }) => Some(path),
                _ => None,
            },
            session_path,
            copy_made_at: kept.map(|kept| {
                let made = golang::parse_rfc3339(&kept.made);
                made.unwrap_or_else(golang::zero_time).into()
            }),
            ..HomeGatewayFileOpened::new()
        })
    }

    async fn open_linked_file(
        self: &Arc<Self>,
        conn: &PhoneConn,
        shown_by: &HomeGatewayFileShownBy,
        target: &str,
    ) -> Result<OpenFile, Error> {
        let profile = &conn.phone.profile_id[..];
        let HomeGatewayFileShownBy {
            ask_id,
            entry_id,
            module,
            module_data,
            notebook,
            seed_id,
            session_id,
            surface_id,
        } = shown_by;
        let shown = match (ask_id, session_id, seed_id, surface_id, module, notebook) {
            (Some(ask), None, None, None, None, None) => {
                return self.open_ask_link(&conn.ctx, profile, ask, target).await;
            }
            (None, Some(session), None, None, None, None) if let Some(entry) = entry_id => {
                let opened = self.open_chat_link(&conn.ctx, profile, session, entry, target);
                return opened.await;
            }
            (None, Some(session), None, None, None, None) => {
                let opened = self.open_session_file(&conn.ctx, profile, session, target);
                return opened.await;
            }
            (None, None, Some(seed), None, None, None) => {
                let seed = self.home_gateway_profile_seed(conn, seed).await;
                let seed = seed.map_err(refused)?.id;
                seed_link(&seed, target)?
            }
            (None, None, None, Some(surface), None, None) => {
                let shown = self.surface_shows_file(profile, surface, target);
                shown.map_err(refused)?.address()
            }
            (None, None, None, None, Some(module), None) => match module_data {
                None => return self.open_card_picture(conn, module, target).await,
                Some(data) => {
                    let shown = self.module_shows_file(profile, module, data, target).await;
                    shown.map_err(refused)?.address()
                }
            },
            (None, None, None, None, None, Some(note)) => {
                self.notebook_link(profile, note, target).await?
            }
            _ => {
                let why = "file_open names one ask, one session, one seed, one surface, one module, or the Notebook";
                return Err(Error::Other(why.into()));
            }
        };
        self.open_addressed(&conn.ctx, profile, shown, None).await
    }

    async fn open_card_picture(
        self: &Arc<Self>,
        conn: &PhoneConn,
        module: &str,
        src: &str,
    ) -> Result<OpenFile, Error> {
        if !self.on(&MODULES_ENABLED) {
            return Err(MODULES_ENABLED.refusal().into());
        }
        if !conn.cards.watches(module) {
            return Err(format!("this phone shows no card of the module {module}").into());
        }
        let picture = FileAddress {
            module_file: Some(ModuleFileAddress {
                module: module.into(),
                path: src.into(),
            }),
            ..FileAddress::default()
        };
        self.open_addressed(&conn.ctx, &conn.phone.profile_id, picture, None)
            .await
    }

    async fn open_ask_link(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        ask: &str,
        target: &str,
    ) -> Result<OpenFile, Error> {
        let stored = self.ask_shown_to(ask, profile).await.map_err(refused)?;
        let mut references = ask_references(&stored);
        let held = references
            .find(|held| held.kind == attn_protocol::AskReferenceKind::File && held.text == target);
        let held = held.ok_or_else(|| Error::Other(NOTHING_LINKS_IT.into()))?;
        let owner = FileOwner {
            ask_id: Some(ask.into()),
            ..FileOwner::default()
        };
        let address = LinkedFile::of(held).address();
        self.open_addressed(ctx, profile, address, Some(&owner))
            .await
    }

    async fn open_session_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        session: &str,
        path: &str,
    ) -> Result<OpenFile, Error> {
        let file = self.session_file(profile, session, path).await?;
        let owner = FileOwner {
            session_id: Some(SessionID::new(session)),
            ..FileOwner::default()
        };
        let opened = self.open_addressed(ctx, profile, file.address(), Some(&owner));
        let opened = opened.await?;
        if matches!(opened.at, Address::Path { .. }) {
            let info = opened.file.info();
            self.refuse_link_outside(profile, session, path, info)
                .await?;
        }
        Ok(opened)
    }

    async fn open_chat_link(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        session: &str,
        entry: &str,
        target: &str,
    ) -> Result<OpenFile, Error> {
        let Some(shown) = self.store.for_profile(profile).session(session).await else {
            let why = format!("session {session} is not a session of this pairing's profile");
            return Err(why.into());
        };
        let host = self.session_place(session).await.outpost().to_owned();
        let owner = FileOwner {
            session_id: Some(SessionID::new(session)),
            ..FileOwner::default()
        };
        let linked = |path| LinkedFile {
            host: host.clone(),
            path,
        };
        if !host.is_empty()
            && let Err(err) = self.outpost_conn(&host).await
        {
            let unreachable = Error::Unreachable(err.to_string());
            let Some(path) = chat_link_path(shown.directory.as_unverified_str(), target) else {
                return Err(unreachable);
            };
            let at = self.file_address(profile, linked(path).address()).await?;
            return self
                .open_kept(profile, Some(&owner), &at, unreachable)
                .await;
        }
        let asked = ChatLinkPathMessage {
            cmd: ChatLinkPathMessage::CMD.into(),
            session_id: SessionID::new(session),
            entry: entry.into(),
            target: target.into(),
        };
        let answer: Result<ChatLinkPathResult, _> = self.call(ctx, asked).await;
        let address = match answer {
            Ok(answer) => linked(answer.path).address(),
            Err(err) => return Err(self.older_outpost(&host, &err).await),
        };
        self.open_addressed(ctx, profile, address, Some(&owner))
            .await
    }

    async fn older_outpost(&self, host: &str, err: &PartError) -> Error {
        let rejected = err.downcast_ref::<bridge::Error>();
        let rejected = rejected.and_then(bridge::Error::call_rejected);
        let unserved =
            rejected.is_some_and(|call| call.code == Some(RejectReason::UnknownChannelType));
        match self.outpost_named(host).await {
            Ok(name) if unserved => Error::Other(format!(
                "{name} runs an attn that cannot open its chats' files on a phone; update attn on {name}"
            )),
            _ => Error::Other(err.to_string()),
        }
    }

    async fn read_chat_link_path(
        self: Arc<Self>,
        _: CancelCtx,
        msg: ChatLinkPathMessage,
    ) -> Result<ChatLinkPathResult, PartError> {
        let session = self
            .store
            .across_profiles("chat link path RPC resolves chat session by id")
            .session(msg.session_id.as_str())
            .await;
        let Some(session) = session.filter(is_chat) else {
            return Err(NoChat(msg.session_id).into());
        };
        let log = self.open_chat_log().await?;
        let entry = log.chat(msg.session_id.as_str()).entry(&msg.entry).await?;
        let Some(Data::Assistant(said)) = entry.as_ref().map(|entry| &*entry.data) else {
            return Err(NOTHING_LINKS_IT.into());
        };
        let (text, target) = (said.text.clone(), msg.target.clone());
        if !files::run(move |_| link_targets(&text).contains(&target)).await {
            return Err(NOTHING_LINKS_IT.into());
        }
        let directory = self
            .local_directory(&session)
            .await
            .map(LocalPath::into_string)
            .unwrap_or_default();
        let path = chat_link_path(&directory, &msg.target).ok_or(NOTHING_LINKS_IT)?;
        Ok(ChatLinkPathResult { path })
    }

    /// A picture that a phone can show, which is a smaller copy of a large PNG, or a plain file when it is too large to
    /// copy.
    async fn phone_sized_picture(
        &self,
        ctx: &CancelCtx,
        file: Arc<dyn File>,
    ) -> Result<(Arc<dyn File>, &'static str), Error> {
        let info = file.info().clone();
        if info.media_type != "image/png" {
            return Ok((file, HOME_GATEWAY_FILE_KIND_PICTURE));
        }
        let mut reading = file.read(ctx, 0, info.bytes).await?;
        let mut content = Vec::new();
        let Some((width, height)) = read_size(&mut reading, &mut content).await else {
            return Ok((file, HOME_GATEWAY_FILE_KIND_OTHER));
        };
        let pixels = width * height;
        if info.bytes <= PHONE_PICTURE_BYTES as u64 && pixels <= PHONE_PICTURE_PIXELS {
            return Ok((file, HOME_GATEWAY_FILE_KIND_PICTURE));
        }
        if pixels > PHONE_READS_PICTURE_PIXELS {
            return Ok((file, HOME_GATEWAY_FILE_KIND_OTHER));
        }
        while let Some(read) = reading.next().await {
            content.extend_from_slice(&read?);
        }
        let _one_at_a_time = self.desktops_files.phone_pictures.lock().await;
        let smaller = files::run(move |_| encode_phone_picture(&content)).await?;
        let picture = HeldPicture {
            info: Info {
                media_type: "image/jpeg".into(),
                bytes: smaller.len() as u64,
                version: info.version.clone() + PHONE_PICTURE_SUFFIX,
                ..info
            },
            content: smaller.into(),
        };
        Ok((Arc::new(picture), HOME_GATEWAY_FILE_KIND_PICTURE))
    }
}

/// Reads as much of a PNG as says its size.
async fn read_size(reading: &mut Content, content: &mut Vec<u8>) -> Option<(i64, i64)> {
    loop {
        content.extend_from_slice(&reading.next().await?.ok()?);
        match png::size(content) {
            Ok(size) => return Some(size),
            Err(png::Error::CutShort) => {}
            Err(_) => return None,
        }
    }
}

/// Where the file is that a link of a seed's body names.
fn seed_link(seed: &str, target: &str) -> Result<FileAddress, Error> {
    let name = target.split_once('#').map_or(target, |(name, _)| name);
    let decoded = path_unescape(name).unwrap_or_else(|_| name.into());
    let name = String::from_utf8_lossy(&decoded).into_owned();
    if name.is_empty() || name.contains(['/', ':', '~']) {
        let why = "a phone opens only the files kept in this seed's own folder";
        return Err(Error::Other(why.into()));
    }
    Ok(FileAddress {
        seed_file: Some(SeedFileAddress {
            seed_id: seed.into(),
            filename: name,
        }),
        ..FileAddress::default()
    })
}

fn phone_file_kind(info: &Info) -> &'static str {
    let file_type = filetypes::of(&info.name);
    let is = |types: &[&str]| types.contains(&&file_type[..]);
    if info.media_type == "image/tiff" {
        return HOME_GATEWAY_FILE_KIND_OTHER;
    }
    if is(filetypes::IMAGES) {
        return HOME_GATEWAY_FILE_KIND_PICTURE;
    }
    if is(filetypes::VIDEOS) {
        return HOME_GATEWAY_FILE_KIND_VIDEO;
    }
    if file_type == "pdf" {
        return HOME_GATEWAY_FILE_KIND_PDF;
    }
    if !info.text {
        return HOME_GATEWAY_FILE_KIND_OTHER;
    }
    match is(filetypes::MARKDOWN) {
        true => HOME_GATEWAY_FILE_KIND_MARKDOWN,
        false => HOME_GATEWAY_FILE_KIND_TEXT,
    }
}

fn phone_media_type<'a>(info: &'a Info, kind: &str) -> &'a str {
    match kind {
        HOME_GATEWAY_FILE_KIND_PDF => "application/pdf",
        HOME_GATEWAY_FILE_KIND_MARKDOWN | HOME_GATEWAY_FILE_KIND_TEXT => "text/plain",
        _ => &info.media_type,
    }
}

/// The smaller copy of a picture, kept in memory while the phone holds it open.
struct HeldPicture {
    info: Info,
    content: Bytes,
}

impl File for HeldPicture {
    fn info(&self) -> &Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        _: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        let at = |at: u64| {
            usize::try_from(at).map_or(self.content.len(), |at| at.min(self.content.len()))
        };
        let asked = self
            .content
            .slice(at(from)..at(from.saturating_add(length)));
        Box::pin(async move { Ok(stream::iter([Ok(asked)]).boxed()) })
    }
}
