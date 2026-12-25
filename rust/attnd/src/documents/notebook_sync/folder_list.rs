//! Which folders sync: the home lists them, and an outpost makes a copy of each.

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::SystemTime;

use attn_documents::notebook::{self, outpost_copy_root};
use attn_links::bridge::{Conn, RECONNECT_INTERVAL, REFUSED_RETRY_INTERVAL, Route};
use attn_protocol::{NotebookFoldersMessage, NotebookSyncFolder};
use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::{self, filepath, quote};
use attn_rt::receive::PartError;

use super::state::{FolderState, NotebookState};
use super::{Known, NotebookFolder};
use crate::daemon::{BRIDGE_CALL, Daemon, Features, Nothing};
use crate::home::{at, write_private};

const RETRY_TIMER: &str = "notebook-folders-retry";

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::receive_notebook_folders);
}

fn wire(folders: &[NotebookFolder]) -> Vec<NotebookSyncFolder> {
    let folders = folders.iter().map(|folder| NotebookSyncFolder {
        epoch: folder.epoch.clone(),
        id: folder.id.clone(),
        key: folder.key.clone(),
        name: folder.name.clone(),
        profiles: folder.profiles.clone(),
    });
    folders.collect()
}

/// Whether an outpost that was sent the first list knows the second.
fn tells_the_same(sent: &[NotebookSyncFolder], now: &[NotebookSyncFolder]) -> bool {
    let told = |folder: &NotebookSyncFolder| {
        (
            folder.id.clone(),
            folder.epoch.clone(),
            folder.profiles.clone(),
        )
    };
    sent.iter().map(told).eq(now.iter().map(told))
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
        entry.profiles = folder.profiles;
    }
    Ok(())
}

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

    /// Tells the outpost which folders the Notebook syncs. `told` runs once it knows.
    pub async fn push_notebook_folders(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        conn: &Conn,
        told: impl Fn() + Send,
    ) {
        let sync = self.notebook_sync();
        let mut sent: Option<Vec<NotebookSyncFolder>> = None;
        let (mut failed, mut backoff) = (false, RECONNECT_INTERVAL);
        while self.role.wait_active(ctx).await {
            let mut changed = sync.folders_changed.subscribe();
            let folders = sync.known.lock().folders.as_deref().map(wire);
            let mut retry = None;
            let news = folders.filter(|now| {
                failed || !sent.as_ref().is_some_and(|sent| tells_the_same(sent, now))
            });
            if let Some(folders) = news {
                let message = NotebookFoldersMessage {
                    folders: folders.clone(),
                    ..NotebookFoldersMessage::default()
                };
                match conn.call(ctx, BRIDGE_CALL, &message, &Route::new()).await {
                    Ok(_) => {
                        self.set_notebook_folders_rejection(ctx, conn, "").await;
                        if sent.replace(folders).is_none() {
                            told();
                        }
                        (failed, backoff) = (false, RECONNECT_INTERVAL);
                    }
                    Err(_) if ctx.err().is_some() => return,
                    Err(err) => {
                        self.logf(&format!("Notebook folders for {}: {err}", conn.peer().name));
                        if let Some(rejected) = err.call_rejected() {
                            self.set_notebook_folders_rejection(ctx, conn, &rejected.reason)
                                .await;
                        }
                        failed = true;
                        retry = Some(self.clock.new_timer(RETRY_TIMER, backoff));
                        backoff = (backoff * 2).min(REFUSED_RETRY_INTERVAL);
                    }
                }
            }
            let retried = async {
                match &mut retry {
                    Some(retry) => _ = retry.fired().await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                _ = changed.changed() => {}
                () = retried => {}
                _ = ctx.done() => return,
            }
        }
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
