use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_documents::livedoc::{Author, AuthorKind, Collab, Document};
use attn_foundation::sessionref;
use attn_rt::files;
use attn_rt::golang::filepath;
use attn_rt::golang::text::to_lower;
use parking_lot::Mutex;

use super::doc_backing::DocBacking;
use super::live_doc::{Actor, Borrowed, LiveDoc};
use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;

const FORGET_TIMER: &str = "live-doc-forget";
// Go's receipt: a rename's two halves reach the watcher at most one watch window (400 ms) apart, and a sync can apply them
// in separate passes. Only a deletion waits this long.
const FORGET_DELAY: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct CollabEntry {
    backing: DocBacking,
    collab: Collab,
}

struct Open {
    doc: LiveDoc,
    backing: DocBacking,
    members: HashMap<String, Arc<WsClient>>,
    joined: usize,
    holds: usize,
    closing: bool,
}

#[derive(Default)]
struct Registry {
    by_path: HashMap<String, String>,
    by_id: HashMap<String, Open>,
    opened: usize,
    collabs: HashMap<String, CollabEntry>,
    collab_generation: u64,
    collabs_hydrated: bool,
    collab_touched: HashSet<String>,
}

struct Gone {
    root: String,
    under: String,
    written: String,
    due: SystemTime,
}

#[derive(Default)]
struct Waiting {
    by_path: HashMap<String, Gone>,
    armed: bool,
}

#[derive(Default)]
pub struct LiveDocs {
    registry: Mutex<Registry>,
    gone: Mutex<Waiting>,
}

/// Who holds a document open: a client, by the id it has in the document, or the daemon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Holder {
    Client(String),
    Daemon,
}

impl Registry {
    fn at(&self, path: &str) -> Option<&Open> {
        self.by_id.get(self.by_path.get(path)?)
    }

    fn touch_collab(&mut self, key: &str) {
        self.collab_generation += 1;
        if !self.collabs_hydrated {
            self.collab_touched.insert(key.to_owned());
        }
    }

    fn remove(&mut self, id: &str) {
        if self.by_id.remove(id).is_some() {
            self.by_path.retain(|_, open| open != id);
        }
    }
}

impl LiveDocs {
    pub fn count(&self) -> usize {
        self.registry.lock().by_id.len()
    }

    pub fn members(&self, id: &str) -> HashMap<String, Arc<WsClient>> {
        let registry = self.registry.lock();
        let open = registry.by_id.get(id);
        open.map(|open| open.members.clone()).unwrap_or_default()
    }

    pub fn member(&self, id: &str, client_id: &str) -> Option<Arc<WsClient>> {
        let registry = self.registry.lock();
        registry.by_id.get(id)?.members.get(client_id).cloned()
    }

    pub fn member_doc(&self, conn: &Arc<WsClient>, id: &str, client_id: &str) -> Option<LiveDoc> {
        let registry = self.registry.lock();
        let open = registry.by_id.get(id)?;
        let member = open.members.get(client_id)?;
        Arc::ptr_eq(member, conn).then(|| open.doc.clone())
    }

    /// `member_doc`, held open for the caller to release.
    pub fn hold_member_doc(
        &self,
        conn: &Arc<WsClient>,
        id: &str,
        client_id: &str,
    ) -> Option<LiveDoc> {
        let mut registry = self.registry.lock();
        let open = registry.by_id.get_mut(id).filter(|open| !open.closing)?;
        if !Arc::ptr_eq(open.members.get(client_id)?, conn) {
            return None;
        }
        open.holds += 1;
        Some(open.doc.clone())
    }

    /// The document at this path unless it closes.
    pub fn open_at(&self, path: &str) -> Option<LiveDoc> {
        let registry = self.registry.lock();
        let open = registry.at(path).filter(|open| !open.closing)?;
        Some(open.doc.clone())
    }

    fn is_open(&self, path: &str) -> bool {
        self.registry.lock().by_path.contains_key(path)
    }

    /// Says whether that was the last holder, or nothing for one that holds the document no more.
    pub fn forget(&self, id: &str, holder: &Holder) -> Option<bool> {
        let mut registry = self.registry.lock();
        let open = registry.by_id.get_mut(id)?;
        match holder {
            Holder::Client(client_id) => drop(open.members.remove(client_id)?),
            Holder::Daemon => open.holds -= 1,
        }
        open.closing = open.members.is_empty() && open.holds == 0;
        Some(open.closing)
    }

    pub fn remove(&self, id: &str) {
        self.registry.lock().remove(id);
    }

    /// Takes the document out and answers with the clients that had it open.
    pub fn take_out(&self, id: &str) -> HashMap<String, Arc<WsClient>> {
        let mut registry = self.registry.lock();
        let open = registry.by_id.get_mut(id);
        let members = open.map(|open| std::mem::take(&mut open.members));
        registry.remove(id);
        members.unwrap_or_default()
    }

    pub fn move_to(&self, id: &str, old_key: &str, next: &DocBacking) {
        let mut registry = self.registry.lock();
        registry.by_path.remove(old_key);
        registry.by_path.insert(next.key(), id.to_owned());
        if let Some(open) = registry.by_id.get_mut(id) {
            open.backing = next.clone();
        }
        drop(registry);
        self.move_collab(old_key, next);
    }

    pub fn rehost(&self, id: &str, old_key: &str, next: &DocBacking) {
        let mut registry = self.registry.lock();
        if registry.by_path.get(old_key).is_some_and(|open| open == id) {
            registry.by_path.remove(old_key);
        }
        registry.by_path.insert(next.key(), id.to_owned());
        if let Some(open) = registry.by_id.get_mut(id) {
            open.backing = next.clone();
        }
    }

    /// Moves the invitations to documents of this machine, and answers with those of its documents that are open.
    fn rehost_collabs(&self, old: &str, new: &str) -> Vec<LiveDoc> {
        let mut registry = self.registry.lock();
        let collabs = registry.collabs.iter();
        let moved: Vec<(String, DocBacking)> = collabs
            .filter_map(|(key, entry)| Some((key.clone(), entry.backing.rehosted(old, new)?)))
            .collect();
        for (old_key, next) in moved {
            let key = next.key();
            registry.touch_collab(&old_key);
            registry.touch_collab(&key);
            if let Some(mut entry) = registry.collabs.remove(&old_key) {
                entry.backing = next;
                registry.collabs.insert(key, entry);
            }
        }
        let open = registry.by_id.values().filter(|open| !open.closing);
        open.filter(|open| open.backing.rehosted(old, new).is_some())
            .map(|open| open.doc.clone())
            .collect()
    }

    pub fn set_collab(&self, backing: &DocBacking, collab: Option<&Collab>) {
        let mut registry = self.registry.lock();
        let key = backing.key();
        registry.touch_collab(&key);
        match collab.filter(|collab| collab.active) {
            Some(collab) => {
                let entry = CollabEntry {
                    backing: backing.clone(),
                    collab: collab.clone(),
                };
                registry.collabs.insert(key, entry);
            }
            None => drop(registry.collabs.remove(&key)),
        }
    }

    pub fn set_collab_if_generation(
        &self,
        backing: &DocBacking,
        collab: Option<&Collab>,
        generation: u64,
    ) {
        let mut registry = self.registry.lock();
        if registry.collab_generation != generation {
            return;
        }
        if let Some(collab) = collab.filter(|collab| collab.active) {
            let entry = CollabEntry {
                backing: backing.clone(),
                collab: collab.clone(),
            };
            registry.collabs.insert(backing.key(), entry);
        }
    }

    pub fn delete_collab(&self, key: &str) {
        let mut registry = self.registry.lock();
        registry.touch_collab(key);
        registry.collabs.remove(key);
    }

    pub fn move_collab(&self, old_key: &str, backing: &DocBacking) {
        let mut registry = self.registry.lock();
        let key = backing.key();
        registry.touch_collab(old_key);
        registry.touch_collab(&key);
        if let Some(mut entry) = registry.collabs.remove(old_key) {
            entry.backing = backing.clone();
            registry.collabs.insert(key, entry);
        }
    }

    pub fn is_collabs_hydrated(&self) -> bool {
        self.registry.lock().collabs_hydrated
    }

    pub fn finish_collab_hydrate(&self, found: Vec<(DocBacking, Collab)>) {
        let mut registry = self.registry.lock();
        if registry.collabs_hydrated {
            return;
        }
        for (backing, collab) in found {
            let key = backing.key();
            if !registry.collab_touched.contains(&key) {
                registry
                    .collabs
                    .insert(key, CollabEntry { backing, collab });
            }
        }
        registry.collabs_hydrated = true;
        registry.collab_touched = HashSet::new();
    }

    pub fn collab_for(&self, key: &str) -> (Option<Collab>, u64) {
        let registry = self.registry.lock();
        let collab = registry.collabs.get(key).map(|entry| entry.collab.clone());
        (collab, registry.collab_generation)
    }

    pub fn find_collabs_for_session(
        &self,
        profile_id: &str,
        session_id: &str,
        path: &str,
    ) -> Vec<DocBacking> {
        let path = filepath::clean(path.trim());
        let registry = self.registry.lock();
        let entries = registry.collabs.values();
        entries
            .filter(|entry| collab_includes(&entry.collab, profile_id, session_id))
            .map(|entry| &entry.backing)
            .filter(|backing| {
                backing.path() == path || backing.host().is_empty() && backing.display() == path
            })
            .cloned()
            .collect()
    }
}

pub const LEFT_PROFILE: &str = "this client left the profile of the document";

/// A client that asked for a document while it showed the profile.
#[derive(Clone, Copy)]
pub struct Opening<'a> {
    pub client: &'a Arc<WsClient>,
    pub profile_id: &'a str,
}

impl Opening<'_> {
    /// Whether the client let go of its documents already, so that nothing would take it out of one it joins now.
    pub fn is_over(self) -> bool {
        self.client.gone.is_cancelled() || !shows(self.client, self.profile_id)
    }
}

pub fn shows(client: &WsClient, profile_id: &str) -> bool {
    client.is_trusted() || client.selected_profile() == profile_id
}

pub fn collab_includes(collab: &Collab, profile_id: &str, session_id: &str) -> bool {
    let of_session = |author: &Author| author.session_id == session_id;
    collab.active
        && !session_id.is_empty()
        && collab.profile_id == profile_id
        && collab.collaborators.iter().any(of_session)
}

fn is_under(path: &str, dir: &str) -> bool {
    let rest = path.strip_prefix(dir);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

fn is_under_any(path: &str, dirs: &[String]) -> bool {
    dirs.iter().any(|dir| is_under(path, dir))
}

fn absolute(root: &str, rels: &[String]) -> Vec<String> {
    rels.iter()
        .map(|rel| filepath::join(&[root, rel]))
        .collect()
}

async fn is_missing(path: &str) -> bool {
    let path = path.to_owned();
    files::outside(move |fs| {
        fs.metadata(path)
            .is_err_and(|err| err.kind() == std::io::ErrorKind::NotFound)
    })
    .await
}

impl Daemon {
    #[expect(dead_code, reason = "no outpost is reached yet")]
    pub async fn rekey_live_docs_host(&self, old: &str, new: &str) {
        for doc in self.open_documents.live.rehost_collabs(old, new) {
            let (old, new) = (old.to_owned(), new.to_owned());
            doc.post(move |actor| Box::pin(async move { actor.rehost(&old, &new) }))
                .await;
        }
    }

    pub async fn acquire_live_doc(
        self: &Arc<Self>,
        backing: &DocBacking,
        client: Option<Opening<'_>>,
        create: bool,
    ) -> Option<(LiveDoc, Holder)> {
        let key = backing.key();
        loop {
            let (closing, starts, held) = {
                let mut registry = self.open_documents.live.registry.lock();
                if client.is_some_and(|client| client.is_over()) {
                    return None;
                }
                let mut starts = None;
                let id = match registry.by_path.get(&key) {
                    Some(id) => id.clone(),
                    None if !create => return None,
                    None => {
                        registry.opened += 1;
                        let id = format!("ld{}", registry.opened);
                        let (doc, actor) = Actor::new(self, id.clone(), backing.clone());
                        let open = Open {
                            doc,
                            backing: backing.clone(),
                            members: HashMap::new(),
                            joined: 0,
                            holds: 0,
                            closing: false,
                        };
                        registry.by_path.insert(key.clone(), id.clone());
                        registry.by_id.insert(id.clone(), open);
                        starts = Some(actor);
                        id
                    }
                };
                let open = registry.by_id.get_mut(&id)?;
                if open.closing {
                    (Some(open.doc.clone()), None, None)
                } else {
                    let holder = match client {
                        None => {
                            open.holds += 1;
                            Holder::Daemon
                        }
                        Some(Opening { client, .. }) => {
                            open.joined += 1;
                            let client_id = format!("c{}", open.joined);
                            open.members.insert(client_id.clone(), client.clone());
                            Holder::Client(client_id)
                        }
                    };
                    (None, starts, Some((open.doc.clone(), holder)))
                }
            };
            if let Some(doc) = closing {
                doc.closed().await;
                continue;
            }
            if let Some(actor) = starts {
                let id = actor.id().to_owned();
                if !self.life.go("live document", actor.run()) {
                    self.open_documents.live.remove(&id);
                    return None;
                }
            }
            return held;
        }
    }

    pub async fn release_live_doc(&self, doc: &LiveDoc, holder: Holder) {
        if let Some(last) = self.open_documents.live.forget(doc.id(), &holder) {
            doc.post(move |actor| Box::pin(async move { actor.left(&holder, last).await }))
                .await;
        }
    }

    pub async fn drop_live_doc_client(&self, conn: &Arc<WsClient>) {
        let held: Vec<(LiveDoc, Holder)> = {
            let registry = self.open_documents.live.registry.lock();
            let open = registry.by_id.values();
            open.flat_map(|open| {
                let members = open.members.iter();
                members
                    .filter(|(_, member)| Arc::ptr_eq(member, conn))
                    .map(|(client_id, _)| (open.doc.clone(), Holder::Client(client_id.clone())))
            })
            .collect()
        };
        for (doc, holder) in held {
            self.release_live_doc(&doc, holder).await;
        }
    }

    pub async fn notify_live_doc_key(&self, key: &str, content: &str) {
        let Some(doc) = self.open_documents.live.open_at(key) else {
            return;
        };
        let content = content.to_owned();
        doc.post(move |actor| {
            Box::pin(async move {
                if !actor.knows(&content) {
                    actor.write_out_now().await;
                }
            })
        })
        .await;
    }

    pub async fn notify_open_local_live_docs(&self, root: &str, rels: &[String]) {
        if rels.is_empty() {
            return;
        }
        let paths = absolute(root, rels);
        let open: Vec<LiveDoc> = {
            let registry = self.open_documents.live.registry.lock();
            let open = registry.by_id.values();
            open.filter(|open| {
                !open.closing
                    && open.backing.host().is_empty()
                    && is_under_any(&open.backing.key(), &paths)
            })
            .map(|open| open.doc.clone())
            .collect()
        };
        for doc in open {
            doc.write_out_now().await;
        }
    }

    /// Runs the work in the document if it is open and could be loaded.
    pub async fn with_open_live_doc<T: Send + 'static>(
        self: &Arc<Self>,
        backing: &DocBacking,
        work: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, T> + Send + 'static,
    ) -> Option<T> {
        let (doc, holder) = self.acquire_live_doc(backing, None, false).await?;
        let done = doc
            .call(|actor| {
                Box::pin(async move {
                    match actor.load_error() {
                        None => Some(work(actor).await),
                        Some(_) => None,
                    }
                })
            })
            .await;
        self.release_live_doc(&doc, holder).await;
        done.flatten()
    }

    pub async fn replace_live_doc_backing(
        self: &Arc<Self>,
        backing: &DocBacking,
        replace: impl for<'a> FnOnce(&'a Document) -> Borrowed<'a, Result<(), String>> + Send + 'static,
    ) -> Result<(), String> {
        let Some((doc, holder)) = self.acquire_live_doc(backing, None, true).await else {
            return Err("the daemon is stopping".to_owned());
        };
        let replaced = doc
            .call(|actor| {
                Box::pin(async move {
                    if let Some(err) = actor.load_error() {
                        return Err(err.to_owned());
                    }
                    actor.sync_file().await?;
                    replace(actor.document()).await?;
                    actor.discard("document was converted").await;
                    Ok(())
                })
            })
            .await;
        self.release_live_doc(&doc, holder).await;
        replaced.unwrap_or_else(|| Err("the document closed".to_owned()))
    }

    /// Changes the document and answers with what the change does and the hash of the file, or with nothing when it is not
    /// open and `open` does not ask for it. Returns once a document that only this held is closed.
    pub async fn change_live_doc_for_agent<T: Send + 'static, E: From<String> + Send + 'static>(
        self: &Arc<Self>,
        backing: &DocBacking,
        open: bool,
        require_file_sync: bool,
        change: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, Result<T, E>> + Send + 'static,
    ) -> Result<Option<(T, String)>, E> {
        let Some((doc, holder)) = self.acquire_live_doc(backing, None, open).await else {
            return if open {
                Err("the daemon is stopping".to_owned().into())
            } else {
                Ok(None)
            };
        };
        let changed = doc
            .call(move |actor| {
                Box::pin(async move {
                    if let Some(err) = actor.load_error() {
                        return if open {
                            Err(err.to_owned().into())
                        } else {
                            Ok(None)
                        };
                    }
                    let answer = change(actor).await?;
                    if require_file_sync {
                        actor.sync_file().await?;
                    }
                    Ok(Some((answer, actor.file_hash())))
                })
            })
            .await;
        if let Some(last) = self.open_documents.live.forget(doc.id(), &holder) {
            let left = doc
                .post(move |actor| Box::pin(async move { actor.left(&holder, last).await }))
                .await;
            if left && last {
                doc.closed().await;
            }
        }
        changed.unwrap_or_else(|| Err("the daemon is stopping".to_owned().into()))
    }

    pub async fn session_author(&self, id: &str) -> Author {
        let mut author = Author {
            kind: AuthorKind::Agent,
            session_id: id.to_owned(),
            name: sessionref::short(id).to_string(),
            ..Author::default()
        };
        if let Some(session) = self.store.session(id).await {
            author.harness = session.agent;
            let label = session.label.trim();
            if !label.is_empty() {
                author.name = label.to_owned();
            } else if let Some(title) = session.title.filter(|title| !title.is_empty()) {
                author.name = title;
            }
        }
        author
    }

    #[expect(dead_code, reason = "no harness reports an edited file yet")]
    pub async fn live_doc_edited(self: &Arc<Self>, session: &str, path: &str) {
        let ext = to_lower(filepath::ext(path.trim()));
        if ext != ".md" && ext != ".attndoc" {
            return;
        }
        let row = self.store.session(session).await;
        let (host, profile_id) = row.map_or_else(Default::default, |row| {
            (row.host.unwrap_or_default(), row.profile_id)
        });
        let resolved = self.resolve_doc_backing(&profile_id, &host, path, "").await;
        let Ok(backing) = resolved else {
            return;
        };
        let author = self.session_author(session).await;
        let key = backing.key();
        if let Some(open) = self.open_documents.live.open_at(&key)
            && open.report(author.clone()).await
        {
            return;
        }
        let d = self.clone();
        self.life.go("liveDocEdited", async move {
            if !d.store.has_live_doc(&key).await.unwrap_or_default() {
                return;
            }
            if let Some((doc, holder)) = d.acquire_live_doc(&backing, None, true).await {
                doc.report(author).await;
                d.release_live_doc(&doc, holder).await;
            }
        });
    }

    pub async fn live_doc_files_changed(self: &Arc<Self>, root: &str, rels: &[String]) {
        let paths = absolute(root, rels);
        self.live_docs_went(root, &paths).await;
        self.live_docs_arrived(root, &paths).await;
    }

    async fn live_docs_went(self: &Arc<Self>, root: &str, paths: &[String]) {
        let rows = match self.store.live_doc_paths_at(paths).await {
            Ok(rows) => rows,
            Err(err) => {
                self.logf(&format!("live documents: rows at changed paths: {err}"));
                return;
            }
        };
        let open: HashMap<String, LiveDoc> = {
            let registry = self.open_documents.live.registry.lock();
            let open = registry.by_id.values().filter(|open| !open.closing);
            open.filter(|open| open.backing.local_root() == root)
                .map(|open| (open.backing.key(), open.doc.clone()))
                .filter(|(path, _)| is_under_any(path, paths))
                .collect()
        };
        let tracked: HashSet<&String> = rows.iter().chain(open.keys()).collect();
        for path in tracked {
            let doc = open.get(path);
            if !is_missing(path).await {
                if let Some(doc) = doc {
                    doc.write_out_now().await;
                }
                continue;
            }
            if let Some(written) = self.live_doc_written(path, doc).await {
                let covering = paths.iter().find(|changed| is_under(path, changed));
                let gone = Gone {
                    root: root.to_owned(),
                    under: covering.unwrap_or(path).clone(),
                    written,
                    due: self.clock.now() + FORGET_DELAY,
                };
                self.live_doc_waits_for_its_file(path, gone);
            }
        }
    }

    async fn live_doc_written(&self, path: &str, doc: Option<&LiveDoc>) -> Option<String> {
        if let Some(doc) = doc {
            let written = doc.call(|actor| Box::pin(async move { actor.file_text().to_owned() }));
            return Some(written.await.unwrap_or_default());
        }
        let row = self.store.live_doc(path).await.ok()??;
        match Document::read(&row.written) {
            Ok(document) => Some(document.fragment.text),
            Err(err) => {
                self.logf(&format!(
                    "live documents: decode the written text of {path}: {err}"
                ));
                None
            }
        }
    }

    fn live_doc_waits_for_its_file(self: &Arc<Self>, path: &str, gone: Gone) {
        let mut waiting = self.open_documents.live.gone.lock();
        waiting.by_path.insert(path.to_owned(), gone);
        if !waiting.armed {
            waiting.armed = true;
            self.forget_gone_live_docs_after(FORGET_DELAY);
        }
    }

    fn forget_gone_live_docs_after(self: &Arc<Self>, delay: Duration) {
        let d = self.clone();
        let forget = move || Box::pin(async move { d.forget_gone_live_docs().await }) as _;
        self.life
            .after_func(&self.clock, FORGET_TIMER, delay, forget)
            .detach();
    }

    async fn live_docs_arrived(self: &Arc<Self>, root: &str, paths: &[String]) {
        let waiting: HashMap<String, (String, String)> = {
            let gone = self.open_documents.live.gone.lock();
            let of_root = gone.by_path.iter().filter(|(_, gone)| gone.root == root);
            of_root
                .map(|(path, gone)| (path.clone(), (gone.under.clone(), gone.written.clone())))
                .collect()
        };
        for (path, (under, written)) in &waiting {
            for arrived in paths.iter().filter(|path| !waiting.contains_key(*path)) {
                let rest = path.strip_prefix(under.as_str()).unwrap_or(path);
                let to = filepath::join(&[arrived, rest]);
                let read = to.clone();
                let content = files::outside(move |fs| fs.read(read)).await;
                let came_back = content.is_ok_and(|content| content == written.as_bytes());
                if came_back && !self.has_live_doc_at(&to).await {
                    self.follow_live_doc(root, path, &to).await;
                    break;
                }
            }
        }
    }

    async fn has_live_doc_at(&self, path: &str) -> bool {
        self.open_documents.live.is_open(path)
            || !matches!(self.store.live_doc(path).await, Ok(None))
    }

    async fn follow_live_doc(&self, root: &str, from: &str, to: &str) {
        let live = &self.open_documents.live;
        live.gone.lock().by_path.remove(from);
        let failed = |err: String| {
            self.logf(&format!("live documents: follow {from} to {to}: {err}"));
        };
        let rel = filepath::rel(root, to);
        let open = live.registry.lock().at(from).map(|open| open.doc.clone());
        if let Some(doc) = open {
            match rel {
                Ok(rel) => {
                    doc.post(move |actor| Box::pin(async move { actor.move_to(&rel).await }))
                        .await;
                }
                Err(err) => failed(err),
            }
            return;
        }
        if let Err(err) = self.store.move_live_doc(from, to).await {
            failed(err.to_string());
            return;
        }
        match rel {
            Ok(rel) => live.move_collab(from, &DocBacking::in_notebook(root, &rel)),
            Err(_) => live.delete_collab(from),
        }
    }

    async fn forget_gone_live_docs(self: &Arc<Self>) {
        let forget: Vec<String> = {
            let mut waiting = self.open_documents.live.gone.lock();
            let now = self.clock.now();
            let due = waiting.by_path.extract_if(|_, gone| gone.due <= now);
            let forget = due.map(|(path, _)| path).collect();
            let next = waiting.by_path.values().map(|gone| gone.due).min();
            waiting.armed = next.is_some();
            if let Some(next) = next {
                let wait = next.duration_since(now).unwrap_or_default();
                self.forget_gone_live_docs_after(wait);
            }
            forget
        };
        for path in forget {
            if !is_missing(&path).await || self.open_documents.live.is_open(&path) {
                continue;
            }
            match self.store.delete_live_doc(&path).await {
                Ok(()) => self.open_documents.live.delete_collab(&path),
                Err(err) => self.logf(&format!("live documents: delete the row of {path}: {err}")),
            }
        }
    }
}
