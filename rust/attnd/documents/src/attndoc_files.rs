use std::io::ErrorKind;
use std::sync::Arc;

use attn_documents::attndoc::ParseOutcome;
use attn_documents::fsdoc::Written;
use attn_documents::livedoc::Document;
use attn_documents::notebook::SelfWrite;
use attn_documents::{attndoc, fsdoc, notebook};
use attn_foundation::crashpoint;
use attn_protocol::{
    DocConvertMessage, DocConvertResultMessage, DocCopyToNotebookMessage,
    DocCopyToNotebookResultMessage, DocExportMarkdownMessage, DocExportMarkdownResultMessage,
    NotificationSeverity,
};
use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::golang::{filepath, quote, tolerant_text};
use attn_rt::receive::From;
use attn_store::NotificationRecord;
use unicode_normalization::UnicodeNormalization;

use crate::prelude::*;
use attnd_base::documents::doc_conversion::Conversion;
use attnd_base::pausepoints::{DOC_CONVERSION_REPLACED, DOC_CONVERSION_WRITTEN};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::documents::doc_backing::DocBacking;

const NOTIFICATION_CREATED: &str = "notification.created";

const CONFLICT_MARK: &str = ".sync-conflict-";

/// A file that takes the place of another one, in the same folder.
struct Replacement {
    store: fsdoc::Store,
    from_abs: String,
    from_display: String,
    from_hash: String,
    to: String,
    to_abs: String,
    to_display: String,
    content: String,
}

impl Replacement {
    fn run(self, fs: &Fs) -> Result<SelfWrite, String> {
        let current = read(fs, &self.from_abs)?.ok_or_else(|| missing(&self.from_abs))?;
        if notebook::hash(&current) != self.from_hash {
            return Err(format!(
                "{} changed concurrently during conversion",
                self.from_display
            ));
        }
        let content = self.content.as_bytes();
        let Written::Hash(hash) = self.store.write(fs, &self.to, content, "")? else {
            return Err(exists_already(&self.to_display));
        };
        crashpoint::at_blocking(DOC_CONVERSION_WRITTEN);
        if let Err(err) = remove(fs, &self.from_abs) {
            let _ = remove(fs, &self.to_abs);
            return Err(err);
        }
        crashpoint::at_blocking(DOC_CONVERSION_REPLACED);
        Ok(SelfWrite { rel: self.to, hash })
    }
}

fn missing(path: &str) -> String {
    PathError::new("open", path, ErrorKind::NotFound.into()).to_string()
}

/// Nothing for a file that is not there.
pub fn read(fs: &Fs, path: &str) -> Result<Option<Vec<u8>>, String> {
    match fs.read(path) {
        Ok(content) => Ok(Some(content)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(PathError::new("open", path, err).to_string()),
    }
}

pub fn remove(fs: &Fs, path: &str) -> Result<(), String> {
    match fs.remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            Err(PathError::new("remove", path, err).to_string())
        }
        _ => Ok(()),
    }
}

fn exists_already(display: &str) -> String {
    format!("target file already exists: {display}")
}

fn own_write(written: Result<SelfWrite, String>) -> (Result<(), String>, Vec<SelfWrite>) {
    match written {
        Ok(write) => (Ok(()), vec![write]),
        Err(err) => (Err(err), Vec::new()),
    }
}

fn with_ext(rel: &str, ext: &str) -> String {
    let stem = rel.strip_suffix(filepath::ext(rel)).unwrap_or(rel);
    format!("{stem}{ext}")
}

fn refuse_review_state(name: &str, live: &Document) -> Result<(), String> {
    if !live.threads.is_empty() {
        let n = live.threads.len();
        return Err(format!(
            "cannot convert {name}: it has {n} comment thread(s), which an attn doc cannot keep"
        ));
    }
    if !live.suggestions.is_empty() {
        let n = live.suggestions.len();
        return Err(format!(
            "cannot convert {name}: it has {n} pending suggestion(s); accept or dismiss them first"
        ));
    }
    if !live.fragment.tombstones.is_empty() {
        return Err(format!(
            "cannot convert {name}: an unreviewed edit removed text from it; keep or revert the edit first"
        ));
    }
    Ok(())
}

fn copy_stem(stem: &str) -> String {
    let mut out = String::new();
    for c in to_lower(stem.trim()).chars() {
        if matches!(c, 'a'..='z' | '0'..='9' | '_') {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

fn choose_copy_path(
    fs: &Fs,
    store: &fsdoc::Store,
    source: &str,
    asked: &str,
) -> Result<String, String> {
    if !asked.is_empty() {
        let named = match attndoc::is_attndoc_path(asked) {
            true => asked.to_owned(),
            false => format!("{asked}{}", attndoc::FILE_EXT),
        };
        let clean = fsdoc::clean_path(&named)?;
        return match store.exists(fs, &clean)? {
            true => Err(format!("notebook target already exists: {clean}")),
            false => Ok(clean),
        };
    }
    let base = filepath::base(source);
    let stem = copy_stem(base.strip_suffix(filepath::ext(base)).unwrap_or(base));
    let stem = if stem.is_empty() { "note" } else { &stem };
    let mut candidate = format!("imported/{stem}{}", attndoc::FILE_EXT);
    let mut n = 2;
    while store.exists(fs, &candidate)? {
        candidate = format!("imported/{stem}-{n}{}", attndoc::FILE_EXT);
        n += 1;
    }
    Ok(candidate)
}

pub fn is_conflict(path: &str) -> bool {
    filepath::base(path).contains(CONFLICT_MARK)
}

pub fn conflict_original(path: &str) -> String {
    let Some((original, suffix)) = path.split_once(CONFLICT_MARK) else {
        return path.to_owned();
    };
    match suffix.split_once('.') {
        Some((_, ext)) => format!("{original}.{ext}"),
        None => original.to_owned(),
    }
}

/// A conflict copy in the Notebook, and the document that it is a copy of.
struct Conflict {
    store: fsdoc::Store,
    root: String,
    copy: String,
    original: String,
}

impl Conflict {
    /// The ids of the blocks that conflict, or nothing when the copy is gone.
    fn merge(&self, fs: &Fs) -> Result<Option<(Vec<String>, SelfWrite)>, String> {
        let copy_abs = filepath::join(&[&self.root, &self.copy]);
        let Some(copy) = read(fs, &copy_abs)? else {
            return Ok(None);
        };
        let copy = match attndoc::parse_file(&copy) {
            ParseOutcome::Parsed { doc, .. } => doc,
            ParseOutcome::RawFallback { reason, .. } => {
                return Err(format!(
                    "conflict copy {} has raw fallback ({})",
                    self.copy,
                    reason.as_str()
                ));
            }
        };
        let original_abs = filepath::join(&[&self.root, &self.original]);
        let Some(original) = read(fs, &original_abs)? else {
            let write = self.write(fs, &copy, "", "appeared concurrently")?;
            let _ = remove(fs, &copy_abs);
            return Ok(Some((Vec::new(), write)));
        };
        let parsed = match attndoc::parse_file(&original) {
            ParseOutcome::Parsed { doc, .. } => doc,
            ParseOutcome::RawFallback { reason, .. } => {
                return Err(format!(
                    "original {} has raw fallback ({})",
                    self.original,
                    reason.as_str()
                ));
            }
        };
        let (merged, conflicting) = attndoc::merge_two_way_conflict(&parsed, &copy);
        let base = notebook::hash(&original);
        let write = self.write(fs, &merged, &base, "changed concurrently during merge")?;
        remove(fs, &copy_abs)?;
        Ok(Some((conflicting, write)))
    }

    fn write(
        &self,
        fs: &Fs,
        doc: &attndoc::Doc,
        base_hash: &str,
        conflict: &str,
    ) -> Result<SelfWrite, String> {
        let canonical = attndoc::marshal_canonical(doc)?;
        let rel = self.original.clone();
        match self
            .store
            .write(fs, &rel, canonical.as_bytes(), base_hash)?
        {
            Written::Hash(hash) => Ok(SelfWrite { rel, hash }),
            Written::Conflict { .. } => Err(format!("original {rel} {conflict}")),
        }
    }
}

#[methods]
impl Daemon {
    /// The document, which must be in the Notebook for a client that is not the app itself.
    async fn resolve_asked_doc(
        self: &Arc<Self>,
        client: &WsClient,
        profile_id: &str,
        host: Option<&str>,
        path: &str,
        doing: &str,
    ) -> Result<DocBacking, String> {
        let app_only = || {
            format!(
                "{doing} a document outside the Notebook requires the authenticated attn app client"
            )
        };
        let (host, path) = (host.unwrap_or_default().trim(), path.trim());
        let trusted = client.is_trusted();
        if !trusted && (!host.is_empty() || filepath::is_abs(path)) {
            return Err(app_only());
        }
        let backing = self.resolve_doc_backing(profile_id, host, path, "").await?;
        if !trusted && !backing.is_notebook() {
            return Err(app_only());
        }
        Ok(backing)
    }

    pub async fn doc_convert(self: Arc<Self>, from: From<Self>, msg: DocConvertMessage) {
        let converted = self.convert_doc(&from.client, &from.profile, &msg).await;
        let answer = DocConvertResultMessage {
            request_id: msg.request_id,
            success: converted.is_ok(),
            error: converted.as_ref().err().cloned(),
            path: converted.ok(),
            ..DocConvertResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn convert_doc(
        self: &Arc<Self>,
        client: &WsClient,
        profile_id: &str,
        msg: &DocConvertMessage,
    ) -> Result<String, String> {
        let host = msg.host.as_deref();
        let source = self.resolve_asked_doc(client, profile_id, host, &msg.path, "converting");
        let source = source.await?;
        if !matches!(source, DocBacking::Local { .. }) {
            return Err(
                "in-place conversion is only supported for local files; use Copy to Notebook instead"
                    .to_owned(),
            );
        }
        let _converting = self.open_documents.converting.lock().await;
        let converted = match msg.target.as_str() {
            "markdown" => self.convert_to_markdown(profile_id, &source).await?,
            "attndoc" => self.convert_to_attn_doc(profile_id, &source).await?,
            other => return Err(format!("unsupported conversion target {}", quote(other))),
        };
        let (from, to) = (source.path(), converted.path());
        if let Err(err) = self.follow_conversion(profile_id, &from, &to).await {
            self.logf(&format!(
                "doc convert: what is kept of {from} waits for the job that finishes its conversion: {err}"
            ));
        }
        Ok(match filepath::is_abs(msg.path.trim()) {
            true => to,
            false => converted.display(),
        })
    }

    async fn free_target(
        self: &Arc<Self>,
        source: &DocBacking,
        ext: &str,
    ) -> Result<DocBacking, String> {
        let target = source.moved(&with_ext(source.rel(), ext));
        let (store, rel) = (source.fs_store(self), target.rel().to_owned());
        match files::outside(move |fs| store.exists(fs, &rel)).await? {
            true => Err(exists_already(&target.display())),
            false => Ok(target),
        }
    }

    async fn read_existing(self: &Arc<Self>, backing: &DocBacking) -> Result<String, String> {
        let read = backing.read(self, self.life.ctx()).await?;
        read.ok_or_else(|| format!("{} not found", backing.display()))
    }

    /// The text for a copy, which leaves the document as it is.
    async fn shown_text(self: &Arc<Self>, backing: &DocBacking) -> Result<String, String> {
        let read = backing.read_bytes(self, self.life.ctx()).await?;
        let raw = read.ok_or_else(|| format!("{} not found", backing.display()))?;
        Ok(tolerant_text(&raw).into_owned())
    }

    async fn replace_file(
        self: &Arc<Self>,
        profile_id: &str,
        source: &DocBacking,
        target: &DocBacking,
        raw: &str,
        content: String,
    ) -> Result<(), String> {
        let replacement = Replacement {
            store: source.fs_store(self),
            from_abs: source.path(),
            from_display: source.display(),
            from_hash: notebook::hash(raw.as_bytes()),
            to: target.rel().to_owned(),
            to_abs: target.path(),
            to_display: target.display(),
            content,
        };
        let conversion = Conversion {
            profile: profile_id.to_owned(),
            from: replacement.from_abs.clone(),
            from_hash: replacement.from_hash.clone(),
            to: replacement.to_abs.clone(),
            to_hash: notebook::hash(replacement.content.as_bytes()),
        };
        self.save_conversion_before_writing(&conversion).await?;
        let replace = move |fs: &Fs| own_write(replacement.run(fs));
        self.mutate_root(source.local_root(), replace).await
    }

    async fn convert_to_markdown(
        self: &Arc<Self>,
        profile_id: &str,
        source: &DocBacking,
    ) -> Result<DocBacking, String> {
        if !attndoc::is_attndoc_path(source.rel()) {
            return Err(format!("{} is not an .attndoc file", source.display()));
        }
        let target = self.free_target(source, ".md").await?;
        let open = self.hold_existing_block_doc(profile_id, &source.key());
        let _held = match &open {
            Some(open) => Some(open.state.lock().await),
            None => None,
        };
        let raw = self.read_existing(source).await?;
        let doc = match attndoc::parse_tolerant(&raw) {
            ParseOutcome::Parsed { doc, .. } => doc,
            ParseOutcome::RawFallback { reason, .. } => {
                return Err(format!(
                    "cannot convert {} while it has parse or conflict errors ({})",
                    source.display(),
                    reason.as_str()
                ));
            }
        };
        let markdown = attndoc::export_markdown(&doc);
        self.replace_file(profile_id, source, &target, &raw, markdown)
            .await?;
        if let Some(open) = &open {
            self.close_block_doc_members(open, "document was converted");
        }
        self.announce_replaced(source, &target).await;
        Ok(target)
    }

    async fn convert_to_attn_doc(
        self: &Arc<Self>,
        profile_id: &str,
        source: &DocBacking,
    ) -> Result<DocBacking, String> {
        if !filepath::ext(source.rel()).eq_ignore_ascii_case(".md") {
            return Err(format!("{} is not a .md file", source.display()));
        }
        let target = self.free_target(source, attndoc::FILE_EXT).await?;
        let (d, profile) = (self.clone(), profile_id.to_owned());
        let (from, to) = (source.clone(), target.clone());
        let replaced = self.replace_live_doc_backing(source, move |live| {
            Box::pin(async move {
                refuse_review_state(&from.display(), live)?;
                let raw = d.read_existing(&from).await?;
                let doc = attndoc::marshal_canonical(&attndoc::import_markdown(&raw))
                    .map_err(|err| format!("marshal attn doc: {err}"))?;
                d.replace_file(&profile, &from, &to, &raw, doc).await
            })
        });
        replaced.await?;
        self.announce_replaced(source, &target).await;
        Ok(target)
    }

    async fn announce_replaced(self: &Arc<Self>, source: &DocBacking, target: &DocBacking) {
        let changed = [source.rel().to_owned(), target.rel().to_owned()];
        self.broadcast_fs_changed(source.local_root(), "ui", &changed)
            .await;
    }

    pub async fn doc_copy_to_notebook(
        self: Arc<Self>,
        from: From<Self>,
        msg: DocCopyToNotebookMessage,
    ) {
        let copied = self.copy_to_notebook(&from.client, &from.profile, &msg);
        let copied = copied.await;
        let answer = DocCopyToNotebookResultMessage {
            request_id: msg.request_id,
            success: copied.is_ok(),
            error: copied.as_ref().err().cloned(),
            notebook_path: copied.ok(),
            ..DocCopyToNotebookResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn copy_to_notebook(
        self: &Arc<Self>,
        client: &WsClient,
        profile_id: &str,
        msg: &DocCopyToNotebookMessage,
    ) -> Result<String, String> {
        if !client.is_trusted() {
            return Err("copying a repository document to the Notebook requires the authenticated attn app client".to_owned());
        }
        let host = msg.host.as_deref().unwrap_or_default().trim();
        let source = self.resolve_doc_backing(profile_id, host, msg.path.trim(), "");
        let source = source.await?;
        if !filepath::ext(&source.path()).eq_ignore_ascii_case(".md") {
            return Err(format!("{} is not a Markdown file", source.display()));
        }
        if source.is_notebook() {
            return Err(
                "document is already in the Notebook; convert it in place instead".to_owned(),
            );
        }
        self.with_open_live_doc(&source, |actor| {
            Box::pin(async move { actor.write_out_now().await })
        })
        .await;
        let content = self.shown_text(&source).await?;
        let doc = attndoc::marshal_canonical(&attndoc::import_markdown(&content))
            .map_err(|err| format!("marshal attn doc: {err}"))?;
        let root = self.notebook_root(profile_id).await?;
        let store = self.fs_store(&root);
        let asked = msg.notebook_path.as_deref().unwrap_or_default().trim();
        let (asked, path, target) = (asked.to_owned(), source.path(), store.clone());
        let chosen = files::outside(move |fs| choose_copy_path(fs, &target, &path, &asked));
        let chosen = chosen.await?;
        let rel = chosen.clone();
        let write = move |fs: &Fs| {
            let written = match store.write(fs, &rel, doc.as_bytes(), "") {
                Ok(Written::Hash(hash)) => Ok(SelfWrite { rel, hash }),
                Ok(Written::Conflict { .. }) => {
                    Err(format!("notebook target already exists: {rel}"))
                }
                Err(err) => Err(err),
            };
            own_write(written)
        };
        self.mutate_root(&root, write).await?;
        let changed = std::slice::from_ref(&chosen);
        self.broadcast_fs_changed(&root, "ui", changed).await;
        Ok(chosen)
    }

    pub async fn doc_export_markdown(
        self: Arc<Self>,
        from: From<Self>,
        msg: DocExportMarkdownMessage,
    ) {
        let exported = self.export_doc(&from.client, &from.profile, &msg).await;
        let answer = DocExportMarkdownResultMessage {
            request_id: msg.request_id,
            success: exported.is_ok(),
            error: exported.as_ref().err().cloned(),
            markdown: exported.ok(),
            ..DocExportMarkdownResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn export_doc(
        self: &Arc<Self>,
        client: &WsClient,
        profile_id: &str,
        msg: &DocExportMarkdownMessage,
    ) -> Result<String, String> {
        let host = msg.host.as_deref();
        let backing = self.resolve_asked_doc(client, profile_id, host, &msg.path, "exporting");
        let backing = backing.await?;
        if !attndoc::is_attndoc_path(&backing.path()) {
            return Err(format!("{} is not an .attndoc file", backing.display()));
        }
        let raw = self.shown_text(&backing).await?;
        match attndoc::parse_tolerant(&raw) {
            ParseOutcome::Parsed { doc, .. } => Ok(attndoc::export_markdown(&doc)),
            ParseOutcome::RawFallback { reason, .. } => Err(format!(
                "cannot export {} while it has parse or conflict errors ({})",
                backing.display(),
                reason.as_str()
            )),
        }
    }

    /// Merges into their documents the conflict copies that Notebook sync left among these paths.
    pub async fn merge_attn_doc_conflicts(self: &Arc<Self>, root: &str, rels: &[String]) {
        for rel in rels {
            if !is_conflict(rel) || !attndoc::is_attndoc_path(rel) {
                continue;
            }
            let copy: String = rel.nfc().collect();
            if let Err(err) = self.settle_attn_doc_conflict(root, &copy).await {
                self.logf(&format!("Attn doc conflict merge {copy}: {err}"));
            }
        }
    }

    /// Merges a conflict copy into its document, and tells of the blocks that conflict.
    pub async fn settle_attn_doc_conflict(
        self: &Arc<Self>,
        root: &str,
        copy: &str,
    ) -> Result<(), String> {
        let conflicting = self.merge_attn_doc_conflict(root, copy).await?;
        if conflicting > 0 {
            let original = conflict_original(copy);
            let notified = self.notify_attn_doc_conflict(root, &original, copy, conflicting);
            if let Err(err) = notified.await {
                self.logf(&format!("Attn doc conflict notification {original}: {err}"));
            }
        }
        Ok(())
    }

    /// How many blocks conflict.
    async fn merge_attn_doc_conflict(
        self: &Arc<Self>,
        root: &str,
        copy: &str,
    ) -> Result<usize, String> {
        let conflict = Conflict {
            store: self.fs_store(root),
            root: root.to_owned(),
            original: fsdoc::clean_path(&conflict_original(copy))?,
            copy: fsdoc::clean_path(copy)?,
        };
        let changed = [conflict.original.clone(), conflict.copy.clone()];
        let merge = move |fs: &Fs| match conflict.merge(fs) {
            Ok(None) => (Ok(None), Vec::new()),
            Ok(Some((conflicting, write))) => (Ok(Some(conflicting.len())), vec![write]),
            Err(err) => (Err(err), Vec::new()),
        };
        let merged = self.mutate_root(root, merge).await?;
        let Some(conflicting) = merged else {
            return Ok(0);
        };
        let original = filepath::join(&[root, &changed[0]]);
        self.reload_open_block_docs_for_path(&original).await;
        self.broadcast_fs_changed(root, "external", &changed).await;
        Ok(conflicting)
    }

    async fn notify_attn_doc_conflict(
        self: &Arc<Self>,
        root: &str,
        original: &str,
        copy: &str,
        conflicting: usize,
    ) -> Result<(), String> {
        let clean = filepath::clean(root);
        let profiles = self.store.list_profiles(false).await.unwrap_or_default();
        for profile in profiles {
            let own = self.notebook_root(profile.id.as_str()).await;
            if own.map(|own| filepath::clean(&own)).as_ref() != Ok(&clean) {
                continue;
            }
            let of = notebook::hash(format!("{}\0{root}\0{copy}", profile.id).as_bytes());
            let notification = NotificationRecord {
                id: format!("notebook-conflict-{of}"),
                kind: "notebook_sync_conflict".to_owned(),
                severity: NotificationSeverity::Warning,
                title: "Attn doc sync conflict merged".to_owned(),
                body: format!(
                    "Merged {original} with {conflicting} conflicting block copy(s) kept for review."
                ),
                source_kind: "notebook".to_owned(),
                source_id: original.to_owned(),
                profile_id: profile.id.into_inner(),
                ..NotificationRecord::default()
            };
            let now = self.clock.wall();
            let ensured = self
                .store
                .ensure_notification(notification, now, NOTIFICATION_CREATED)
                .await;
            let (_, is_new) = ensured.map_err(|err| err.to_string())?;
            if is_new {
                self.announce_committed().await;
            }
        }
        Ok(())
    }
}
