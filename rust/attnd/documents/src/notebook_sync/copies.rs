//! Where the machines have their copies of a Notebook folder, and files that have to arrive in one.

use std::io::ErrorKind;
use std::sync::Arc;
use std::time::Duration;

use attn_documents::notebook::seed_files_dir;
use attn_foundation::command::HandlerError;
use attn_network::enrollment::Status;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};

use crate::notebook_sync::progress::remaining_work;
use crate::prelude::*;
use attnd_base::desktops_files::files::path_under;
use attnd_base::garden::file_transfers::{Receipt, hash_regular_file};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::notebook_sync::Known;
use attnd_state::documents::notebook_sync::state::NotebookState;
use attnd_state::machines::bridge_session::BridgeSession;

const WAIT_TIMER: &str = "notebook-seed-file-wait";

const WAIT_TRIPWIRE: Duration = Duration::from_secs(8 * 60 * 60);

pub struct Copied {
    home: String,
    there: String,
}

fn moved_under(path: &str, from: &str, to: &str) -> Option<String> {
    path_under(from, path).map(|rel| filepath::join(&[to, &rel]))
}

#[methods]
impl Daemon {
    pub(super) async fn keep_notebook_copies(
        &self,
        peer: String,
        copies: Vec<(String, String)>,
    ) -> Result<(), String> {
        let keep = move |_: &Known, state: &mut NotebookState| {
            for (id, root) in copies {
                if let Some(entry) = state.folders_mut().get_mut(&id) {
                    entry.copies.insert(peer.clone(), root);
                }
            }
            Ok(())
        };
        self.change_notebook_state(keep).await
    }

    async fn notebook_copies_on(&self, outpost: &str, profile: &str) -> Vec<Copied> {
        let status = self.enrollment_status();
        if outpost.is_empty() || !status.is_home() {
            return Vec::new();
        }
        let Ok(row) = self.known_machine(outpost).await else {
            return Vec::new();
        };
        let known = self.notebook_sync().known.lock();
        let state = known.state_of(&self.notebook_home(&status));
        let folders = state.into_iter().flat_map(NotebookState::folders);
        let used = folders.filter(|(_, entry)| entry.profiles.iter().any(|of| of == profile));
        used.filter_map(|(_, entry)| {
            Some(Copied {
                home: entry.root.clone(),
                there: entry.copies.get(&row.daemon_id)?.clone(),
            })
        })
        .collect()
    }

    /// Where a file of an outpost's copy of the Notebook is in the home's.
    pub async fn notebook_path_at_home(
        &self,
        profile: &str,
        host: &str,
        path: &str,
    ) -> Option<String> {
        let copies = self.notebook_copies_on(host, profile).await;
        copies
            .iter()
            .find_map(|copied| moved_under(path, &copied.there, &copied.home))
    }

    /// Where a file of the home's Notebook is in an outpost's copy.
    pub async fn notebook_path_on(&self, profile: &str, host: &str, path: &str) -> Option<String> {
        let copies = self.notebook_copies_on(host, profile).await;
        copies
            .iter()
            .find_map(|copied| moved_under(path, &copied.home, &copied.there))
    }

    /// The folder in which this outpost has the Notebook of a profile.
    pub fn outpost_notebook_root(&self, status: &Status, profile: &str) -> Result<String, String> {
        let known = self.notebook_sync().known.lock();
        let state = known.state_of(&self.notebook_home(status));
        let mut folders = state.into_iter().flat_map(NotebookState::folders);
        if let Some((_, entry)) =
            folders.find(|(_, entry)| entry.profiles.iter().any(|of| of == profile))
        {
            return Ok(entry.root.clone());
        }
        let home = attnd_base::machines::awaited::home_name(status);
        Err(format!(
            "{home} has not sent the Notebook folder for profile {profile} yet"
        ))
    }

    /// Whether the home said that the profile has instructions of its own.
    pub fn home_has_own_instructions(&self, status: &Status, profile: &str) -> bool {
        let known = self.notebook_sync().known.lock();
        let state = known.state_of(&self.notebook_home(status));
        let mut folders = state.into_iter().flat_map(NotebookState::folders);
        folders.any(|(_, entry)| entry.own_instructions.iter().any(|of| of == profile))
    }

    pub fn outpost_notebook_roots(&self) -> Vec<String> {
        let known = self.notebook_sync().known.lock();
        let folders = known.state.iter().flat_map(NotebookState::folders);
        folders.map(|(_, entry)| entry.root.clone()).collect()
    }

    /// This outpost's copy of a folder of the home.
    pub async fn outpost_notebook_copy(&self, folder: &str) -> Result<String, HandlerError> {
        let status = self.enrollment_status();
        if status.is_home() {
            return Err("the home keeps no outpost copy of a Notebook folder".into());
        }
        let known = self.notebook_sync().known.lock();
        let state = known.state_of(&self.notebook_home(&status));
        let entry = state.and_then(|state| state.folder(folder));
        match entry.filter(|entry| !entry.profiles.is_empty()) {
            None => Err(format!("this outpost does not sync Notebook folder {folder}").into()),
            Some(entry) if !entry.initialized => {
                Err(format!("this outpost has not prepared its copy {} yet", entry.root).into())
            }
            Some(entry) => Ok(entry.root.clone()),
        }
    }

    /// The id that the home and its outposts know the Notebook folder of a seed by.
    pub async fn seed_notebook_folder(&self, seed: &str) -> Result<String, HandlerError> {
        let root = self.seed_notebook_root(seed).await?;
        Ok(self.notebook_folder_id(&root).await?)
    }

    /// Waits until a file that an outpost put on a seed is at the home too, or one that it took off is gone.
    pub async fn wait_for_notebook_seed_file(
        &self,
        ctx: &CancelCtx,
        session: &Arc<BridgeSession>,
        host: &str,
        receipt: &Receipt,
    ) -> Result<(), HandlerError> {
        let root = self.seed_notebook_root(&receipt.seed_id).await?;
        let path = filepath::join(&[&seed_files_dir(&root, &receipt.seed_id), &receipt.filename]);
        let mut limit = self.clock.new_timer(WAIT_TIMER, WAIT_TRIPWIRE);
        loop {
            let mut changed = self.notebook_sync().changed.subscribe();
            if self.has_seed_file_arrived(&path, receipt).await {
                return Ok(());
            }
            let row = self.known_machine(host).await?;
            let state = self.notebook_peer_state(&row.daemon_id, &row.name);
            let pending = format!(
                "{} completed on {}; the home has not received {} ({} bytes): {}",
                receipt.operation,
                row.name,
                receipt.filename,
                receipt.size,
                remaining_work(&state)
            );
            if let Some(error) = state.error {
                return Err(format!(
                    "{pending}; {error}; retry the same command after sync recovers"
                )
                .into());
            }
            tokio::select! {
                _ = changed.changed() => {}
                _ = session.ctx().done() => {
                    let lost = format!("lost {}; retry the same command after reconnecting", row.name);
                    return Err(format!("{pending}; {lost}").into());
                }
                err = ctx.done() => return Err(format!("{pending}; {err}").into()),
                _ = limit.fired() => {
                    return Err(format!(
                        "{pending}; wait limit=8h0m0s exceeded; retry the same command"
                    )
                    .into());
                }
            }
        }
    }

    async fn has_seed_file_arrived(&self, path: &str, receipt: &Receipt) -> bool {
        let (path, hash) = (path.to_owned(), receipt.hash.clone());
        let leaves = receipt.operation == "detach";
        files::outside(move |fs| match leaves {
            true => {
                let there = fs.symlink_metadata(&path);
                there.is_err_and(|err| err.kind() == ErrorKind::NotFound)
            }
            false => hash_regular_file(fs, &path).is_ok_and(|got| got == hash),
        })
        .await
    }

    /// The folder of a seed's files, as the machine that asks has it.
    pub async fn seed_files_dir_of_caller(
        &self,
        ctx: &CancelCtx,
        seed: &str,
    ) -> Result<String, HandlerError> {
        let root = self.seed_notebook_root(seed).await?;
        let Some(origin) = self.origin_of(ctx) else {
            return Ok(seed_files_dir(&root, seed));
        };
        let folder = self.notebook_folder_id(&root).await?;
        let row = self.known_machine(&origin.host).await?;
        let known = self.notebook_sync().known.lock();
        let report = known
            .run
            .as_ref()
            .and_then(|run| run.reports.get(&row.daemon_id));
        let copy = report.and_then(|report| report.folders.get(&folder));
        match copy.filter(|copy| !copy.root.is_empty()) {
            Some(copy) => Ok(seed_files_dir(&copy.root, seed)),
            None => Err(format!("{} has not reported its copy of {root} yet", origin.name).into()),
        }
    }
}
