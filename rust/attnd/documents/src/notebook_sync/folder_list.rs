//! Which folders sync: the home lists them, and an outpost makes a copy of each.

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::SystemTime;

use attn_documents::notebook;
use attn_documents::notebook::outpost_copy_root;
use attn_links::bridge::Conn;
use attn_protocol::{NotebookFoldersMessage, NotebookSyncFolder, ProfileID};
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, files, golang};

use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_base::home::home_move_unit::{at, write_private};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::documents::notebook_folders::NotebookFolder;
use attnd_state::documents::notebook_sync::Known;
use attnd_state::documents::notebook_sync::state::{FolderState, NotebookState};

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::receive_notebook_folders);
}

fn compact_stamp(at: SystemTime) -> String {
    let t = golang::civil_utc(at);
    let nanos = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}.{nanos:09}Z",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    )
}

fn is_well_formed(folder: &NotebookSyncFolder) -> bool {
    let (id, key, name) = (&folder.id, &folder.key, &folder.name);
    id.starts_with("notebook-")
        && id.ends_with(&format!("-{key}"))
        && key.len() == 8
        && key.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        && !name.is_empty()
        && notebook::copy_name(name) == *name
}

fn list_outpost_folders(
    state: &mut NotebookState,
    base: &str,
    listed: Vec<NotebookSyncFolder>,
) -> Result<(), String> {
    let folders = state.folders_mut();
    for entry in folders.values_mut() {
        entry.profiles.clear();
        entry.own_instructions.clear();
    }
    for folder in listed {
        if !is_well_formed(&folder) {
            let id = quote(&folder.id);
            return Err(format!("the home sent a malformed Notebook folder {id}"));
        }
        let entry = folders.entry(folder.id).or_default();
        if entry.root.is_empty() || entry.epoch != folder.epoch {
            *entry = FolderState {
                root: outpost_copy_root(base, &folder.name, &folder.key),
                epoch: folder.epoch,
                ..FolderState::default()
            };
        }
        let ids = |ids: Vec<ProfileID>| ids.into_iter().map(ProfileID::into_inner).collect();
        entry.profiles = ids(folder.profiles);
        entry.own_instructions = ids(folder.own_instructions.unwrap_or_default());
    }
    Ok(())
}

#[methods]
impl Daemon {
    /// Keeps the list for the outposts, and tells them when it changed.
    pub(super) fn set_home_notebook_folders(&self, listed: &[NotebookFolder]) {
        let sync = self.notebook_sync();
        let mut known = sync.known.lock();
        let stamped = listed.iter().map(|folder| NotebookFolder {
            epoch: known
                .folder(&folder.id)
                .map(|entry| entry.epoch.clone())
                .unwrap_or_default(),
            ..folder.clone()
        });
        let stamped = Some(stamped.collect());
        if known.folders != stamped {
            known.folders = stamped;
            sync.folders_changed.send_replace(());
        }
    }

    /// Makes the folder ready for its first sync. At an outpost, files that are in the way move beside it.
    pub(super) async fn prepare_notebook_folder(
        &self,
        id: &str,
        entry: &FolderState,
    ) -> Result<(), String> {
        let (root, mut previous) = (entry.root.clone(), entry.previous_root.clone());
        if previous.is_empty() && self.enrollment_status().is_outpost() {
            let looking = root.clone();
            let holds_files = files::outside(move |fs| match fs.read_dir(&looking) {
                Ok(entries) => Ok(!entries.is_empty()),
                Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
                Err(err) => Err(at("open", &looking)(err)),
            });
            if holds_files.await? {
                let stamp = compact_stamp(self.clock.wall());
                previous = format!("{root}.before-sync-{stamp}");
                let kept = previous.clone();
                self.change_notebook_folder(id, |entry| entry.previous_root = kept)
                    .await?;
            }
        }
        let prepare = move |fs: &files::Outside| {
            if !previous.is_empty() {
                match fs.symlink_metadata(&previous) {
                    Ok(_) => {}
                    Err(err) if err.kind() == ErrorKind::NotFound => {
                        fs.rename(&root, &previous).map_err(|err| {
                            format!("rename {root} {previous}: {}", golang::text::os_error(&err))
                        })?
                    }
                    Err(err) => return Err(at("lstat", &previous)(err)),
                }
            }
            let marks = filepath::join(&[&root, ".attn"]);
            fs.create_dir_all(&marks, 0o700)
                .map_err(at("mkdir", &marks))?;
            write_private(fs, &filepath::join(&[&marks, "notebook-sync"]), b"")
        };
        files::outside(prepare).await?;
        self.change_notebook_folder(id, |entry| entry.initialized = true)
            .await
    }

    async fn change_notebook_folder(
        &self,
        id: &str,
        change: impl FnOnce(&mut FolderState) + Send + 'static,
    ) -> Result<(), String> {
        let id = id.to_owned();
        let change = move |_: &Known, state: &mut NotebookState| {
            let entry = state.folders_mut().get_mut(&id).ok_or_else(|| {
                format!("the Notebook folder {id} left while it was being prepared")
            })?;
            change(entry);
            Ok(())
        };
        self.change_notebook_state(change).await
    }

    async fn set_notebook_folders_rejection(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        reason: &str,
    ) {
        let (sync, peer) = (self.notebook_sync(), &conn.peer().daemon_id);
        {
            let mut known = sync.known.lock();
            let before = known.rejections.get(peer).map_or("", |reason| reason);
            if ctx.err().is_some() || before == reason {
                return;
            }
            match reason {
                "" => known.rejections.remove(peer),
                reason => known.rejections.insert(peer.clone(), reason.into()),
            };
        }
        sync.tell_changed();
        self.refresh_notebook_rows().await;
    }

    async fn receive_notebook_folders(
        self: Arc<Self>,
        _: CancelCtx,
        m: NotebookFoldersMessage,
    ) -> Result<Nothing, PartError> {
        let status = self.enrollment_status();
        if status.is_home() {
            return Err("only the home sends the Notebook folder list".into());
        }
        let base = files::outside(|fs| notebook::instance_root(fs)).await?;
        {
            let _configuring = self.notebook_sync().configuring.lock().await;
            self.load_notebook_state(&self.notebook_home(&status))
                .await?;
            let list = move |_: &Known, state: &mut NotebookState| {
                list_outpost_folders(state, &base, m.folders)
            };
            self.change_notebook_state(list).await?;
        }
        self.configure_notebook_sync().await;
        Ok(Nothing {})
    }
}
