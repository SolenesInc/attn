//! The files that attn opens for its clients by address, wherever they are, and the tickets that the app reads them with.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::{Arc, Weak};

use attn_documents::files::{
    self as held, Address, Content, Error, File, Files, Info, Machines, NoFile, Opened, Scope,
    Tickets, Viewer,
};
use attn_foundation::{config, filetypes};
use attn_links::bridge::{BulkStream, Conn, NewChannel, RejectReason};
use attn_protocol::{
    FileAddress, FileOpenMessage, FileOpenResultMessage, FileOwner, OpenedFile, PathAddress,
};
use attn_rt::CancelCtx;
use attn_rt::files::{Fs, outside};
use attn_rt::golang::{self, filepath};
use attn_rt::receive::{Beside, From, Recovery, Rules};
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{StreamExt, stream};
use http_body_util::BodyExt;
use hyper::header::{
    CACHE_CONTROL, CONNECTION, CONTENT_SECURITY_POLICY, EXPIRES, HOST, HeaderName, HeaderValue,
    ORIGIN, PRAGMA, RANGE, REFERRER_POLICY, X_CONTENT_TYPE_OPTIONS,
};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

use super::fs::of_shown_profile;
use crate::daemon::websocket::{HttpBody, http_error};
use crate::daemon::{Daemon, End, Features, canonicalize_for_comparison};
use crate::garden::seed_file_name;

const FILE_CHANNEL: &str = "file";
const FILE_TICKET_CHANNEL: &str = "file-ticket";
const FILE_TICKET_PATH: &str = "/file/";
const FILE_POLICY: &str = "default-src 'none'; sandbox";
// The size of the parts that Go's io.Copy reads.
const PART_BYTES: usize = 32 << 10;

/// The tickets that each client's shown profile was given. They end when it leaves the profile.
#[derive(Default)]
pub struct FileTickets {
    tickets: Tickets,
    scopes: Mutex<HashMap<u64, ShownScope>>,
}

struct ShownScope {
    shown: CancelCtx,
    tickets: Scope,
}

impl FileTickets {
    /// `shown` ends before `drop_ended` runs, so no scope stays for a client that left.
    fn issue(&self, client: u64, shown: &CancelCtx, at: Address, file: Arc<dyn File>) -> String {
        let scope = || ShownScope {
            shown: shown.clone(),
            tickets: self.tickets.scope(shown.clone()),
        };
        let mut scopes = self.scopes.lock();
        if shown.err().is_some() {
            return scope().tickets.issue(at, file);
        }
        let own = scopes.entry(client).or_insert_with(scope);
        if own.shown.err().is_some() {
            *own = scope();
        }
        own.tickets.issue(at, file)
    }

    fn drop_ended(&self, client: u64) {
        let mut scopes = self.scopes.lock();
        if scopes
            .get(&client)
            .is_some_and(|own| own.shown.err().is_some())
        {
            scopes.remove(&client);
        }
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::file_open,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules {
            unlogged: true,
            refuses: Some(|d, client, msg: &FileOpenMessage, refusal| {
                let refused = FileOpenResultMessage {
                    request_id: msg.request_id.clone(),
                    error: Some(refusal.reason().into()),
                    ..FileOpenResultMessage::default()
                };
                d.send_to_client(client, &refused);
            }),
            ..Rules::default()
        },
    );
    f.client_gone(|d, client| async move { d.desktops_files.tickets.drop_ended(client.id) });
    f.left_profile(|d, client| async move { d.desktops_files.tickets.drop_ended(client.id) });
    f.http(FILE_TICKET_PATH, |d, request| async move {
        d.answer_file_ticket(request).await
    });
    f.bridge_channel(
        End::Home,
        FILE_TICKET_CHANNEL,
        |d, conn, incoming| async move {
            d.serve_file_tickets_of_outpost(&conn, incoming);
        },
    );
    f.bridge_channel(End::Outpost, FILE_CHANNEL, |d, conn, incoming| async move {
        let serving = d.clone();
        d.life.go("fileRead", async move {
            serving.serve_file_channel(&conn, incoming).await;
        });
    });
}

fn other(err: impl Display) -> Error {
    Error::Other(err.to_string())
}

fn opened(file: impl File + 'static) -> Arc<dyn File> {
    Arc::new(file)
}

async fn open_held(path: String, name: String, media_type: String) -> Opened {
    let open = outside(move |fs| held::open_held(fs, &path, &name, &media_type)).await;
    open.map(opened)
}

pub(super) async fn open_inside(folder: String, path: String) -> Opened {
    let open = outside(move |fs| held::open_inside(fs, &folder, &path)).await;
    open.map(opened)
}

pub(super) async fn open_brought(path: String) -> Opened {
    let name = filepath::base(&path).to_owned();
    let media_type = filetypes::media_type(&name).to_owned();
    open_held(path, name, media_type).await
}

/// The path from the folder to what is below it.
pub fn path_under(folder: &str, path: &str) -> Option<String> {
    let rel = filepath::rel(folder, path).ok()?;
    (rel != "." && filepath::is_local(&rel)).then_some(rel)
}

pub fn resolves_under(fs: &Fs, folder: &str, path: &str) -> bool {
    let [folder, path] = [folder, path].map(|path| canonicalize_for_comparison(fs, path));
    path_under(&folder, &path).is_some()
}

/// The path from the folder to what is below it, also once links are resolved.
fn path_kept_under(fs: &Fs, folder: &str, path: &str) -> Option<String> {
    path_under(folder, path).filter(|_| resolves_under(fs, folder, path))
}

/// What the home and its outposts tell the file service of their files.
pub struct AddressedFiles {
    d: Arc<Daemon>,
    here: String,
}

impl Machines for AddressedFiles {
    fn here(&self) -> String {
        self.here.clone()
    }

    fn find<'a>(&'a self, by: &'a Viewer, at: &'a Address) -> BoxFuture<'a, Opened> {
        Box::pin(self.d.find_held_file(&by.profile_id, at))
    }

    fn open_here<'a>(&'a self, by: &'a Viewer, path: &'a str) -> BoxFuture<'a, Opened> {
        Box::pin(self.d.open_path_here(&by.profile_id, path))
    }

    fn outpost(&self, host: &str) -> String {
        self.d.machine_for(host).outpost().into()
    }

    fn open_on<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        by: &'a Viewer,
        outpost: &'a str,
        path: &'a str,
    ) -> BoxFuture<'a, Opened> {
        Box::pin(
            self.d
                .open_file_on_outpost(ctx, &by.profile_id, outpost, path),
        )
    }
}

/// A file that a module's version carries. It is read again from the module that runs by then.
struct ShippedFile {
    d: Weak<Daemon>,
    profile: String,
    module: String,
    path: String,
    info: Info,
}

impl File for ShippedFile {
    fn info(&self) -> &Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        Box::pin(async move {
            let d = self.d.upgrade().ok_or(Error::Changed)?;
            let running = d.running_module(&self.profile, &self.module).await;
            let mut source = running.map_err(other)?;
            let content = source.files.remove(&self.path).unwrap_or_default();
            let now = bundled(&self.path, content)?;
            if now.info() != &self.info {
                return Err(Error::Changed);
            }
            now.read(ctx, from, length).await
        })
    }
}

fn bundled(path: &str, content: Vec<u8>) -> Result<impl File, Error> {
    held::open_bundled(filepath::base(path), move || Ok(content.clone()))
}

pub struct OpenFile {
    pub at: Address,
    pub file: Arc<dyn File>,
    /// Set when it is the copy that attn kept of a file that is gone.
    pub kept: Option<held::Kept>,
}

impl Daemon {
    pub async fn addressed_files(self: &Arc<Self>) -> Files<AddressedFiles> {
        Files(AddressedFiles {
            d: self.clone(),
            here: self.name_of_this_machine().await,
        })
    }

    async fn find_held_file(self: &Arc<Self>, profile: &str, at: &Address) -> Opened {
        match at {
            Address::AskPicture { ask_id, path } => {
                self.ask_shown_to(ask_id, profile).await.map_err(other)?;
                let copy = self.ask_image_copy(ask_id, path).await.map_err(other)?;
                let (media_type, copied) = copy;
                let copied = copied.to_string_lossy().into_owned();
                open_held(copied, filepath::base(path).into(), media_type.into()).await
            }
            Address::Attachment { id } => {
                let found = self.finalized_attachment(profile, id).await;
                let found = found.map_err(other)?;
                let stored = self.attachment_places(&found).file;
                let stored = stored.to_string_lossy().into_owned();
                let name = filepath::base(&found.attachment.name).to_owned();
                open_held(stored, name, found.attachment.media_type).await
            }
            Address::NotebookFile { root, path } => {
                let root = self.fs_root_in(profile, root).await?;
                let (store, path) = (self.fs_store_in(profile, &root).await, path.clone());
                let found = outside(move |fs| store.path(fs, &path)).await?;
                open_brought(found).await
            }
            Address::ModuleFile { module, path } => {
                self.open_module_file(profile, module, path).await
            }
            Address::ModuleSource { module, path } => {
                let profile = self.modules_profile_of(profile).await.map_err(other)?;
                open_inside(self.module_folder(&profile, module), path.clone()).await
            }
            Address::SeedFile { seed_id, filename } => {
                self.open_seed_file(profile, seed_id, filename).await
            }
            Address::Brought { path } => open_brought(path.clone()).await,
            Address::Path { .. } => Err(other(
                "attn does not open this kind of file by its address yet",
            )),
        }
    }

    async fn open_module_file(self: &Arc<Self>, profile: &str, module: &str, path: &str) -> Opened {
        let profile = self.modules_profile_of(profile).await.map_err(other)?;
        let running = self.running_module(&profile, module).await;
        let mut source = running.map_err(other)?;
        let folder = self.module_files_folder(&profile, module);
        let folder = folder.to_string_lossy().into_owned();
        let refused = match open_inside(folder, path.into()).await {
            Ok(written) => return Ok(written),
            Err(refused) => refused,
        };
        let shipped = filepath::clean(path);
        let Some(content) = source.files.remove(&shipped) else {
            return Err(other(format!(
                "{path} is not a file in {module}'s files folder: {refused}"
            )));
        };
        let info = bundled(&shipped, content)?.info().clone();
        Ok(opened(ShippedFile {
            d: Arc::downgrade(self),
            profile,
            module: module.into(),
            path: shipped,
            info,
        }))
    }

    async fn open_seed_file(self: &Arc<Self>, profile: &str, seed: &str, filename: &str) -> Opened {
        let own = self.require_seed_in_profile(seed, profile, true).await;
        own.map_err(other)?;
        let name = seed_file_name(filename)?.to_owned();
        let folder = self.seed_folder(seed).await.map_err(other)?;
        open_brought(filepath::join(&[&folder, &name])).await
    }

    /// Where a file that a client names is kept, so that one path never leads around the rules of another.
    pub async fn file_address(&self, profile: &str, wire: FileAddress) -> Result<Address, String> {
        let at = held::parse_address(wire)?;
        let Address::Path { host, path } = &at else {
            return Ok(at);
        };
        let mut path = path.clone();
        let machine = self.machine_for(host);
        if !machine.outpost().is_empty() {
            match self.notebook_path_at_home(profile, machine.outpost(), &path) {
                Some(own) => path = own,
                None => return Ok(at),
            }
        }
        let root = self.notebook_root(profile).await?;
        let expanded = held::from_home_folder(&path);
        let named = expanded.clone();
        if let Some(path) = outside(move |fs| path_kept_under(fs, &root, &named)).await {
            let root = String::new();
            return Ok(Address::NotebookFile { root, path });
        }
        if self
            .file_cache()
            .brought_for(profile, &filepath::dir(&expanded))
        {
            return Ok(Address::Brought { path: expanded });
        }
        if let Some(source) = self.module_source_at(profile, &expanded) {
            return Ok(source);
        }
        let host = String::new();
        Ok(Address::Path { host, path })
    }

    pub(super) fn module_source_at(&self, profile: &str, path: &str) -> Option<Address> {
        let in_modules = path_under(&self.module_folder(profile, ""), path)?;
        let (module, path) = in_modules.split_once('/')?;
        (!module.starts_with('.')).then(|| Address::ModuleSource {
            module: module.into(),
            path: path.into(),
        })
    }

    /// The file's path on the machine, empty when it has none there.
    pub(super) async fn path_on(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        outpost: &str,
        at: &Address,
        file: &dyn File,
    ) -> String {
        let addressed = self.addressed_files().await;
        let here = addressed.here_on(outpost, at, file);
        let (source, path) = addressed.place(at, file);
        if !here.is_empty() || !source.is_empty() {
            return here;
        }
        let Some(copied) = self.notebook_path_on(profile, outpost, &path) else {
            return String::new();
        };
        let there = self.open_file_on_outpost(ctx, profile, outpost, &copied);
        match there.await {
            Ok(there)
                if there.info().leads_to.is_empty() && there.info().bytes == file.info().bytes =>
            {
                copied
            }
            _ => String::new(),
        }
    }

    async fn file_open(self: Arc<Self>, from: From<Self>, msg: FileOpenMessage) {
        let request_id = msg.request_id.clone();
        let opened = self.open_file_for(&from, msg).await;
        let answer = FileOpenResultMessage {
            request_id,
            success: opened.is_ok(),
            error: opened.as_ref().err().map(ToString::to_string),
            file: opened.ok(),
            ..FileOpenResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn open_file_for(
        self: &Arc<Self>,
        from: &From<Self>,
        msg: FileOpenMessage,
    ) -> Result<OpenedFile, Error> {
        if !from.client.is_trusted() {
            return Err(other(
                "opening a file requires the authenticated attn app client",
            ));
        }
        let (ctx, profile) = (&from.ctx, &from.profile);
        let shown_by = msg.shown_by.as_ref();
        let open = self.open_addressed(ctx, profile, msg.address, shown_by);
        let OpenFile { at, file, kept } = open.await?;
        let made = kept.map(|kept| {
            let made = golang::parse_rfc3339(&kept.made);
            made.map(golang::rfc3339_nano).unwrap_or(kept.made)
        });
        let info = file.info().clone();
        let (outpost, path) = self.addressed_files().await.place(&at, &*file);
        let asker = self.relayed_from(&from.client);
        let here = self.path_on(ctx, profile, &asker, &at, &*file).await;
        let ticket = &self.desktops_files.tickets;
        Ok(OpenedFile {
            ticket: ticket.issue(from.client.id, ctx, at, file),
            name: info.name,
            media_type: info.media_type,
            bytes: info.bytes as i64,
            version: info.version,
            text: info.text,
            copy_made_at: made,
            place: (!path.is_empty()).then(|| PathAddress {
                host: self.store.wire_host(&outpost),
                path,
            }),
            leads_to: (!info.leads_to.is_empty()).then_some(info.leads_to),
            path_here: (!here.is_empty()).then_some(here),
        })
    }

    pub async fn open_addressed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        address: FileAddress,
        shown_by: Option<&FileOwner>,
    ) -> Result<OpenFile, Error> {
        let at = self.file_address(profile, address).await?;
        let by = Viewer {
            profile_id: profile.into(),
        };
        match self.addressed_files().await.open(ctx, &by, &at).await {
            Ok(file) => Ok(OpenFile {
                at,
                file,
                kept: None,
            }),
            Err(failed) => self.open_kept(profile, shown_by, &at, failed).await,
        }
    }

    pub(super) async fn open_kept(
        &self,
        profile: &str,
        shown_by: Option<&FileOwner>,
        at: &Address,
        failed: Error,
    ) -> Result<OpenFile, Error> {
        let Some(kept) = self.kept_copy(profile, shown_by, at, &failed).await else {
            return Err(failed);
        };
        let path = kept.path.clone();
        Ok(OpenFile {
            file: open_brought(path.clone()).await?,
            at: Address::Brought { path },
            kept: Some(kept),
        })
    }

    async fn answer_file_ticket(
        self: Arc<Self>,
        request: Request<hyper::body::Incoming>,
    ) -> Response<HttpBody> {
        let status = self.enrollment_status();
        if status.is_outpost() && !status.dial.is_empty() {
            let answer = self.relay_file_ticket_to_home(request).await;
            return answer.unwrap_or_else(|err| http_error(StatusCode::BAD_GATEWAY, &err));
        }
        self.serve_file_ticket(&request).await
    }

    async fn serve_file_ticket<B>(&self, request: &Request<B>) -> Response<HttpBody> {
        let mut answer = self.read_file_ticket(request).await;
        for (name, value) in [
            (CACHE_CONTROL, "no-store, max-age=0"),
            (PRAGMA, "no-cache"),
            (EXPIRES, "0"),
            (X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (REFERRER_POLICY, "no-referrer"),
            (CONTENT_SECURITY_POLICY, FILE_POLICY),
            (
                HeaderName::from_static("cross-origin-resource-policy"),
                "same-origin",
            ),
        ] {
            let headers = answer.headers_mut();
            headers.insert(name, HeaderValue::from_static(value));
        }
        answer
    }

    async fn read_file_ticket<B>(&self, request: &Request<B>) -> Response<HttpBody> {
        if request.method() != Method::GET {
            let why = "a file ticket only reads its file";
            return http_error(StatusCode::METHOD_NOT_ALLOWED, why);
        }
        if !is_from_own_origin(request) {
            let why = "a file ticket answers no other origin";
            return http_error(StatusCode::FORBIDDEN, why);
        }
        let ticket = request.uri().path().strip_prefix(FILE_TICKET_PATH);
        let issued = self
            .desktops_files
            .tickets
            .tickets
            .get(ticket.unwrap_or_default());
        let Some(issued) = issued else {
            let why = "this file ticket has ended; open the file again";
            return http_error(StatusCode::NOT_FOUND, why);
        };
        let range = request.headers().get(RANGE);
        let served = held::serve(&issued.scope, range, &*issued.file).await;
        served.map(|body| body.map_err(Into::into).boxed_unsync())
    }

    /// Has the home answer, since it gave the ticket.
    async fn relay_file_ticket_to_home(
        &self,
        request: Request<hyper::body::Incoming>,
    ) -> Result<Response<HttpBody>, String> {
        let home = self.home_conn().await.map_err(|err| err.to_string())?;
        let status = self.enrollment_status();
        let name = match &status.home_name[..] {
            "" => status.copied_from(),
            name => name,
        };
        let failed = |err: &dyn Display| format!("{name}: {err}");
        let ctx = home.ctx();
        let channel = home.open(ctx, FILE_TICKET_CHANNEL, b"").await;
        let (channel, requests) = channel.map_err(|err| failed(&err))?;
        let stream = TokioIo::new(home.bulk(ctx, channel, requests));
        let (mut ask, exchange) = hyper::client::conn::http1::handshake(stream)
            .await
            .map_err(|err| failed(&err))?;
        self.life.go("relayFileTicket", async move {
            let _ = exchange.await;
        });
        let answer = ask.send_request(request).await;
        let mut answer = answer.map_err(|err| failed(&err))?;
        answer.headers_mut().remove(CONNECTION);
        Ok(answer.map(|body| body.map_err(Into::into).boxed_unsync()))
    }

    fn serve_file_tickets_of_outpost(self: &Arc<Self>, conn: &Conn, incoming: NewChannel) {
        let (d, conn) = (self.clone(), conn.clone());
        self.life.go("fileTicketRelay", async move {
            let (channel, requests) = incoming.accept();
            let stream = conn.bulk(conn.ctx(), channel, requests);
            let service = hyper::service::service_fn(|request| {
                let d = d.clone();
                async move { Ok::<_, std::convert::Infallible>(d.serve_file_ticket(&request).await) }
            });
            let _ = hyper::server::conn::http1::Builder::new()
                .keep_alive(false)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }

    async fn open_file_on_outpost(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Opened {
        let read = FileRead {
            profile: profile.into(),
            path: path.into(),
            ..FileRead::default()
        };
        let (info, _) = self.read_on_outpost(ctx, host, read.clone()).await?;
        Ok(opened(OutpostFile {
            d: Arc::downgrade(self),
            host: host.into(),
            read,
            info,
        }))
    }

    pub(super) async fn exchange_file(
        &self,
        ctx: &CancelCtx,
        host: &str,
        request: &FileRequest,
    ) -> Result<(FileExchange, FileAnswer), Error> {
        let conn = self.outpost_conn(host).await;
        let conn = conn.map_err(|err| Error::Unreachable(err.to_string()))?;
        let name = self.outpost_name(host).await;
        let payload = golang::json(request).map_err(other)?;
        let channel = conn.open(ctx, FILE_CHANNEL, payload.as_bytes()).await;
        let (channel, requests) = channel.map_err(|err| {
            let text = format!("{name}: {err}");
            match err.call_rejected() {
                Some(_) => Error::Other(text),
                None => Error::Unreachable(text),
            }
        })?;
        let stream = BufReader::new(conn.bulk(ctx, channel, requests));
        let mut exchange = FileExchange {
            stream,
            outpost: name,
        };
        let answer = next_answer(&mut exchange.stream).await;
        let answer = answer.map_err(|err| {
            let text = format!("{}: read the file's answer: {err}", exchange.outpost);
            match err {
                Error::Unreachable(_) => Error::Unreachable(text),
                _ => Error::Other(text),
            }
        })?;
        let answer = exchange.accepted(answer)?;
        Ok((exchange, answer))
    }

    async fn read_on_outpost(
        &self,
        ctx: &CancelCtx,
        host: &str,
        read: FileRead,
    ) -> Result<(Info, Content), Error> {
        let left = read.length;
        let request = FileRequest {
            read: Some(read),
            put: None,
        };
        let (exchange, answer) = self.exchange_file(ctx, host, &request).await?;
        let parts = stream::try_unfold((exchange, left), |(mut exchange, left)| async move {
            if left == 0 {
                return Ok(None);
            }
            let part = PART_BYTES.min(usize::try_from(left).unwrap_or(PART_BYTES));
            let mut part = vec![0; part];
            let count = exchange.stream.read(&mut part).await.map_err(other)?;
            if count == 0 {
                return Err(Error::CutShort);
            }
            part.truncate(count);
            Ok(Some((Bytes::from(part), (exchange, left - count as u64))))
        });
        Ok((answer.info, parts.boxed()))
    }

    async fn serve_file_channel(self: &Arc<Self>, conn: &Conn, incoming: NewChannel) {
        let request: Option<FileRequest> = serde_json::from_slice(incoming.header()).ok();
        let request = match request {
            Some(FileRequest {
                read: Some(read),
                put: None,
            }) => Ok(read),
            Some(FileRequest {
                read: None,
                put: Some(put),
            }) => Err(put),
            _ => {
                let why = "the file channel reads a file or takes one";
                return incoming.reject(RejectReason::Prohibited, why);
            }
        };
        let (channel, requests) = incoming.accept();
        let ctx = conn.ctx();
        let stream = Arc::new(conn.bulk(ctx, channel, requests));
        let served = match request {
            Ok(read) => self.send_file(ctx, &stream, read).await,
            Err(put) => self.take_file(ctx, &stream, put).await,
        };
        if served.is_err() {
            return;
        }
        stream.close_write();
        let mut rest = [0; 512];
        while matches!(stream.read(&mut rest).await, Ok(count) if count > 0) {}
    }

    async fn send_file(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        stream: &BulkStream,
        read: FileRead,
    ) -> Result<(), Error> {
        let mut content = match self.read_path_here(ctx, read).await {
            Ok((info, content)) => {
                let answer = FileAnswer {
                    info,
                    ..FileAnswer::default()
                };
                write_answer(stream, &answer).await?;
                content
            }
            Err(err) => return write_answer(stream, &FileAnswer::refusing(err)).await,
        };
        while let Some(part) = content.next().await {
            stream.write(&part?).await.map_err(other)?;
        }
        Ok(())
    }

    pub(super) async fn open_path_here(&self, profile: &str, path: &str) -> Opened {
        let path = held::from_home_folder(path);
        if self
            .file_cache()
            .brought_for(profile, &filepath::dir(&path))
        {
            return open_brought(path).await;
        }
        if let Ok(root) = self.notebook_root(profile).await {
            let named = path.clone();
            let in_notebook = outside(move |fs| {
                let inside = path_kept_under(fs, &root, &named)?;
                Some(held::open_inside(fs, &root, &inside))
            });
            if let Some(open) = in_notebook.await {
                return open.map(opened);
            }
        }
        self.refuse_other_profiles_notebook(profile, &path).await?;
        let open = outside(move |fs| held::open_path(fs, &path, &config::data_dir())).await;
        open.map(opened)
    }

    async fn read_path_here(
        &self,
        ctx: &CancelCtx,
        read: FileRead,
    ) -> Result<(Info, Content), Error> {
        let file = self.open_path_here(&read.profile, &read.path).await?;
        let info = file.info().clone();
        if !read.version.is_empty() && read.version != info.version {
            return Err(Error::Changed);
        }
        let content = file.read(ctx, read.from, read.length).await?;
        Ok((info, content))
    }
}

fn is_from_own_origin<B>(request: &Request<B>) -> bool {
    let header = |name: &HeaderName| {
        let value = request.headers().get(name);
        value.map_or("", |value| value.to_str().unwrap_or("not text"))
    };
    let origin = header(&ORIGIN);
    if !origin.is_empty() && origin.strip_prefix("http://") != Some(header(&HOST)) {
        return false;
    }
    let site = header(&HeaderName::from_static("sec-fetch-site"));
    matches!(site, "" | "same-origin" | "none")
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct FileRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read: Option<FileRead>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub put: Option<FilePut>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct FilePut {
    pub key: held::Key,
    pub info: Info,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct FileRead {
    #[serde(skip_serializing_if = "String::is_empty")]
    profile: String,
    path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    version: String,
    #[serde(skip_serializing_if = "is_zero")]
    from: u64,
    #[serde(skip_serializing_if = "is_zero")]
    length: u64,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde passes a reference"
)]
fn is_zero(count: &u64) -> bool {
    *count == 0
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct FileAnswer {
    pub info: Info,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_file: Option<NoFile>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub send: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
}

impl FileAnswer {
    fn refusing(err: Error) -> FileAnswer {
        match err {
            Error::NoFile(none) => FileAnswer {
                no_file: Some(none),
                ..FileAnswer::default()
            },
            err => FileAnswer {
                changed: err == Error::Changed,
                error: err.to_string(),
                ..FileAnswer::default()
            },
        }
    }
}

/// A file that crosses the bridge to an outpost. Dropping it ends the exchange.
pub(super) struct FileExchange {
    pub stream: BufReader<BulkStream>,
    pub outpost: String,
}

impl FileExchange {
    pub fn accepted(&self, answer: FileAnswer) -> Result<FileAnswer, Error> {
        let machine = self.outpost.clone();
        accepted_by(machine, answer)
    }
}

pub(super) fn accepted_by(machine: String, answer: FileAnswer) -> Result<FileAnswer, Error> {
    if answer.changed {
        return Err(Error::Changed);
    }
    if let Some(none) = answer.no_file {
        return Err(Error::NoFile(NoFile { machine, ..none }));
    }
    if !answer.error.is_empty() {
        return Err(Error::Other(format!("{machine}: {}", answer.error)));
    }
    Ok(answer)
}

pub(super) async fn next_answer(
    from: &mut (impl tokio::io::AsyncBufRead + Unpin),
) -> Result<FileAnswer, Error> {
    let mut line = Vec::new();
    let read = from.read_until(b'\n', &mut line).await;
    read.map_err(|err| Error::Unreachable(err.to_string()))?;
    if line.last() != Some(&b'\n') {
        return Err(Error::Unreachable("EOF".into()));
    }
    serde_json::from_slice(&line).map_err(other)
}

pub(super) async fn write_answer(to: &BulkStream, answer: &FileAnswer) -> Result<(), Error> {
    let line = golang::json(answer).map_err(other)? + "\n";
    to.write(line.as_bytes()).await.map_err(other)
}

struct OutpostFile {
    d: Weak<Daemon>,
    host: String,
    read: FileRead,
    info: Info,
}

impl File for OutpostFile {
    fn info(&self) -> &Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        Box::pin(async move {
            let d = self.d.upgrade().ok_or(Error::CutShort)?;
            let read = FileRead {
                version: self.info.version.clone(),
                from,
                length,
                ..self.read.clone()
            };
            let (_, content) = d.read_on_outpost(ctx, &self.host, read).await?;
            Ok(content)
        })
    }
}
