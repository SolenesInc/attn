//! What this machine keeps on its disk about the Notebook folders that it syncs.

use std::collections::BTreeMap;
use std::io::{ErrorKind, Write};
use std::sync::Arc;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::{files, gojson, golang};

use crate::prelude::*;
use attnd_base::home::home_move_unit::at;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::notebook_sync::Known;
use attnd_state::documents::notebook_sync::state::{FolderReport, FolderState, NotebookState};
use attnd_state::documents::sync_engine::FolderStatus;

const STATE_FILE: &str = "state.json";

#[methods]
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

#[methods]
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

#[methods]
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

    pub(super) fn notebook_sync(
        &self,
    ) -> &Arc<attnd_state::documents::notebook_sync::NotebookSync> {
        &self.open_documents.sync
    }
}
