use std::sync::Arc;

use attn_documents::fsdoc::Written;
use attn_documents::notebook::SelfWrite;
use attn_documents::{attndoc, fsdoc, notebook};
use attn_protocol::{TileDocumentReadMessage, TileDocumentWriteMessage};
use attn_rt::{CancelCtx, files};

use crate::prelude::*;
use attnd_base::documents::doc_backing::{
    CALL_LIMIT, DocWrite, is_tile_doc_not_found, seed_backing_canonical,
};
use attnd_base::garden::error as garden;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::doc_backing::DocBacking;

#[methods]
impl DocBacking {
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
                let body = d.read_seed_body_doc(seed_id).await;
                let body = body.map_err(|err| err.to_string())?;
                let canonical = seed_backing_canonical(&body)?;
                Ok(Some(canonical.into_bytes()))
            }
        }
    }

    async fn seed_is_in_profile(&self, d: &Arc<Daemon>, seed_id: &str, profile_id: &str) -> bool {
        let seed = d.read_seed(seed_id).await;
        seed.is_ok_and(|(seed, _)| profile_id.is_empty() || seed.profile_id == profile_id)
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
                let commit = d.commit_inline_body_edit(
                    seed_id,
                    next,
                    text.into(),
                    base_hash,
                    author.as_ref(),
                );
                match commit.await {
                    Ok(()) => Ok(DocWrite::Written {
                        hash: notebook::hash(text.as_bytes()),
                        version: 0,
                    }),
                    Err(garden::Error::BodyMoved(_)) => Ok(DocWrite::Conflict),
                    Err(err) => Err(err.to_string()),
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
                d.record_written_tile_document(host, path, profile_id, text, hash, version);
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
