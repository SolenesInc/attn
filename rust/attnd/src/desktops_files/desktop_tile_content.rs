//! What the document tiles on the current desktops show: the home keeps each document as its machine last answered it, and
//! sends a client what it does not have yet.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_garden::layouttree::{TILE_KIND_MARKDOWN, TILE_KIND_NOTEBOOK, tile_leaves};
use attn_garden::profiles::{Desktop, Profile};
use attn_links::bridge::{self, Conn};
use attn_links::placement::route_of;
use attn_protocol::{
    Command, DesktopTileContentMessage, ReviewBundle, TileDocument as Answered,
    TileDocumentChangedMessage, TileDocumentReadMessage, TileDocumentVersions,
    TileDocumentsWatchMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;
use attn_rt::receive::PartError;
use parking_lot::Mutex;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::Notify;

use super::tilecontent::TileDocument;
use crate::daemon::websocket::WsClient;
use crate::daemon::{BRIDGE_CALL, Daemon, Features, Step};
use crate::documents::file_document_uri;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::tile_document_changed);
    f.step(Step::RunDesktopTileContent, |d, _| async move {
        let delivering = d.clone();
        d.life.go("runDesktopTileContent", async move {
            delivering.run_desktop_tile_content().await;
        });
        Ok(())
    });
    f.step(Step::TileDocumentsHere, |d, _| async move {
        let watching = d.clone();
        d.life.go("tileDocumentsHere", async move {
            let ctx = watching.life.ctx().clone();
            watching.keep_tile_documents_watched(&ctx, "", None).await;
        });
        Ok(())
    });
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TileKey {
    desktop: String,
    tile: String,
}

/// A tile on a client's current desktop whose document the home sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DocumentTile {
    key: TileKey,
    kind: String,
    profile: String,
    params: String,
}

/// A document as its machine last answered it.
#[derive(Clone, Default)]
struct Held {
    /// Tells it from one that was held for the same document before.
    id: u64,
    version: i64,
    /// The newest version that its machine reported.
    newest: i64,
    reading: bool,
    /// Zero until there is something to show. Each change that a tile shows adds one.
    serial: u64,
    content: String,
    hash: String,
    review: Option<ReviewBundle>,
    err: Option<String>,
    annotations: i64,
}

/// What a client was last sent for a tile.
#[derive(PartialEq)]
enum Delivered {
    Document(TileDocument, u64),
    Unreadable(String),
}

struct Watcher {
    changed: Notify,
    conn: Option<Conn>,
}

#[derive(Default)]
struct Delivery {
    ids: u64,
    documents: HashMap<TileDocument, Held>,
    watching: HashMap<String, Arc<Watcher>>,
    delivered: HashMap<u64, HashMap<TileKey, Delivered>>,
}

/// Whoever needs both locks takes this one before a client's arrangements.
#[derive(Default)]
pub struct DesktopTiles {
    nudge: Notify,
    delivery: Mutex<Delivery>,
}

/// The sessions that set up code navigation, by language, read after the document had the serial.
type Setups = HashMap<TileDocument, (u64, HashMap<String, String>)>;

/// What a delivery could not send without waiting.
#[derive(Default)]
struct Wanting {
    /// Reviews with the serial that they have now, and the repository whose setups they show.
    setups: Vec<(TileDocument, u64, String)>,
    /// Documents that are held from now on, of machines that nobody watches.
    unwatched: Vec<(TileDocument, u64)>,
}

impl Delivery {
    fn signal(&self, host: &str) {
        if let Some(watcher) = self.watching.get(host) {
            watcher.changed.notify_one();
        }
    }

    fn hold(&mut self, document: &TileDocument) -> &mut Held {
        self.ids += 1;
        self.signal(&document.host);
        let held = Held {
            id: self.ids,
            ..Held::default()
        };
        self.documents.entry(document.clone()).or_insert(held)
    }

    fn held_at(
        &mut self,
        host: &str,
        path: &str,
    ) -> impl Iterator<Item = (&TileDocument, &mut Held)> {
        let documents = self.documents.iter_mut();
        documents.filter(move |(document, _)| document.host == host && document.path == path)
    }

    fn fail(&mut self, host: &str, why: &str) {
        for (document, held) in &mut self.documents {
            if document.host == host {
                (held.content, held.hash, held.review) = Default::default();
                held.err = Some(why.into());
                held.serial += 1;
            }
        }
    }
}

fn message_of(
    tile: &DocumentTile,
    document: &TileDocument,
    held: &Held,
    setups: &HashMap<String, String>,
) -> DesktopTileContentMessage {
    let filled = |text: &String| (!text.is_empty()).then(|| text.clone());
    let mut review = held.review.clone();
    for navigation in review.iter_mut().flat_map(|review| &mut review.navigation) {
        if let Some(session) = setups.get(&navigation.language) {
            navigation.setup_session_id = Some(session.as_str().into());
        }
    }
    DesktopTileContentMessage {
        desktop_id: tile.key.desktop.clone(),
        tile_id: tile.key.tile.clone(),
        tile_kind: tile.kind.clone(),
        path: document.path.clone(),
        content: held.content.clone(),
        review,
        hash: filled(&held.hash),
        host: filled(&document.host),
        error: held.err.clone(),
        annotations_generation: Some(held.annotations).filter(|generation| *generation > 0),
        ..DesktopTileContentMessage::default()
    }
}

impl Daemon {
    pub fn nudge_desktop_tile_content(&self) {
        self.desktops_files.desktop_tiles.nudge.notify_one();
    }

    async fn run_desktop_tile_content(self: Arc<Self>) {
        loop {
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                () = self.desktops_files.desktop_tiles.nudge.notified() => {}
            }
            self.deliver_desktop_tile_content().await;
        }
    }

    pub fn document_tiles_on_current_desktop(
        &self,
        profile: &Profile,
        desktops: &[Desktop],
    ) -> Vec<DocumentTile> {
        let mut current = desktops.iter();
        let current = current.find(|desktop| desktop.id == profile.current_desktop_id);
        let Some(desktop) = current else {
            return Vec::new();
        };
        let tiles = tile_leaves(&desktop.tree).into_iter();
        let tiles = tiles.map(|leaf| DocumentTile {
            key: TileKey {
                desktop: desktop.id.clone(),
                tile: leaf.tile_id,
            },
            kind: leaf.tile_kind,
            profile: profile.id.clone(),
            params: leaf.tile_params,
        });
        tiles
            .filter(|tile| self.shows_delivered_document(tile))
            .collect()
    }

    fn shows_delivered_document(&self, tile: &DocumentTile) -> bool {
        match tile.kind.as_str() {
            TILE_KIND_MARKDOWN => !tile.params.trim().is_empty(),
            TILE_KIND_NOTEBOOK => self
                .editor_tile_document(&tile.profile, &tile.params)
                .is_some(),
            _ => false,
        }
    }

    fn document_of(&self, tile: &DocumentTile) -> Result<TileDocument, String> {
        if tile.kind == TILE_KIND_NOTEBOOK
            && let Some(document) = self.editor_tile_document(&tile.profile, &tile.params)
        {
            return Ok(document);
        }
        let document = self.file_tile_document(&tile.params)?;
        Ok(TileDocument {
            profile_id: tile.profile.clone(),
            ..document
        })
    }

    /// Tells the tiles of a document that its annotations changed.
    pub fn annotations_changed(&self, host: &str, path: &str, generation: i64) {
        let host = self.machine_for(host).outpost().to_owned();
        let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
        for (_, held) in delivery.held_at(&host, path) {
            if held.serial > 0 {
                held.annotations = generation;
                held.serial += 1;
            }
        }
        drop(delivery);
        self.nudge_desktop_tile_content();
    }

    pub(super) async fn deliver_desktop_tile_content(self: &Arc<Self>) {
        let mut setups = Setups::new();
        loop {
            let wanting = self.deliver_what_is_held(&setups);
            if wanting.setups.is_empty() && wanting.unwatched.is_empty() {
                return;
            }
            for (document, id) in wanting.unwatched {
                if let Err(err) = self.outpost_conn(&document.host).await {
                    let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
                    if delivery.watching.contains_key(&document.host) {
                        continue;
                    }
                    if let Some(held) = delivery.documents.get_mut(&document)
                        && held.id == id
                    {
                        held.err = Some(err.to_string());
                        held.serial += 1;
                    }
                }
            }
            for (document, serial, repository) in wanting.setups {
                let host = self.machine_for(&document.host).id().to_owned();
                let read = self.store.code_nav_setups(&host, &repository).await;
                let found = read.unwrap_or_else(|err| {
                    self.logf(&format!("code navigation setups of {repository}: {err}"));
                    HashMap::default()
                });
                setups.insert(document, (serial, found));
            }
        }
    }

    fn deliver_what_is_held(&self, setups: &Setups) -> Wanting {
        let mut wanting = Wanting::default();
        let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
        #[expect(
            clippy::disallowed_methods,
            reason = "each client gets the documents that the current desktop of its own profile shows"
        )]
        let clients = self.hub.clients();
        let mut shown = HashSet::new();
        for client in &clients {
            self.deliver_to_client(&mut delivery, client, setups, &mut shown, &mut wanting);
        }
        let connected: HashSet<u64> = clients.iter().map(|client| client.id).collect();
        let Delivery {
            documents,
            watching,
            delivered,
            ..
        } = &mut *delivery;
        delivered.retain(|client, _| connected.contains(client));
        documents.retain(|document, _| {
            let keeps = shown.contains(document);
            if !keeps && let Some(watcher) = watching.get(&document.host) {
                watcher.changed.notify_one();
            }
            keeps
        });
        for tiles in delivered.values_mut() {
            tiles.retain(|_, was| match was {
                Delivered::Document(document, _) => documents.contains_key(document),
                Delivered::Unreadable(_) => true,
            });
        }
        wanting
    }

    fn deliver_to_client(
        &self,
        delivery: &mut Delivery,
        client: &Arc<WsClient>,
        setups: &Setups,
        shown: &mut HashSet<TileDocument>,
        wanting: &mut Wanting,
    ) {
        let arrangements = client.arrangements.lock();
        let mut delivered = delivery.delivered.remove(&client.id).unwrap_or_default();
        delivered.retain(|key, _| arrangements.shown.iter().any(|tile| tile.key == *key));
        for tile in &arrangements.shown {
            let (want, message) = match self.document_of(tile) {
                Err(err) => {
                    let message = DesktopTileContentMessage {
                        desktop_id: tile.key.desktop.clone(),
                        tile_id: tile.key.tile.clone(),
                        tile_kind: tile.kind.clone(),
                        error: Some(err.clone()),
                        ..DesktopTileContentMessage::default()
                    };
                    let want = Delivered::Unreadable(err);
                    if delivered.get(&tile.key) == Some(&want) {
                        continue;
                    }
                    (want, message)
                }
                Ok(document) => {
                    if !delivery.documents.contains_key(&document) {
                        let id = delivery.hold(&document).id;
                        let host = &document.host;
                        if !host.is_empty() && !delivery.watching.contains_key(host) {
                            wanting.unwatched.push((document.clone(), id));
                        }
                    }
                    let held = &delivery.documents[&document];
                    shown.insert(document.clone());
                    let want = Delivered::Document(document.clone(), held.serial);
                    if held.serial == 0 || delivered.get(&tile.key) == Some(&want) {
                        continue;
                    }
                    let review = held.review.as_ref();
                    let review = review.filter(|review| !review.navigation.is_empty());
                    let none = HashMap::new();
                    let setups = match (review, setups.get(&document)) {
                        (None, _) => &none,
                        (Some(_), Some((serial, setups))) if *serial == held.serial => setups,
                        (Some(review), _) => {
                            let repository = review.repository.clone();
                            wanting.setups.push((document, held.serial, repository));
                            continue;
                        }
                    };
                    (want, message_of(tile, &document, held, setups))
                }
            };
            if self.send_to_client(client, &message) {
                delivered.insert(tile.key.clone(), want);
            }
        }
        if !delivered.is_empty() {
            delivery.delivered.insert(client.id, delivered);
        }
    }

    /// Tells the machine which of its documents tiles show, until the context ends, and has it answer their versions.
    pub async fn keep_tile_documents_watched(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        conn: Option<Conn>,
    ) {
        let watcher = Arc::new(Watcher {
            changed: Notify::new(),
            conn,
        });
        {
            let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
            let delivery = &mut *delivery;
            delivery.watching.insert(host.into(), watcher.clone());
            for (document, held) in &mut delivery.documents {
                if document.host == host {
                    delivery.ids += 1;
                    held.id = delivery.ids;
                    (held.version, held.newest, held.reading) = (0, 0, false);
                }
            }
        }
        self.nudge_desktop_tile_content();
        self.watch_tile_documents_of(ctx, host, &watcher).await;
        let unreachable = match host {
            "" => String::new(),
            host => format!("{} is unreachable", self.outpost_name(host).await),
        };
        let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
        let current = delivery.watching.get(host);
        if current.is_some_and(|current| Arc::ptr_eq(current, &watcher)) {
            delivery.watching.remove(host);
            if !host.is_empty() && !self.life.ended() {
                delivery.fail(host, &unreachable);
            }
        }
        drop(delivery);
        self.nudge_desktop_tile_content();
    }

    async fn watch_tile_documents_of(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        host: &str,
        watcher: &Watcher,
    ) {
        loop {
            let documents: HashSet<String> = {
                let delivery = self.desktops_files.desktop_tiles.delivery.lock();
                let documents = delivery.documents.keys();
                let documents = documents.filter(|document| document.host == host);
                documents.map(|document| document.path.clone()).collect()
            };
            let message = TileDocumentsWatchMessage {
                documents: documents.into_iter().collect(),
                host: (!host.is_empty()).then(|| host.into()),
                ..TileDocumentsWatchMessage::default()
            };
            let conn = watcher.conn.as_ref();
            let answer = self.call_tile_documents::<_, TileDocumentVersions>(ctx, conn, message);
            let answer = answer.await;
            if ctx.err().is_some() {
                return;
            }
            match answer {
                Ok(answer) => {
                    for document in answer.documents {
                        self.tile_document_reported(host, &document.path, document.version);
                    }
                }
                Err(err) => {
                    self.logf(&format!("tile documents on {host:?}: {err}"));
                    let why = self.tile_document_error(host, &err).await;
                    let tiles = &self.desktops_files.desktop_tiles;
                    tiles.delivery.lock().fail(host, &why);
                    self.nudge_desktop_tile_content();
                }
            }
            if ctx.wait(watcher.changed.notified()).await.is_err() {
                return;
            }
        }
    }

    async fn call_tile_documents<M, R>(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: Option<&Conn>,
        message: M,
    ) -> Result<R, PartError>
    where
        M: Command + Serialize + Send + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        let Some(conn) = conn else {
            return self.call(ctx, message).await;
        };
        let route = route_of(M::CMD, &serde_json::to_value(&message)?);
        let answer = conn.call(ctx, BRIDGE_CALL, &message, &route).await?;
        Ok(serde_json::from_str(answer.text())?)
    }

    /// Shows what a save has just written, without reading it back.
    pub fn record_written_tile_document(
        self: &Arc<Self>,
        host: &str,
        path: &str,
        profile: &str,
        content: &str,
        hash: &str,
        version: i64,
    ) {
        if version <= 0 {
            return;
        }
        let mut shows = false;
        let mut stale = Vec::new();
        let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
        for (document, held) in delivery.held_at(host, path) {
            held.newest = held.newest.max(version);
            if document.profile_id != profile {
                stale.push(document.clone());
            } else if !held.reading && version > held.version {
                held.version = version;
                held.content = content.into();
                held.hash = hash.into();
                (held.review, held.err) = Default::default();
                held.serial += 1;
                shows = true;
            }
        }
        for document in stale {
            self.read_stale_tile_document(&mut delivery, &document);
        }
        drop(delivery);
        if shows {
            self.nudge_desktop_tile_content();
        }
    }

    async fn tile_document_changed(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: TileDocumentChangedMessage,
    ) -> Result<Value, PartError> {
        self.tile_document_reported(&self.origin_host(&ctx), &msg.path, msg.version);
        Ok(json!({}))
    }

    pub(super) fn tile_document_reported(self: &Arc<Self>, host: &str, path: &str, version: i64) {
        let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
        let mut reported = Vec::new();
        for (document, held) in delivery.held_at(host, path) {
            held.newest = held.newest.max(version);
            reported.push(document.clone());
        }
        for document in reported {
            self.read_stale_tile_document(&mut delivery, &document);
        }
    }

    /// Reads the document unless what is held is the newest, or is being read. That read looks again when it ends.
    fn read_stale_tile_document(
        self: &Arc<Self>,
        delivery: &mut Delivery,
        document: &TileDocument,
    ) {
        let Some(held) = delivery.documents.get_mut(document) else {
            return;
        };
        if held.reading || held.newest <= held.version {
            return;
        }
        held.reading = true;
        let (id, target) = (held.id, held.newest);
        let watcher = delivery.watching.get(&document.host).cloned();
        let (d, document) = (self.clone(), document.clone());
        self.go_held("readTileDocument", |_| async move {
            let conn = watcher.as_ref().and_then(|watcher| watcher.conn.as_ref());
            d.read_held_tile_document(document, conn, id, target).await;
        });
    }

    async fn read_held_tile_document(
        self: &Arc<Self>,
        document: TileDocument,
        conn: Option<&Conn>,
        id: u64,
        target: i64,
    ) {
        let message = TileDocumentReadMessage {
            path: document.path.clone(),
            profile_id: document.profile_id.clone(),
            host: (!document.host.is_empty()).then(|| document.host.clone()),
            editor: document.editor.then_some(true),
            ..TileDocumentReadMessage::default()
        };
        let read = self.call_tile_documents::<_, Answered>(self.life.ctx(), conn, message);
        let (answer, err) = match read.await {
            Ok(mut answer) => {
                let err = answer.error.take();
                (answer, err)
            }
            Err(err) => {
                let err = self.tile_document_error(&document.host, &err).await;
                (Answered::default(), Some(err))
            }
        };
        let readable = err.is_none().then(|| answer.content.clone());
        {
            let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
            if let Some(held) = delivery.documents.get_mut(&document)
                && held.id == id
            {
                held.reading = false;
                held.version = target.max(answer.version);
                held.content = answer.content;
                held.hash = answer.hash.unwrap_or_default();
                held.review = answer.review;
                held.err = err;
                held.serial += 1;
                self.read_stale_tile_document(&mut delivery, &document);
            }
        }
        if let Some(content) = readable {
            let key = match document.host.is_empty() {
                true => filepath::clean(&document.path),
                false => file_document_uri(&document.host, &document.path),
            };
            self.notify_live_doc_key(&key, &content).await;
        }
        self.deliver_desktop_tile_content().await;
    }

    pub async fn tile_document_error(&self, host: &str, err: &PartError) -> String {
        let rejected = err.downcast_ref::<bridge::Error>();
        match rejected.and_then(bridge::Error::call_rejected) {
            Some(rejected) if !host.is_empty() => {
                format!("{}: {}", self.outpost_name(host).await, rejected.reason)
            }
            _ => err.to_string(),
        }
    }

    /// Shows the reviews of the repository again, whose setups changed.
    pub(super) fn reviews_of_repository_changed(&self, host: &str, repository: &str) {
        let mut delivery = self.desktops_files.desktop_tiles.delivery.lock();
        for (document, held) in &mut delivery.documents {
            let review = held.review.as_ref();
            let shows = review.is_some_and(|review| review.repository == repository);
            if document.host == host && held.serial > 0 && shows {
                held.serial += 1;
            }
        }
        drop(delivery);
        self.nudge_desktop_tile_content();
    }
}
