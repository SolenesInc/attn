//! The documents that tiles show from this machine: seeing them change, reading them and saving them.

use std::collections::HashMap;
use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::sync::Arc;
use std::time::Duration;

use attn_asks::review::{is_review, stop_files};
use attn_documents::files::{self as held, Error};
use attn_documents::fsdoc::Written;
use attn_documents::{fsdoc, notebook};
use attn_garden::crew::HOMES_DIR_NAME;
use attn_protocol::{
    Command, TileDocument, TileDocumentChangedMessage, TileDocumentReadMessage,
    TileDocumentReadResultMessage, TileDocumentVersion, TileDocumentVersions,
    TileDocumentWriteMessage, TileDocumentWriteResultMessage, TileDocumentsWatchMessage,
};
use attn_rt::CancelCtx;
use attn_rt::files::{Fs, outside};
use attn_rt::golang::{self, filepath};
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::Notify;

use super::files::{path_under, resolves_under};
use super::fs::of_shown_profile;
use crate::daemon::{Daemon, Features, Step, canonicalize_for_comparison, normalize_external_root};

const TILE_DOCUMENT_POLL_TIMER: &str = "tile-document-poll";
// Go's own numbers.
const POLL_INTERVAL: Duration = Duration::from_millis(750);
const HASH_INTERVAL: Duration = Duration::from_secs(5);
pub(super) const MAX_MARKDOWN_BYTES: u64 = 1 << 20;

const DOCUMENT_OF_NO_PROFILE: &str =
    "attn reads and saves a document only for a profile, and this request names none";

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::tile_document_read,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::tile_document_write,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.machine(false, Daemon::watch_tile_documents);
    f.commands.machine(true, Daemon::read_tile_document);
    f.commands.machine(false, Daemon::write_tile_document);
    f.step(Step::RunTileDocumentWatcher, |d, _| async move {
        let watching = d.clone();
        d.life.go("runTileDocumentWatcher", async move {
            watching.run_tile_document_watcher().await;
        });
        Ok(())
    });
}

/// What tells one state of a file from another. The times are the clock's own, not of day.
#[derive(Clone, Default)]
struct ContentSig {
    modified: (i64, i64),
    size: u64,
    missing: bool,
    hash: Option<String>,
    hashed_at: Duration,
}

impl ContentSig {
    fn of(fs: &Fs, path: &str) -> ContentSig {
        match fs.metadata(path) {
            Ok(info) => ContentSig {
                modified: (info.mtime(), info.mtime_nsec()),
                size: info.size(),
                ..ContentSig::default()
            },
            Err(_) => ContentSig {
                missing: true,
                ..ContentSig::default()
            },
        }
    }

    fn hashed(fs: &Fs, path: &str, now: Duration) -> ContentSig {
        ContentSig::of(fs, path).with_hash(fs, path, now)
    }

    fn with_hash(self, fs: &Fs, path: &str, now: Duration) -> ContentSig {
        let content = read_text_file(fs, path, fsdoc::MAX_FILE_SIZE);
        ContentSig {
            hash: content.ok().map(|content| notebook::hash(&content)),
            hashed_at: now,
            ..self
        }
    }

    fn is_stat_of(&self, other: &ContentSig) -> bool {
        (self.modified, self.size, self.missing) == (other.modified, other.size, other.missing)
    }

    fn is_content_of(&self, other: &ContentSig) -> bool {
        self.is_stat_of(other) && self.hash == other.hash
    }

    /// Whether the file is another one than when it was last seen.
    fn observe(&mut self, fs: &Fs, path: &str, now: Duration) -> bool {
        let current = ContentSig::of(fs, path);
        if !current.is_stat_of(self) {
            *self = current.with_hash(fs, path, now);
            return true;
        }
        if now.saturating_sub(self.hashed_at) < HASH_INTERVAL {
            return false;
        }
        let next = current.with_hash(fs, path, now);
        let differs = next.hash != self.hash;
        *self = next;
        differs
    }
}

#[derive(Default)]
struct WatchedDocument {
    sig: ContentSig,
    /// The files that a review shows parts of.
    shown: HashMap<String, ContentSig>,
    version: i64,
}

impl WatchedDocument {
    fn watch_shown(&mut self, fs: &Fs, path: &str, now: Duration) {
        self.shown.clear();
        let Ok(content) = read_text_file(fs, path, MAX_MARKDOWN_BYTES) else {
            return;
        };
        let content = golang::tolerant_text(&content);
        if is_review(&content) {
            let shown = stop_files(&content).into_iter();
            let shown = shown.map(|file| (file.clone(), ContentSig::hashed(fs, &file, now)));
            self.shown = shown.collect();
        }
    }

    fn observe(&mut self, fs: &Fs, path: &str, now: Duration) -> bool {
        let mut differs = self.sig.observe(fs, path, now);
        for (file, sig) in &mut self.shown {
            differs |= sig.observe(fs, file, now);
        }
        if differs {
            self.watch_shown(fs, path, now);
        }
        differs
    }
}

#[derive(Default)]
struct WatchedDocuments {
    versions: i64,
    by_path: HashMap<String, WatchedDocument>,
}

impl WatchedDocuments {
    fn next_version(&mut self) -> i64 {
        self.versions += 1;
        self.versions
    }

    /// Watches these documents alone. Answers those that were watched before.
    fn list(&mut self, fs: &Fs, documents: Vec<String>, now: Duration) -> Vec<String> {
        let mut listed = HashMap::with_capacity(documents.len());
        for path in documents {
            let known = self.by_path.remove(&path).or_else(|| listed.remove(&path));
            let document = known.unwrap_or_else(|| {
                let mut document = WatchedDocument {
                    sig: ContentSig::hashed(fs, &path, now),
                    version: self.next_version(),
                    ..WatchedDocument::default()
                };
                document.watch_shown(fs, &path, now);
                document
            });
            listed.insert(path, document);
        }
        let unlisted = std::mem::replace(&mut self.by_path, listed);
        unlisted.into_keys().collect()
    }

    fn observe(&mut self, fs: &Fs, now: Duration) -> Vec<TileDocumentVersion> {
        let mut changed = Vec::new();
        for (path, document) in &mut self.by_path {
            if document.observe(fs, path, now) {
                self.versions += 1;
                document.version = self.versions;
                changed.push(TileDocumentVersion {
                    path: path.clone(),
                    version: self.versions,
                });
            }
        }
        changed
    }

    fn bump(&mut self, paths: &[String]) -> Vec<TileDocumentVersion> {
        let mut changed = Vec::new();
        for path in paths {
            if let Some(document) = self.by_path.get_mut(path) {
                self.versions += 1;
                document.version = self.versions;
                changed.push(TileDocumentVersion {
                    path: path.clone(),
                    version: self.versions,
                });
            }
        }
        changed
    }

    /// The version that a write by attn itself made, or the change to report when tiles must read the document again.
    fn record_written(
        &mut self,
        fs: &Fs,
        path: &str,
        written: ContentSig,
        is_review: bool,
        now: Duration,
    ) -> BumpedWritten {
        let Some(document) = self.by_path.get_mut(path) else {
            return BumpedWritten::default();
        };
        let resolves = is_review || !document.shown.is_empty();
        if document.sig.is_content_of(&written) {
            return match resolves {
                true => BumpedWritten::default(),
                false => BumpedWritten::Version(document.version),
            };
        }
        document.sig = written;
        self.versions += 1;
        document.version = self.versions;
        if !resolves {
            return BumpedWritten::Version(document.version);
        }
        document.watch_shown(fs, path, now);
        BumpedWritten::Changed(TileDocumentVersion {
            path: path.into(),
            version: self.versions,
        })
    }
}

#[derive(Default)]
enum BumpedWritten {
    #[default]
    Known,
    Version(i64),
    Changed(TileDocumentVersion),
}

/// The documents that the home's tiles show from here. The lock is held while the files are read, as in Go, by the thread
/// that reads them.
#[derive(Default)]
pub struct TileDocumentWatch {
    documents: Arc<tokio::sync::Mutex<WatchedDocuments>>,
    wake: Notify,
}

impl TileDocumentWatch {
    async fn with_files<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Fs, &mut WatchedDocuments) -> T + Send + 'static,
    ) -> T {
        let mut documents = self.documents.clone().lock_owned().await;
        outside(move |fs| work(fs, &mut documents)).await
    }

    /// Zero for a document that no tile shows.
    pub async fn version(&self, path: &str) -> i64 {
        let documents = self.documents.lock().await;
        documents
            .by_path
            .get(path)
            .map_or(0, |document| document.version)
    }

    pub async fn bump(&self, paths: &[String]) -> Vec<TileDocumentVersion> {
        self.documents.lock().await.bump(paths)
    }

    pub async fn bump_all(&self) -> Vec<TileDocumentVersion> {
        let mut documents = self.documents.lock().await;
        let paths: Vec<String> = documents.by_path.keys().cloned().collect();
        documents.bump(&paths)
    }

    async fn is_idle(&self) -> bool {
        self.documents.lock().await.by_path.is_empty()
    }

    async fn bump_written(
        &self,
        path: &str,
        text: &str,
        hash: &str,
        now: Duration,
    ) -> BumpedWritten {
        if self.version(path).await == 0 {
            return BumpedWritten::default();
        }
        let named = path.to_owned();
        let mut sig = outside(move |fs| ContentSig::of(fs, &named)).await;
        if !sig.missing {
            sig.hash = Some(match hash {
                "" => notebook::hash(text.as_bytes()),
                hash => hash.into(),
            });
            sig.hashed_at = now;
        }
        let (path, is_review) = (path.to_owned(), is_review(text));
        self.with_files(move |fs, documents| {
            documents.record_written(fs, &path, sig, is_review, now)
        })
        .await
    }
}

/// Without waiting for a pipe that nobody writes to.
pub(super) fn read_text_file(fs: &Fs, path: &str, limit: u64) -> Result<Vec<u8>, String> {
    if path.trim().is_empty() {
        return Err("no file is associated with this tile".into());
    }
    let mut how = OpenOptions::new();
    how.read(true).custom_flags(libc::O_NONBLOCK);
    let mut file = fs.open(&how, path).map_err(|err| match err.kind() {
        std::io::ErrorKind::NotFound => format!("file not found: {path}"),
        _ => format!("open {path}: {}", golang::text::os_error(&err)),
    })?;
    let failed = |err| format!("read {path}: {}", golang::text::os_error(&err));
    let info = file.metadata().map_err(failed)?;
    if !info.is_file() {
        return Err(format!("not a regular file: {path}"));
    }
    if info.len() > limit {
        return Err(format!(
            "file is too large to preview ({} bytes, max {limit})",
            info.len()
        ));
    }
    let mut content = Vec::new();
    let read = file.by_ref().take(limit + 1).read_to_end(&mut content);
    read.map_err(failed)?;
    if content.len() as u64 > limit {
        return Err(format!(
            "file is too large to preview (more than {limit} bytes)"
        ));
    }
    Ok(content)
}

pub(super) async fn read_markdown_file(path: &str) -> Result<Vec<u8>, String> {
    let path = path.to_owned();
    outside(move |fs| read_text_file(fs, &path, MAX_MARKDOWN_BYTES)).await
}

impl Daemon {
    async fn watch_tile_documents(
        self: Arc<Self>,
        _: CancelCtx,
        msg: TileDocumentsWatchMessage,
    ) -> Result<TileDocumentVersions, PartError> {
        let watch = &self.desktops_files.tile_documents;
        let (listed, now) = (msg.documents.clone(), self.clock.monotonic());
        let list = move |fs: &Fs, documents: &mut WatchedDocuments| documents.list(fs, listed, now);
        for path in watch.with_files(list).await {
            self.release_code_navigation(&path);
        }
        let mut answer = TileDocumentVersions {
            documents: Vec::with_capacity(msg.documents.len()),
        };
        for path in msg.documents {
            let version = watch.version(&path).await;
            answer.documents.push(TileDocumentVersion { path, version });
        }
        watch.wake.notify_one();
        Ok(answer)
    }

    pub(super) async fn report_tile_documents(self: &Arc<Self>, changed: Vec<TileDocumentVersion>) {
        for TileDocumentVersion { path, version } in changed {
            let report = TileDocumentChangedMessage {
                path: path.clone(),
                version,
                ..TileDocumentChangedMessage::default()
            };
            let told = self.call::<_, Value>(self.life.ctx(), report).await;
            if let Err(err) = told {
                self.logf(&format!("tile document {path} changed: {err}"));
            }
        }
    }

    /// Looks at the documents while there are any.
    async fn run_tile_document_watcher(self: Arc<Self>) {
        let watch = &self.desktops_files.tile_documents;
        let mut poll: Option<attn_rt::clock::Timer> = None;
        loop {
            if watch.is_idle().await {
                tokio::select! {
                    biased;
                    () = self.life.done().cancelled() => return,
                    () = watch.wake.notified() => continue,
                }
            }
            match &mut poll {
                Some(timer) => drop(timer.reset(POLL_INTERVAL)),
                None => {
                    let timer = self
                        .clock
                        .new_timer(TILE_DOCUMENT_POLL_TIMER, POLL_INTERVAL);
                    poll = Some(timer);
                }
            }
            let Some(timer) = &mut poll else { return };
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                _ = timer.fired() => {}
            }
            let now = self.clock.monotonic();
            let changed = watch.with_files(move |fs, documents| documents.observe(fs, now));
            self.report_tile_documents(changed.await).await;
        }
    }

    async fn read_tile_document(
        self: Arc<Self>,
        ctx: CancelCtx,
        msg: TileDocumentReadMessage,
    ) -> Result<TileDocument, PartError> {
        let path = msg.path;
        let named = path.clone();
        let there = outside(move |fs| fs.metadata(&named).map(drop)).await;
        there.map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => format!("file not found: {path}"),
            _ => format!("stat {path}: {}", golang::text::os_error(&err)),
        })?;
        self.allowed_document_read(&msg.profile_id, &path).await?;
        if msg.editor.unwrap_or_default() {
            return Ok(self.read_editor_document(&path).await);
        }
        let mut answer = TileDocument {
            version: self.desktops_files.tile_documents.version(&path).await,
            ..TileDocument::default()
        };
        let content = match read_markdown_file(&path).await {
            Ok(content) => content,
            Err(err) => {
                answer.error = Some(err);
                return Ok(answer);
            }
        };
        answer.hash = Some(notebook::hash(&content));
        answer.content = golang::tolerant_text(&content).into_owned();
        if !is_review(&answer.content) {
            self.release_code_navigation(&path);
            return Ok(answer);
        }
        let resolving = self.resolve_review_for(&ctx, &msg.profile_id, &path, &answer.content);
        let mut bundle = resolving.await?;
        if answer.version > 0 {
            self.need_code_navigation(&ctx, &path, &mut bundle).await;
        }
        answer.review = Some(bundle);
        Ok(answer)
    }

    async fn read_editor_document(&self, path: &str) -> TileDocument {
        let version = self.desktops_files.tile_documents.version(path).await;
        let named = path.to_owned();
        let limit = fsdoc::MAX_FILE_SIZE;
        let read = outside(move |fs| {
            let content = read_text_file(fs, &named, limit)?;
            String::from_utf8(content).map_err(|_| format!("{named} is not UTF-8 text"))
        });
        match read.await {
            Ok(content) => TileDocument {
                version,
                hash: Some(notebook::hash(content.as_bytes())),
                content,
                ..TileDocument::default()
            },
            Err(err) => TileDocument {
                version,
                error: Some(err),
                ..TileDocument::default()
            },
        }
    }

    pub(super) async fn allowed_document_read(
        &self,
        profile: &str,
        path: &str,
    ) -> Result<(), String> {
        if profile.is_empty() {
            return Err(DOCUMENT_OF_NO_PROFILE.into());
        }
        match self.open_document_here(profile, path).await {
            Ok(_) => Ok(()),
            Err(Error::NoFile(none)) => {
                let machine = self.name_of_this_machine().await;
                Err(Error::NoFile(held::NoFile { machine, ..none }).to_string())
            }
            Err(err) => Err(err.to_string()),
        }
    }

    async fn open_document_here(&self, profile: &str, path: &str) -> held::Opened {
        if let Some(held::Address::ModuleSource { module, path }) =
            self.module_source_at(profile, path)
        {
            let folder = self.module_folder(profile, &module);
            return super::files::open_inside(folder, path).await;
        }
        if let Some((folder, inside)) = self.own_folder_in_data(profile, path).await {
            return super::files::open_inside(folder, inside).await;
        }
        self.open_path_here(profile, path).await
    }

    /// The home of a crew member or the checkout of an automation that the path leads into, when it is the profile's own,
    /// and the rest of the path.
    async fn own_folder_in_data(&self, profile: &str, path: &str) -> Option<(String, String)> {
        let root = self.data_root.to_string_lossy();
        if let Some(in_homes) = path_under(&filepath::join(&[&root, HOMES_DIR_NAME]), path) {
            let (id, in_home) = in_homes.split_once('/').unwrap_or((&in_homes, ""));
            if let Ok(member) = self.crew_member(id).await
                && member.profile_id == profile
                && member.in_data_dir()
            {
                return Some((member.home_dir(&root), in_home.into()));
            }
        }
        let checkouts = filepath::join(&[&root, "automation", "worktrees"]);
        let in_checkouts = path_under(&checkouts, path)?;
        let (session, in_checkout) = in_checkouts.split_once('/').unwrap_or((&in_checkouts, ""));
        let owner = self.store.session_profile_id(session).await;
        let is_own = owner.is_ok_and(|owner| owner == profile);
        is_own.then(|| (filepath::join(&[&checkouts, session]), in_checkout.into()))
    }

    /// Refuses paths in another profile's Notebook, and those in attn's data folder that are not in the profile's own.
    pub(super) async fn allowed_review_paths(
        &self,
        profile: &str,
        paths: Vec<String>,
    ) -> Result<(), String> {
        let mut own = vec![self.module_folder(profile, "")];
        own.extend(self.notebook_root(profile).await);
        for path in &paths {
            let folder = self.own_folder_in_data(profile, path).await;
            own.extend(folder.map(|(folder, _)| folder));
        }
        let others = self.notebooks_of_others(profile).await;
        outside(move |fs| {
            for path in paths {
                others.refuse(fs, &path)?;
                let is_own = |folder: &String| {
                    canonicalize_for_comparison(fs, folder)
                        == canonicalize_for_comparison(fs, &path)
                        || resolves_under(fs, folder, &path)
                };
                if let Err(outside) = normalize_external_root(fs, &path)
                    && !own.iter().any(is_own)
                {
                    return Err(format!("{path} {outside}"));
                }
            }
            Ok(())
        })
        .await
    }

    pub(super) async fn read_markdown_for(
        &self,
        profile: &str,
        path: &str,
    ) -> Result<Vec<u8>, String> {
        self.allowed_document_read(profile, path).await?;
        read_markdown_file(path).await
    }

    /// Runs a part for the profile that the app shows. One that turned to another profile meanwhile is refused.
    pub(super) async fn call_for_shown_profile<M, R>(
        self: &Arc<Self>,
        shown: &str,
        asked: &str,
        msg: M,
    ) -> Result<R, PartError>
    where
        M: Command + Serialize + Send + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        if !asked.is_empty() && asked != shown {
            let refusal = "the document was asked for in another profile than the app shows";
            return Err(refusal.into());
        }
        self.call(self.life.ctx(), msg).await
    }

    /// The app itself may save in the profile that it has just left.
    pub(super) async fn call_for_save<M, R>(
        self: &Arc<Self>,
        from: &From<Self>,
        made_in: &str,
        msg: M,
    ) -> Result<R, PartError>
    where
        M: Command + Serialize + Send + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        if from.client.is_trusted() {
            return self.call(self.life.ctx(), msg).await;
        }
        self.call_for_shown_profile(&from.profile, made_in, msg)
            .await
    }

    async fn tile_document_read(self: Arc<Self>, from: From<Self>, msg: TileDocumentReadMessage) {
        let mut result = TileDocumentReadResultMessage {
            request_id: msg.request_id.clone(),
            ..TileDocumentReadResultMessage::default()
        };
        if !from.client.is_trusted() {
            let refusal = "tile document read requires the authenticated attn app client";
            result.error = Some(refusal.into());
            self.send_to_client(&from.client, &result);
            return;
        }
        let (asked, host) = (msg.profile_id.clone(), msg.host.clone());
        let read = self.call_for_shown_profile::<_, TileDocument>(&from.profile, &asked, msg);
        match read.await {
            Err(err) => {
                let host = host.as_deref().unwrap_or_default();
                result.error = Some(self.tile_document_error(host, &err).await);
            }
            Ok(document) if document.error.is_some() => result.error = document.error,
            Ok(document) => {
                result.success = true;
                result.content = Some(document.content);
                result.hash = document.hash;
            }
        }
        self.send_to_client(&from.client, &result);
    }

    /// Refuses a path in another profile's Notebook, and one in attn's data folder that is not in the profile's own.
    pub async fn allowed_document_write(&self, profile: &str, path: &str) -> Result<(), String> {
        if profile.is_empty() {
            return Err(DOCUMENT_OF_NO_PROFILE.to_owned());
        }
        self.refuse_other_profiles_notebook(profile, path).await?;
        let (root, path) = (self.notebook_root(profile).await.ok(), path.to_owned());
        let allowed = move |fs: &Fs| {
            let Err(outside) = normalize_external_root(fs, &filepath::dir(&path)) else {
                return Ok(());
            };
            match root {
                Some(root) if resolves_under(fs, &root, &path) => Ok(()),
                _ => Err(format!("{path} {outside}")),
            }
        };
        outside(move |fs| allowed(fs)).await
    }

    async fn write_tile_document(
        self: Arc<Self>,
        _: CancelCtx,
        msg: TileDocumentWriteMessage,
    ) -> Result<TileDocumentWriteResultMessage, PartError> {
        if !filepath::is_abs(&msg.path) {
            return Err(format!("the path must be absolute: {}", msg.path).into());
        }
        let clean = filepath::clean(&msg.path);
        let limit = match msg.editor.unwrap_or_default() {
            true => fsdoc::MAX_FILE_SIZE,
            false => MAX_MARKDOWN_BYTES,
        };
        if msg.content.len() as u64 > limit {
            let bytes = msg.content.len();
            return Err(format!("file is too large to write ({bytes} bytes, max {limit})").into());
        }
        self.allowed_document_write(&msg.profile_id, &clean).await?;
        let (dir, base) = (filepath::dir(&clean), filepath::base(&clean).to_owned());
        let store = self.fs_store(&dir).with_dot_paths();
        let content: Arc<str> = msg.content.into();
        let (rel, text) = (base.clone(), content.clone());
        let base_hash = msg.base_hash.unwrap_or_default();
        let write = move |fs: &Fs| {
            let written = store.write(fs, &rel, text.as_bytes(), &base_hash);
            let own = match &written {
                Ok(Written::Hash(hash)) => vec![notebook::SelfWrite {
                    rel,
                    hash: hash.clone(),
                }],
                _ => Vec::new(),
            };
            (written, own)
        };
        let mut result = TileDocumentWriteResultMessage {
            success: true,
            ..TileDocumentWriteResultMessage::default()
        };
        let hash = match self.mutate_root(&dir, write).await? {
            Written::Conflict { current_hash } => {
                result.conflict = Some(true);
                result.current_hash = (!current_hash.is_empty()).then_some(current_hash);
                return Ok(result);
            }
            Written::Hash(hash) => hash,
        };
        self.broadcast_fs_changed(&dir, "ui", std::slice::from_ref(&base))
            .await;
        let watch = &self.desktops_files.tile_documents;
        let now = self.clock.monotonic();
        match watch.bump_written(&clean, &content, &hash, now).await {
            BumpedWritten::Known => {}
            BumpedWritten::Version(version) => result.version = Some(version),
            BumpedWritten::Changed(changed) => self.notify_written_tile_document(changed),
        }
        result.hash = Some(hash);
        Ok(result)
    }

    /// Shows what another part of attn has just written at this path.
    pub async fn sync_local_written_tile_document(
        self: &Arc<Self>,
        path: &str,
        content: &str,
        hash: &str,
    ) {
        let clean = filepath::clean(path);
        let watch = &self.desktops_files.tile_documents;
        let now = self.clock.monotonic();
        match watch.bump_written(&clean, content, hash, now).await {
            BumpedWritten::Known => {}
            BumpedWritten::Version(version) => self.tile_document_reported("", &clean, version),
            BumpedWritten::Changed(changed) => self.notify_written_tile_document(changed),
        }
    }

    fn notify_written_tile_document(self: &Arc<Self>, changed: TileDocumentVersion) {
        let d = self.clone();
        self.life.go("reportTileDocuments", async move {
            d.report_tile_documents(vec![changed]).await;
        });
    }

    async fn tile_document_write(self: Arc<Self>, from: From<Self>, msg: TileDocumentWriteMessage) {
        let request_id = msg.request_id.clone();
        if !from.client.is_trusted() {
            let refusal = "tile document write requires the authenticated attn app client";
            let refused = TileDocumentWriteResultMessage {
                request_id,
                error: Some(refusal.into()),
                ..TileDocumentWriteResultMessage::default()
            };
            self.send_to_client(&from.client, &refused);
            return;
        }
        let (profile, path) = (msg.profile_id.clone(), msg.path.clone());
        let (host, content) = (msg.host.clone().unwrap_or_default(), msg.content.clone());
        let saved = self.call_for_save(&from, &profile, msg).await;
        let mut result: TileDocumentWriteResultMessage = match saved {
            Ok(result) => result,
            Err(err) => TileDocumentWriteResultMessage {
                error: Some(self.tile_document_error(&host, &err).await),
                ..TileDocumentWriteResultMessage::default()
            },
        };
        if let Some(version) = result.version
            && result.success
            && !result.conflict.unwrap_or_default()
        {
            let hash = result.hash.as_deref().unwrap_or_default();
            let path = filepath::clean(&path);
            self.record_written_tile_document(&host, &path, &profile, &content, hash, version);
        }
        result.request_id = request_id;
        self.send_to_client(&from.client, &result);
    }

    pub async fn call_tile_document_read(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: TileDocumentReadMessage,
    ) -> Result<TileDocument, String> {
        self.call(ctx, msg).await.map_err(|err| err.to_string())
    }

    pub async fn call_tile_document_write(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        msg: TileDocumentWriteMessage,
    ) -> Result<TileDocumentWriteResultMessage, String> {
        self.call(ctx, msg).await.map_err(|err| err.to_string())
    }
}
