//! What this machine keeps on its disk about the Notebook folders that it syncs. The Go daemon reads and writes the same file.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::sync::Arc;

use attn_rt::files::{self, Fs};
use attn_rt::gojson;
use attn_rt::golang::{self, filepath, zero_if_null};
use serde::{Deserialize, Serialize};

use super::Known;
use crate::daemon::Daemon;
use crate::documents::sync_engine::FolderStatus;
use crate::home::at;

const STATE_FILE: &str = "state.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct NotebookState {
    #[serde(deserialize_with = "zero_if_null")]
    pub home: String,
    #[serde(
        skip_serializing_if = "String::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub home_device: String,
    /// None in a file from before a home synced more than one folder.
    pub folders: Option<BTreeMap<String, FolderState>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct FolderState {
    #[serde(deserialize_with = "zero_if_null")]
    pub root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub epoch: String,
    /// Where the files went that were in the folder before its first sync.
    #[serde(deserialize_with = "zero_if_null")]
    pub previous_root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub initialized: bool,
    /// The daemons with which a first sync has completed.
    #[serde(deserialize_with = "zero_if_null")]
    pub completed: BTreeMap<String, bool>,
    /// Where each outpost has its copy.
    #[serde(
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub copies: BTreeMap<String, String>,
    /// The profiles that use the folder. Without any it leaves the sync.
    #[serde(deserialize_with = "zero_if_null")]
    pub profiles: Vec<String>,
}

impl NotebookState {
    pub fn folder(&self, id: &str) -> Option<&FolderState> {
        self.folders.as_ref()?.get(id)
    }

    pub fn folders(&self) -> impl Iterator<Item = (&String, &FolderState)> {
        self.folders.iter().flatten()
    }

    pub fn folders_mut(&mut self) -> &mut BTreeMap<String, FolderState> {
        self.folders.get_or_insert_default()
    }
}

/// How the outpost says that its folders stand, in the JSON of the Go daemon.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Report {
    #[serde(deserialize_with = "zero_if_null")]
    pub folders: BTreeMap<String, FolderReport>,
    #[serde(deserialize_with = "zero_if_null")]
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct FolderReport {
    #[serde(deserialize_with = "zero_if_null")]
    pub root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub previous_root: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub scan_complete: bool,
    #[serde(deserialize_with = "zero_if_null")]
    pub local_sequence: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub peer_sequence: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub need_items: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub need_deletes: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub need_bytes: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub error: String,
}

impl FolderReport {
    pub fn of(folder: &FolderState, status: FolderStatus) -> FolderReport {
        FolderReport {
            root: folder.root.clone(),
            previous_root: folder.previous_root.clone(),
            scan_complete: status.scan_complete,
            local_sequence: status.local_sequence,
            peer_sequence: status.peer_sequence,
            need_items: status.need_items,
            need_deletes: status.need_deletes,
            need_bytes: status.need_bytes,
            error: status.error,
        }
    }
}

fn read(fs: &Fs, dir: &str) -> Result<Option<NotebookState>, String> {
    let path = filepath::join(&[dir, STATE_FILE]);
    match fs.read(&path) {
        Ok(written) => gojson::parse(&written)
            .map(Some)
            .map_err(|err| err.to_string()),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(at("open", &path)(err)),
    }
}

fn write(fs: &Fs, dir: &str, state: &NotebookState) -> Result<(), String> {
    let written = golang::json(state).map_err(|err| err.to_string())?;
    fs.create_dir_all(dir, 0o700).map_err(at("mkdir", dir))?;
    let (mut file, unfinished) = fs.create_temp(dir, ".state-").map_err(at("open", dir))?;
    let path = filepath::join(&[dir, STATE_FILE]);
    let saved = file
        .write_all(written.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| files::close(file))
        .and_then(|()| fs.rename(&unfinished, &path));
    if let Err(err) = saved {
        let _ = fs.remove_file(&unfinished);
        return Err(at("write", &path)(err));
    }
    let dir_file = fs.open(std::fs::OpenOptions::new().read(true), dir);
    dir_file
        .and_then(|dir| dir.sync_all())
        .map_err(at("sync", dir))
}

impl Daemon {
    pub(super) fn notebook_sync_dir(&self) -> String {
        filepath::join(&[&self.data_root.to_string_lossy(), "notebook-sync"])
    }

    /// Reads what this machine kept for the home. What it kept for another home goes, with the index.
    pub(super) async fn load_notebook_state(&self, home: &str) -> Result<(), String> {
        let (sync, dir, home) = (
            self.notebook_sync().clone(),
            self.notebook_sync_dir(),
            home.to_owned(),
        );
        let saving = sync.saving.clone().lock_owned().await;
        if sync.known.lock().state_of(&home).is_some() {
            return Ok(());
        }
        let load = move |fs: &Fs| {
            let _saving = saving;
            let kept = read(fs, &dir)?;
            let is_of_home = |kept: &NotebookState| kept.home == home && kept.folders.is_some();
            if kept.as_ref().is_some_and(|kept| !is_of_home(kept)) {
                fs.remove_dir_all(&dir).map_err(at("remove", &dir))?;
            }
            let state = kept.filter(is_of_home).unwrap_or_else(|| NotebookState {
                home: home.clone(),
                folders: Some(BTreeMap::new()),
                ..NotebookState::default()
            });
            sync.known.lock().state = Some(state);
            Ok(())
        };
        files::run(load).await
    }

    /// What the disk holds, also before the sync has read it.
    pub(super) async fn kept_notebook_state(&self) -> Result<Option<NotebookState>, String> {
        let known = self.notebook_sync().known.lock().state.clone();
        if known.is_some() {
            return Ok(known);
        }
        let dir = self.notebook_sync_dir();
        files::run(move |fs| read(fs, &dir)).await
    }

    /// The only way to change what is kept. It is on the disk before anything reads it, and a caller that leaves does not
    /// undo it. Once the state is forgotten there is nothing to change.
    pub(super) async fn change_notebook_state(
        &self,
        change: impl FnOnce(&Known, &mut NotebookState) -> Result<(), String> + Send + 'static,
    ) -> Result<(), String> {
        let (sync, dir) = (self.notebook_sync().clone(), self.notebook_sync_dir());
        let saving = sync.saving.clone().lock_owned().await;
        let save = move |fs: &Fs| {
            let _saving = saving;
            let state = {
                let known = sync.known.lock();
                let Some(mut state) = known.state.clone() else {
                    return Ok(());
                };
                change(&known, &mut state)?;
                if known.state.as_ref() == Some(&state) {
                    return Ok(());
                }
                state
            };
            write(fs, &dir, &state)?;
            sync.known.lock().state = Some(state);
            Ok(())
        };
        files::run(save).await
    }

    /// Forgets the index and everything else that the sync kept.
    pub(super) async fn remove_notebook_state(&self) -> Result<(), String> {
        let (sync, dir) = (self.notebook_sync().clone(), self.notebook_sync_dir());
        let saving = sync.saving.clone().lock_owned().await;
        let remove = move |fs: &Fs| {
            let _saving = saving;
            sync.known.lock().state = None;
            match fs.remove_dir_all(&dir) {
                Err(err) if err.kind() != ErrorKind::NotFound => Err(at("remove", &dir)(err)),
                _ => Ok(()),
            }
        };
        files::run(remove).await
    }

    pub(super) fn notebook_sync(&self) -> &Arc<super::NotebookSync> {
        &self.open_documents.sync
    }
}
