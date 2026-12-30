//! The change from the Go engine to attnsync. The Go index says which files two machines both had, so that the first
//! comparison can tell an edit from an old file. attnsync reads it once, and leaves it where it is.

use std::io::ErrorKind;
use std::time::SystemTime;

use attn_foundation::crashpoint;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;

use crate::attnsync::{Before, table_id};
use crate::prelude::*;
use attnd_base::home::home_move_unit::at;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::notebook_sync::state::{FolderState, NotebookState};
use attnd_state::documents::notebook_sync::{Folders, Known};

/// Names the files of the Go index with their sizes and times. The Go engine writes there whatever it syncs, so an index
/// that has not changed has synced nothing since. Empty without an index.
fn index_mark(fs: &Fs, dir: &str) -> Result<String, String> {
    let entries = match fs.read_dir(dir) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(String::new()),
        entries => entries.map_err(at("open", dir))?,
    };
    let mut files = Vec::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with("-shm") {
            continue;
        }
        let info = entry.metadata().map_err(at("lstat", &name))?;
        let written = info.modified().map_err(at("lstat", &name))?;
        let written = written.duration_since(SystemTime::UNIX_EPOCH);
        let written = written.unwrap_or_default().as_nanos();
        files.push(format!("{name} {} {written}", info.len()));
    }
    files.sort();
    Ok(files.join("\n"))
}

/// What the engine has to hear about the time of the Go engine. A home may only say it of itself.
pub fn before_attnsync(
    entry: &FolderState,
    is_home: bool,
    own: &str,
    index: &str,
) -> Option<Before> {
    let home = &entry.go_home;
    if home.is_empty() || is_home && home != own {
        return None;
    }
    Some(Before {
        home: home.clone(),
        index: (!is_home).then(|| index.to_owned()),
    })
}

#[methods]
impl Daemon {
    pub(super) fn go_index_dir(&self) -> String {
        filepath::join(&[&self.notebook_sync_dir(), "index"])
    }

    pub(super) fn attnsync_dir(&self) -> String {
        filepath::join(&[&self.notebook_sync_dir(), "attnsync"])
    }

    /// Starts anew from the Go index if the Go engine synced last. What attnsync knew before that is too old. An index that
    /// is gone has synced nothing.
    pub(super) async fn change_over_from_go(&self, is_home: bool) -> Result<(), String> {
        let (index, tables) = (self.go_index_dir(), self.attnsync_dir());
        let own = self.daemon_instance_id.clone();
        let mark = files::run(move |fs| index_mark(fs, &index)).await?;
        let synced_nothing = |state: &NotebookState| {
            let before = state.go_index.as_ref();
            before.is_some_and(|before| mark.is_empty() || *before == mark)
        };
        if self
            .notebook_sync()
            .known
            .lock()
            .state
            .as_ref()
            .is_some_and(synced_nothing)
        {
            return Ok(());
        }
        let clear = move |fs: &Fs| match fs.remove_dir_all(&tables) {
            Err(err) if err.kind() != ErrorKind::NotFound => Err(at("remove", &tables)(err)),
            _ => Ok(()),
        };
        files::run(clear).await?;
        let change = move |_: &Known, state: &mut NotebookState| {
            let home = match is_home {
                true => own,
                false => state.home_device.clone(),
            };
            let has_index = !mark.is_empty();
            for entry in state.folders_mut().values_mut() {
                entry.go_home = match has_index && entry.initialized {
                    true => home.clone(),
                    false => String::new(),
                };
            }
            state.go_index = Some(mark);
            Ok(())
        };
        self.change_notebook_state(change).await?;
        crashpoint::at("notebook-sync-changed-over").await;
        Ok(())
    }

    /// From the first time that two machines are in sync, the tables know more than the Go index. A machine that lost its
    /// table later must not go by the index again.
    pub(super) async fn forget_go_home(&self, folders: Vec<String>) -> Result<(), String> {
        let change = move |_: &Known, state: &mut NotebookState| {
            for id in &folders {
                if let Some(entry) = state.folders_mut().get_mut(id) {
                    entry.go_home.clear();
                }
            }
            Ok(())
        };
        self.change_notebook_state(change).await
    }

    /// Removes what attnsync knew about folders that left the sync.
    pub(super) async fn forget_attnsync_tables(&self, leaving: &Folders) -> Result<(), String> {
        let tables: Vec<String> = {
            let known = self.notebook_sync().known.lock();
            let table = |id: &String| Some(table_id(id, &known.folder(id)?.epoch) + ".");
            leaving.keys().filter_map(table).collect()
        };
        let dir = self.attnsync_dir();
        let remove = move |fs: &Fs| {
            let entries = match fs.read_dir(&dir) {
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
                entries => entries.map_err(at("open", &dir))?,
            };
            for entry in entries {
                let name = entry.file_name().to_string_lossy().into_owned();
                if tables.iter().any(|table| name.starts_with(table)) {
                    fs.remove_file(entry.path()).map_err(at("remove", &name))?;
                }
            }
            Ok(())
        };
        files::run(remove).await
    }
}
