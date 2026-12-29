//! The files below a folder that a client names, for reading and writing.

use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::fsdoc;
use attn_documents::fsdoc::Written;
use attn_documents::notebook::SelfWrite;
use attn_protocol::{
    FsChangedMessage, FsEntry, FsExistsManyMessage, FsExistsManyResultMessage, FsExistsMessage,
    FsExistsResult, FsExistsResultMessage, FsListMessage, FsListResultMessage, FsReadMessage,
    FsReadResult, FsReadResultMessage, FsWriteMessage, FsWriteResult, FsWriteResultMessage,
};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::receive::{Beside, From, Recovery, Rules, Scope, within_profile};
use attn_rt::{files, golang};

use crate::prelude::*;
use attnd_base::daemon::settings_registry::normalize_external_root;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const ROOT_OUTSIDE_APP: &str = "fs root requires the authenticated attn app client";

const SAVE_FOR_ANOTHER_PROFILE: &str =
    "saving a file for another profile requires the authenticated attn app client";

/// The handler itself keeps the command to what the shown profile may see.
pub fn of_shown_profile<M: Sync>() -> Scope<Daemon, M> {
    within_profile(|_: &Daemon, _, _| Box::pin(async { Ok(()) }))
}

pub fn register(f: &mut Features) {
    macro_rules! serve {
        ($($handler:expr),+ $(,)?) => {
            $(f.commands.app($handler, Beside, of_shown_profile(), Recovery::Served, Rules::default());)+
        };
    }
    serve!(
        Daemon::fs_list,
        Daemon::fs_read,
        Daemon::fs_write,
        Daemon::fs_exists,
        Daemon::fs_exists_many,
    );
}

fn wire(entry: fsdoc::Entry) -> FsEntry {
    FsEntry {
        path: entry.path,
        name: entry.name,
        is_dir: entry.is_dir,
        size: entry.size as i64,
        modified: (!entry.modified.is_empty()).then_some(entry.modified),
    }
}

#[methods]
impl Daemon {
    /// The folder that a command names, or the Notebook of the profile that its client showed.
    pub async fn resolve_fs_root(
        &self,
        from: &From<Self>,
        raw: Option<&str>,
    ) -> Result<String, String> {
        let raw = raw.unwrap_or_default();
        if !raw.trim().is_empty() && !from.client.is_trusted() {
            return Err(ROOT_OUTSIDE_APP.to_owned());
        }
        self.fs_root_in(&from.profile, raw).await
    }

    pub async fn fs_root_in(&self, profile_id: &str, raw: &str) -> Result<String, String> {
        if raw.trim().is_empty() {
            return self.notebook_root(profile_id).await;
        }
        if self.file_cache().brought_for(profile_id, raw) {
            return Ok(filepath::clean(raw));
        }
        let raw = raw.to_owned();
        let resolved = files::outside(move |fs| normalize_external_root(fs, &raw)).await;
        resolved.map_err(|err| format!("fs root {err}"))
    }

    async fn fs_store_for(
        self: &Arc<Self>,
        from: &From<Self>,
        root: Option<&str>,
    ) -> Result<fsdoc::Store, String> {
        let root = self.resolve_fs_root(from, root).await?;
        Ok(self.watched_fs_store(&from.profile, &root).await)
    }

    /// A save goes to the profile that its text was made in, also when the client shows another one by now.
    async fn fs_store_for_save(
        self: &Arc<Self>,
        from: &From<Self>,
        msg: &FsWriteMessage,
    ) -> Result<fsdoc::Store, String> {
        let trusted = from.client.is_trusted();
        let raw = msg.root.as_deref().unwrap_or_default();
        let made_in = msg.profile_id.as_deref().filter(|made| !made.is_empty());
        let profile = made_in.unwrap_or(&from.profile);
        if profile != from.profile && !trusted {
            return Err(SAVE_FOR_ANOTHER_PROFILE.to_owned());
        }
        if !raw.trim().is_empty() && !trusted {
            return Err(ROOT_OUTSIDE_APP.to_owned());
        }
        let root = self.fs_root_in(profile, raw).await?;
        Ok(self.watched_fs_store(profile, &root).await)
    }

    async fn watched_fs_store(self: &Arc<Self>, profile_id: &str, root: &str) -> fsdoc::Store {
        if self.is_notebook_root(root).await {
            self.ensure_notebook_watcher(root).await;
        }
        self.fs_store_in(profile_id, root).await
    }

    pub async fn fs_store_in(&self, profile_id: &str, root: &str) -> fsdoc::Store {
        let others = self.notebooks_of_others(profile_id).await;
        self.fs_store(root)
            .refusing(move |fs, path| others.refuse(fs, path))
    }

    pub fn fs_store(&self, root: &str) -> fsdoc::Store {
        let root = filepath::clean(root);
        let mut stores = self.desktops_files.stores.0.lock();
        let store = stores
            .entry(root)
            .or_insert_with_key(|root| fsdoc::Store::new(root));
        store.clone()
    }

    pub async fn broadcast_fs_changed(
        self: &Arc<Self>,
        root: &str,
        origin: &str,
        paths: &[String],
    ) {
        let message = FsChangedMessage {
            origin: origin.to_owned(),
            paths: paths.to_vec(),
            root: root.to_owned(),
            ..FsChangedMessage::default()
        };
        if self.is_notebook_root(root).await {
            self.send_fs_changed_to_notebook_clients(&message).await;
        }
        self.send_fs_changed_to_watchers(&message).await;
        self.files_changed_for_bots(root, paths).await;
    }

    async fn send_fs_changed_to_notebook_clients(&self, message: &FsChangedMessage) {
        let mut roots: HashMap<String, String> = HashMap::new();
        #[expect(
            clippy::disallowed_methods,
            reason = "a client gets it when the folder is its own profile's notebook"
        )]
        let clients = self.hub.clients();
        for client in clients {
            let profile = client.selected_profile();
            if !roots.contains_key(&profile) {
                let own = self.notebook_root(&profile).await.unwrap_or_default();
                roots.insert(profile.clone(), own);
            }
            if roots[&profile] == message.root {
                self.send_to_client(&client, message);
            }
        }
    }

    async fn fs_list(self: Arc<Self>, from: From<Self>, msg: FsListMessage) {
        let listed = match self.fs_store_for(&from, msg.root.as_deref()).await {
            Ok(store) => {
                let path = msg.path.unwrap_or_default();
                files::outside(move |fs| store.list(fs, &path)).await
            }
            Err(err) => Err(err),
        };
        let mut answer = FsListResultMessage {
            request_id: msg.request_id.unwrap_or_default(),
            success: listed.is_ok(),
            ..FsListResultMessage::default()
        };
        match listed {
            Ok(entries) if entries.is_empty() => {}
            Ok(entries) => answer.entries = Some(entries.into_iter().map(wire).collect()),
            Err(err) => answer.error = Some(err),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn fs_read(self: Arc<Self>, from: From<Self>, msg: FsReadMessage) {
        let read = match self.fs_store_for(&from, msg.root.as_deref()).await {
            Ok(store) => {
                let path = msg.path;
                files::outside(move |fs| {
                    let (content, hash) = store.read(fs, &path)?;
                    let content = golang::tolerant_text(&content).into_owned();
                    Ok(FsReadResult {
                        path,
                        content,
                        hash,
                    })
                })
                .await
            }
            Err(err) => Err(err),
        };
        let answer = FsReadResultMessage {
            request_id: msg.request_id.unwrap_or_default(),
            success: read.is_ok(),
            error: read.as_ref().err().cloned(),
            result: read.ok(),
            ..FsReadResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn fs_write(self: Arc<Self>, from: From<Self>, msg: FsWriteMessage) {
        let request_id = msg.request_id.clone().unwrap_or_default();
        let written = self.write_file(&from, msg).await;
        let answer = FsWriteResultMessage {
            request_id,
            success: written.is_ok(),
            error: written.as_ref().err().cloned(),
            result: written.ok(),
            ..FsWriteResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn write_file(
        self: &Arc<Self>,
        from: &From<Self>,
        msg: FsWriteMessage,
    ) -> Result<FsWriteResult, String> {
        let store = self.fs_store_for_save(from, &msg).await?;
        let root = store.root().to_owned();
        let changed = fsdoc::clean_path(&msg.path)?;
        let (cache, named) = (
            self.file_cache().clone(),
            filepath::join(&[&root, &changed]),
        );
        if files::outside(move |fs| cache.holds(fs, &named)).await {
            return Err(format!(
                "{} is a copy that attn brought from another machine; change it there",
                filepath::base(&msg.path)
            ));
        }
        let base_hash = msg.base_hash.unwrap_or_default();
        let content: Arc<str> = msg.content.into();
        let (path, text, rel) = (msg.path, content.clone(), changed.clone());
        let write = move |fs: &Fs| {
            let written = store.write(fs, &path, text.as_bytes(), &base_hash);
            let own = match &written {
                Ok(Written::Hash(hash)) => vec![SelfWrite {
                    rel,
                    hash: hash.clone(),
                }],
                _ => Vec::new(),
            };
            (written, own)
        };
        match self.mutate_root(&root, write).await? {
            Written::Conflict { current_hash } => Ok(FsWriteResult {
                path: changed,
                conflict: true,
                current_hash: (!current_hash.is_empty()).then_some(current_hash),
                hash: None,
            }),
            Written::Hash(hash) => {
                self.broadcast_fs_changed(&root, "ui", std::slice::from_ref(&changed))
                    .await;
                let at = filepath::join(&[&root, &changed]);
                self.sync_local_written_tile_document(&at, &content, &hash)
                    .await;
                Ok(FsWriteResult {
                    path: changed,
                    hash: Some(hash),
                    ..FsWriteResult::default()
                })
            }
        }
    }

    async fn fs_exists(self: Arc<Self>, from: From<Self>, msg: FsExistsMessage) {
        let found = match self.fs_store_for(&from, msg.root.as_deref()).await {
            Ok(store) => {
                let path = msg.path;
                files::outside(move |fs| {
                    let exists = store.exists(fs, &path)?;
                    Ok(FsExistsResult { path, exists })
                })
                .await
            }
            Err(err) => Err(err),
        };
        let answer = FsExistsResultMessage {
            request_id: msg.request_id.unwrap_or_default(),
            success: found.is_ok(),
            error: found.as_ref().err().cloned(),
            result: found.ok(),
            ..FsExistsResultMessage::default()
        };
        self.send_to_client(&from.client, &answer);
    }

    /// Leaves out the paths that it cannot look for.
    async fn fs_exists_many(self: Arc<Self>, from: From<Self>, msg: FsExistsManyMessage) {
        let mut answer = FsExistsManyResultMessage {
            request_id: msg.request_id.unwrap_or_default(),
            ..FsExistsManyResultMessage::default()
        };
        match self.fs_store_for(&from, msg.root.as_deref()).await {
            Ok(store) => {
                let look = move |fs: &Fs| -> Vec<FsExistsResult> {
                    let paths = msg.paths.into_iter();
                    paths
                        .filter_map(|path| {
                            let exists = store.exists(fs, &path).ok()?;
                            Some(FsExistsResult { path, exists })
                        })
                        .collect()
                };
                let found = files::outside(move |fs| look(fs)).await;
                answer.success = true;
                answer.results = (!found.is_empty()).then_some(found);
            }
            Err(err) => answer.error = Some(err),
        }
        self.send_to_client(&from.client, &answer);
    }
}
