use std::sync::Arc;
use std::time::Duration;

use attn_documents::attndoc;
use attn_documents::fsdoc::{self, Written};
use attn_documents::notebook::{self, SelfWrite};
use attn_garden::garden::SeedBody;
use attn_protocol::{TileDocumentReadMessage, TileDocumentWriteMessage};
use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{filepath, url};

use super::annotations::file_document_uri;
use super::notebook::is_within;
use crate::daemon::Daemon;
use crate::garden;

// Go's sharedHostProbeTimeout.
const CALL_LIMIT: Duration = Duration::from_secs(20);

pub enum DocWrite {
    Written { hash: String, version: i64 },
    Conflict,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DocBacking {
    Local {
        root: String,
        rel: String,
        abs: String,
        notebook: bool,
    },
    Remote {
        profile_id: String,
        host: String,
        path: String,
    },
    #[expect(dead_code, reason = "the attn docs, which are converted next, use it")]
    Seed {
        profile_id: String,
        seed_id: String,
        author: Option<attn_foundation::who::Actor>,
    },
}

fn is_supported_doc_path(path: &str) -> bool {
    matches!(to_lower(filepath::ext(path)).as_str(), ".md" | ".attndoc")
}

fn unsupported(path: &str) -> String {
    format!("{path} is not a markdown or attn doc file")
}

fn is_tile_doc_not_found(message: &str) -> bool {
    message.contains("file not found:") || message.contains("no such file or directory")
}

pub fn seed_backing_doc(body: &SeedBody) -> attndoc::Doc {
    let mut doc = body.resolve_doc();
    if doc.blocks.is_empty() {
        doc.blocks = vec![attndoc::Block::new("b_01", "p")];
    }
    doc
}

pub fn seed_backing_canonical(body: &SeedBody) -> Result<String, String> {
    match &body.doc {
        Some(written) if !written.doc.blocks.is_empty() => Ok(written.json.clone()),
        _ => attndoc::marshal_canonical(&seed_backing_doc(body)),
    }
}

#[expect(dead_code, reason = "the garden is not converted")]
pub fn seed_backing_hash(body: &SeedBody) -> String {
    seed_backing_canonical(body).map_or_else(
        |_| String::new(),
        |canonical| notebook::hash(canonical.as_bytes()),
    )
}

impl DocBacking {
    pub fn in_notebook(root: &str, rel: &str) -> DocBacking {
        let rel = filepath::clean(rel.strip_prefix('/').unwrap_or(rel));
        DocBacking::Local {
            root: filepath::clean(root),
            abs: filepath::join(&[root, &rel]),
            rel,
            notebook: true,
        }
    }

    fn outside_notebook(abs: String) -> DocBacking {
        DocBacking::Local {
            root: filepath::dir(&abs),
            rel: filepath::base(&abs).to_owned(),
            abs,
            notebook: false,
        }
    }

    /// The same document once the machine that has it goes by another id.
    pub fn rehosted(&self, old: &str, new: &str) -> Option<DocBacking> {
        let DocBacking::Remote {
            profile_id,
            host,
            path,
        } = self
        else {
            return None;
        };
        (host == old).then(|| DocBacking::Remote {
            profile_id: profile_id.clone(),
            host: new.to_owned(),
            path: path.clone(),
        })
    }

    pub fn key(&self) -> String {
        match self {
            DocBacking::Local { abs, .. } => abs.clone(),
            DocBacking::Remote { host, path, .. } => file_document_uri(host, path),
            DocBacking::Seed { seed_id, .. } => format!("attn://seed/{seed_id}"),
        }
    }

    pub fn display(&self) -> String {
        match self {
            DocBacking::Local {
                rel,
                notebook: true,
                ..
            } => rel.clone(),
            _ => self.path(),
        }
    }

    pub fn path(&self) -> String {
        match self {
            DocBacking::Local { abs, .. } => abs.clone(),
            DocBacking::Remote { path, .. } => path.clone(),
            DocBacking::Seed { seed_id, .. } => format!("seed:{seed_id}"),
        }
    }

    pub fn host(&self) -> &str {
        match self {
            DocBacking::Remote { host, .. } => host,
            _ => "",
        }
    }

    pub fn local_root(&self) -> &str {
        match self {
            DocBacking::Local { root, .. } => root,
            _ => "",
        }
    }

    #[expect(dead_code, reason = "the attn docs, which are converted next, use it")]
    pub fn rel(&self) -> &str {
        match self {
            DocBacking::Local { rel, .. } => rel,
            _ => "",
        }
    }

    /// The files of the document's folder.
    #[expect(dead_code, reason = "the attn docs, which are converted next, use it")]
    pub fn fs_store(&self, d: &Arc<Daemon>) -> fsdoc::Store {
        Self::store(d, self.local_root(), self.is_notebook())
    }

    pub fn is_notebook(&self) -> bool {
        matches!(self, DocBacking::Local { notebook: true, .. })
    }

    pub fn moved(&self, to: &str) -> DocBacking {
        match self {
            DocBacking::Local { root, notebook, .. } => {
                let rel = filepath::clean(to.strip_prefix('/').unwrap_or(to));
                DocBacking::Local {
                    root: root.clone(),
                    abs: filepath::join(&[root, &rel]),
                    rel,
                    notebook: *notebook,
                }
            }
            other => other.clone(),
        }
    }

    fn store(d: &Arc<Daemon>, root: &str, notebook: bool) -> fsdoc::Store {
        let store = d.fs_store(root);
        if notebook {
            store
        } else {
            store.with_dot_paths()
        }
    }

    /// The text, or none for a document that is not there. One that is not UTF-8 is refused: attn could only write it back
    /// altered.
    pub async fn read(&self, d: &Arc<Daemon>, ctx: &CancelCtx) -> Result<Option<String>, String> {
        let Some(content) = self.read_bytes(d, ctx).await? else {
            return Ok(None);
        };
        String::from_utf8(content).map(Some).map_err(|_| {
            let name = self.display();
            format!("{name} is not UTF-8 text, so attn does not edit it")
        })
    }

    /// The bytes, for what only shows the document.
    pub async fn read_bytes(
        &self,
        d: &Arc<Daemon>,
        ctx: &CancelCtx,
    ) -> Result<Option<Vec<u8>>, String> {
        match self {
            DocBacking::Local {
                root,
                rel,
                notebook,
                ..
            } => {
                let (store, rel) = (Self::store(d, root, *notebook), rel.clone());
                let read = files::outside(move |fs| {
                    if !store.exists(fs, &rel)? {
                        return Ok(None);
                    }
                    store.read(fs, &rel).map(|(content, _)| Some(content))
                });
                read.await
            }
            DocBacking::Remote {
                profile_id,
                host,
                path,
            } => {
                let (ctx, _ends) = ctx.with_timeout(CALL_LIMIT);
                let asked = TileDocumentReadMessage {
                    host: Some(host.clone()),
                    path: path.clone(),
                    profile_id: profile_id.clone(),
                    ..TileDocumentReadMessage::default()
                };
                let answer = d.call_tile_document_read(&ctx, asked).await;
                let refused = match answer {
                    Ok(document) => match document.error {
                        None => return Ok(Some(document.content.into_bytes())),
                        Some(err) => err,
                    },
                    Err(err) => err,
                };
                if is_tile_doc_not_found(&refused) {
                    Ok(None)
                } else {
                    Err(refused)
                }
            }
            DocBacking::Seed {
                profile_id,
                seed_id,
                ..
            } => {
                if !self.seed_is_in_profile(d, seed_id, profile_id).await {
                    return Ok(None);
                }
                let body = d.read_seed_body_doc(seed_id).await?;
                let canonical = seed_backing_canonical(&body)?;
                Ok(Some(canonical.into_bytes()))
            }
        }
    }

    async fn seed_is_in_profile(&self, d: &Arc<Daemon>, seed_id: &str, profile_id: &str) -> bool {
        let seed = d.read_seed(seed_id).await;
        seed.is_ok_and(|seed| profile_id.is_empty() || seed.profile_id == profile_id)
    }

    /// Writes over the text that has this hash, or over none for an empty one.
    pub async fn write(
        &self,
        d: &Arc<Daemon>,
        ctx: &CancelCtx,
        text: &str,
        base_hash: &str,
    ) -> Result<DocWrite, String> {
        match self {
            DocBacking::Local {
                root,
                rel,
                notebook,
                ..
            } => {
                let store = Self::store(d, root, *notebook);
                let (rel, text, base) = (rel.clone(), text.to_owned(), base_hash.to_owned());
                let write =
                    move |fs: &files::Fs| match store.write(fs, &rel, text.as_bytes(), &base) {
                        Ok(Written::Hash(hash)) => {
                            let own = SelfWrite {
                                rel,
                                hash: hash.clone(),
                            };
                            (Ok(DocWrite::Written { hash, version: 0 }), vec![own])
                        }
                        Ok(Written::Conflict { .. }) => (Ok(DocWrite::Conflict), Vec::new()),
                        Err(err) => (Err(err), Vec::new()),
                    };
                d.mutate_root(root, write).await
            }
            DocBacking::Remote {
                profile_id,
                host,
                path,
            } => {
                let (ctx, _ends) = ctx.with_timeout(CALL_LIMIT);
                let asked = TileDocumentWriteMessage {
                    host: Some(host.clone()),
                    path: path.clone(),
                    profile_id: profile_id.clone(),
                    content: text.to_owned(),
                    base_hash: (!base_hash.is_empty()).then(|| base_hash.to_owned()),
                    ..TileDocumentWriteMessage::default()
                };
                let answer = d.call_tile_document_write(&ctx, asked).await?;
                if !answer.success {
                    return Err(answer.error.unwrap_or_default());
                }
                if answer.conflict.unwrap_or_default() {
                    return Ok(DocWrite::Conflict);
                }
                Ok(DocWrite::Written {
                    hash: answer.hash.unwrap_or_default(),
                    version: answer.version.unwrap_or_default(),
                })
            }
            DocBacking::Seed {
                profile_id,
                seed_id,
                author,
            } => {
                if !self.seed_is_in_profile(d, seed_id, profile_id).await {
                    return Err(format!("seed {seed_id} not found"));
                }
                let next = attndoc::parse_strict(text)?;
                let commit =
                    d.commit_seed_inline_doc_edit(seed_id, next, text, base_hash, author.clone());
                match commit.await {
                    Ok(()) => Ok(DocWrite::Written {
                        hash: notebook::hash(text.as_bytes()),
                        version: 0,
                    }),
                    Err(garden::SeedBodyEdit::Conflict) => Ok(DocWrite::Conflict),
                    Err(garden::SeedBodyEdit::Failed(err)) => Err(err),
                }
            }
        }
    }

    pub async fn after_write(&self, d: &Arc<Daemon>, text: &str, hash: &str, version: i64) {
        match self {
            DocBacking::Local { abs, .. } => {
                d.sync_local_written_tile_document(abs, text, hash).await;
            }
            DocBacking::Remote {
                profile_id,
                host,
                path,
            } if version > 0 => {
                d.record_written_tile_document(host, path, profile_id, text, hash, version)
                    .await;
            }
            _ => {}
        }
    }

    pub async fn notify_changed(&self, d: &Arc<Daemon>) {
        if let DocBacking::Local { root, rel, .. } = self {
            let changed = std::slice::from_ref(rel);
            d.broadcast_fs_changed(root, "ui", changed).await;
        }
    }
}

impl Daemon {
    /// The machine that this names, or empty for this one.
    pub fn outpost(&self, host: &str) -> String {
        if host == self.store.machine_id() {
            String::new()
        } else {
            host.to_owned()
        }
    }

    pub async fn backing_from_stored_key(
        self: &Arc<Self>,
        profile_id: &str,
        key: &str,
    ) -> Option<DocBacking> {
        if let Some(rest) = key.strip_prefix("attn://file/") {
            let (path, host) = rest.split_once("?host=")?;
            let unescaped = |text| String::from_utf8(url::path_unescape(text).ok()?).ok();
            let path = unescaped(path).filter(|path| path.starts_with('/'))?;
            let host = unescaped(host).filter(|host| !host.is_empty())?;
            return Some(DocBacking::Remote {
                profile_id: profile_id.to_owned(),
                host,
                path: filepath::clean(&path),
            });
        }
        let clean = filepath::clean(key);
        if !filepath::is_abs(&clean) {
            return None;
        }
        if let Some(backing) = self.notebook_backing_of(profile_id, &clean).await {
            return Some(backing);
        }
        match self.allowed_document_write(profile_id, &clean).await {
            Ok(()) => Some(DocBacking::outside_notebook(clean)),
            Err(err) => {
                self.logf(&format!("live document {clean} stays closed: {err}"));
                None
            }
        }
    }

    async fn notebook_backing_of(
        self: &Arc<Self>,
        profile_id: &str,
        path: &str,
    ) -> Option<DocBacking> {
        let root = self.notebook_root(profile_id).await.ok()?;
        let rel = filepath::rel(&root, path)
            .ok()
            .filter(|rel| is_within(rel))?;
        let rel = fsdoc::clean_path(&rel).ok()?;
        Some(DocBacking::in_notebook(&root, &rel))
    }

    pub async fn resolve_doc_backing(
        self: &Arc<Self>,
        profile_id: &str,
        host: &str,
        path: &str,
        caller_dir: &str,
    ) -> Result<DocBacking, String> {
        let path = path.trim();
        if path.is_empty() {
            return Err("a document path is required".to_owned());
        }
        let host = self.outpost(host.trim());
        if !host.is_empty() {
            let path = match path.starts_with('/') {
                true => filepath::clean(path),
                false if caller_dir.starts_with('/') => filepath::join(&[caller_dir, path]),
                false => return Err(format!("the path must be absolute: {path}")),
            };
            if !is_supported_doc_path(&path) {
                return Err(unsupported(&path));
            }
            return Ok(DocBacking::Remote {
                profile_id: profile_id.to_owned(),
                host,
                path,
            });
        }
        let clean = match filepath::is_abs(path) {
            true => filepath::clean(path),
            false if !caller_dir.is_empty() => filepath::join(&[caller_dir, path]),
            false => {
                let root = self.notebook_root(profile_id).await?;
                let rel = fsdoc::clean_path(path)?;
                if !is_supported_doc_path(&rel) {
                    return Err(unsupported(&rel));
                }
                return Ok(DocBacking::in_notebook(&root, &rel));
            }
        };
        if !is_supported_doc_path(&clean) {
            return Err(unsupported(&clean));
        }
        if let Some(backing) = self.notebook_backing_of(profile_id, &clean).await {
            return Ok(backing);
        }
        self.allowed_document_write(profile_id, &clean).await?;
        Ok(DocBacking::outside_notebook(clean))
    }
}
