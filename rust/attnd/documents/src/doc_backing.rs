use std::sync::Arc;

use attn_documents::fsdoc;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{filepath, url};

use crate::notebook::is_within;
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::doc_backing::DocBacking;

fn is_supported_doc_path(path: &str) -> bool {
    matches!(to_lower(filepath::ext(path)).as_str(), ".md" | ".attndoc")
}

fn unsupported(path: &str) -> String {
    format!("{path} is not a markdown or attn doc file")
}

#[methods]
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

    pub fn rel(&self) -> &str {
        match self {
            DocBacking::Local { rel, .. } => rel,
            _ => "",
        }
    }

    /// The files of the document's folder.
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
}

#[methods]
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
