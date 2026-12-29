//! How far the copies are, and what the user sees of it.

use std::sync::Arc;

use attn_foundation::command::HandlerError;
use attn_protocol::OutpostNotebook;
use attn_rt::pausepoint;

use crate::prelude::*;
use attnd_base::documents::notebook_sync::progress::Shown;
use attnd_base::machines::ws_outposts;
use attnd_base::pausepoints::NOTEBOOK_ERROR_SHOWN;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::notebook_sync::state::{FolderReport, NotebookState};
use attnd_state::documents::notebook_sync::{Known, Run};
use attnd_state::documents::sync_engine::Stands;

pub const IN_SYNC: &str = "in_sync";

pub const SYNCING: &str = "syncing";

const FIRST_SYNC: &str = "first_sync";

const ERROR: &str = "error";

fn rank(state: &str) -> usize {
    let order = [IN_SYNC, SYNCING, FIRST_SYNC, ERROR];
    order.iter().position(|of| *of == state).unwrap_or_default()
}

fn failed(error: String) -> OutpostNotebook {
    OutpostNotebook {
        state: ERROR.into(),
        error: Some(error),
        ..OutpostNotebook::default()
    }
}

fn first_sync() -> OutpostNotebook {
    OutpostNotebook {
        state: FIRST_SYNC.into(),
        ..OutpostNotebook::default()
    }
}

fn readable_size(bytes: i64) -> String {
    match bytes {
        1_000_000_000.. => format!("{:.1} GB", bytes as f64 / 1e9),
        1_000_000.. => format!("{:.1} MB", bytes as f64 / 1e6),
        1_000.. => format!("{:.1} KB", bytes as f64 / 1e3),
        _ => format!("{bytes} bytes"),
    }
}

pub fn remaining_work(info: &OutpostNotebook) -> String {
    match (info.need_bytes, info.need_items) {
        (Some(bytes), Some(items)) => format!("{} and {items} items left", readable_size(bytes)),
        (None, Some(items)) => format!("{items} items left"),
        _ => "remaining work has not been reported yet".into(),
    }
}

#[methods]
impl Run {
    /// Why nothing can be said of the folders of a peer.
    fn trouble_with(&self, peer: &str, name: &str) -> Option<String> {
        let stream = self.streams.get(peer).map_or("", |stream| &stream.error);
        if !stream.is_empty() {
            return Some(format!("Notebook stream: {stream}"));
        }
        let reported = self.reports.get(peer).map_or("", |report| &report.error);
        (!reported.is_empty()).then(|| format!("{name}: {reported}"))
    }
}

#[methods]
impl Known {
    /// The error that keeps every folder of the peer from syncing.
    fn trouble_with(&self, peer: &str, name: &str) -> Option<String> {
        if !self.error.is_empty() {
            return Some(self.error.clone());
        }
        if let Some(reason) = self.rejections.get(peer) {
            return Some(format!(
                "{name} rejected the Notebook folder list: {reason}"
            ));
        }
        self.run.as_ref()?.trouble_with(peer, name)
    }

    fn has_completed(&self, id: &str, peer: &str) -> bool {
        let entry = self.folder(id);
        entry.is_some_and(|entry| entry.completed.get(peer).copied().unwrap_or_default())
    }

    fn folder_state(&self, run: &Run, id: &str, peer: &str, name: &str) -> OutpostNotebook {
        let absent = FolderReport::default();
        let reported = run
            .reports
            .get(peer)
            .and_then(|report| report.folders.get(id));
        let remote = reported.unwrap_or(&absent);
        let conflicts = run.conflicts.get(id).map_or(0, |copies| copies.len());
        let mut info = OutpostNotebook {
            conflicts: Some(conflicts as i64),
            previous_root: (!remote.previous_root.is_empty()).then(|| remote.previous_root.clone()),
            ..first_sync()
        };
        if let Some(reason) = run.failed.get(id) {
            (info.state, info.error) = (ERROR.into(), Some(format!("home: {reason}")));
            return info;
        }
        let local = run.status(id, peer);
        let needed =
            local.need_items + local.need_deletes + remote.need_items + remote.need_deletes;
        let stands = local.stands;
        let know_each_other = stands.is_none()
            && local.scan_complete
            && remote.scan_complete
            && remote.peer_sequence >= local.local_sequence
            && local.peer_sequence >= remote.local_sequence;
        if know_each_other {
            info.need_bytes = Some(local.need_bytes + remote.need_bytes);
            info.need_items = Some(needed);
        }
        if let Some(Stands::Syncing { left }) = stands {
            info.need_items = Some(left);
        }
        let is_in_sync = match stands {
            Some(stands) => stands == Stands::InSync && reported.is_some(),
            None => know_each_other && needed == 0,
        };
        if is_in_sync {
            (info.need_bytes, info.need_items) = (Some(0), Some(0));
        }
        if !local.error.is_empty() {
            (info.state, info.error) = (ERROR.into(), Some(format!("home: {}", local.error)));
        } else if !remote.error.is_empty() {
            (info.state, info.error) = (ERROR.into(), Some(format!("{name}: {}", remote.error)));
        } else if is_in_sync {
            info.state = IN_SYNC.into();
        } else if self.has_completed(id, peer) {
            info.state = SYNCING.into();
        }
        info
    }

    fn peer_state(&self, peer: &str, name: &str) -> OutpostNotebook {
        if let Some(trouble) = self.trouble_with(peer, name) {
            return failed(trouble);
        }
        let Some(run) = self
            .run
            .as_ref()
            .filter(|run| !run.folders.is_empty() || !run.failed.is_empty())
        else {
            return first_sync();
        };
        let (mut state, mut conflicts) = (IN_SYNC.to_owned(), 0);
        let (mut bytes, mut items) = (Some(0), Some(0));
        let (mut errors, mut previous) = (Vec::new(), Vec::new());
        for id in run.folders.keys().chain(run.failed.keys()) {
            let folder = self.folder_state(run, id, peer, name);
            if rank(&folder.state) > rank(&state) {
                state = folder.state;
            }
            if let Some(error) = folder.error {
                let root = self.folder(id).map_or("", |entry| &entry.root);
                errors.push(format!("{root}: {error}"));
            }
            if run.failed.contains_key(id) {
                continue;
            }
            bytes = bytes.zip(folder.need_bytes).map(|(all, more)| all + more);
            items = items.zip(folder.need_items).map(|(all, more)| all + more);
            conflicts += folder.conflicts.unwrap_or_default();
            previous.extend(folder.previous_root);
        }
        OutpostNotebook {
            state,
            conflicts: Some(conflicts),
            need_bytes: bytes,
            need_items: items,
            error: (!errors.is_empty()).then(|| errors.join("; ")),
            previous_root: (!previous.is_empty()).then(|| previous.join(", ")),
        }
    }

    /// The folders whose first sync with the peer is done, and not kept as such yet.
    fn newly_completed(&self, peer: &str, name: &str) -> Vec<String> {
        let Some(run) = self
            .run
            .as_ref()
            .filter(|_| self.trouble_with(peer, name).is_none())
        else {
            return Vec::new();
        };
        let ids = run.folders.keys().filter(|id| {
            !self.has_completed(id, peer) && self.folder_state(run, id, peer, name).state == IN_SYNC
        });
        ids.cloned().collect()
    }

    fn settings(&self) -> (String, String) {
        if !self.error.is_empty() {
            return (ERROR.into(), self.error.clone());
        }
        let Some(run) = &self.run else {
            return ("off".into(), String::new());
        };
        if run.is_home {
            let mut shown = IN_SYNC.to_owned();
            for peer in &run.peers {
                let of_peer = self.peer_state(peer, peer);
                if of_peer.state == ERROR {
                    return (ERROR.into(), of_peer.error.unwrap_or_default());
                }
                if rank(&of_peer.state) > rank(&shown) {
                    shown = of_peer.state;
                }
            }
            return (shown, String::new());
        }
        let home = &run.peers[0];
        if let Some(stream) = run
            .streams
            .get(home)
            .filter(|stream| !stream.error.is_empty())
        {
            return (ERROR.into(), stream.error.clone());
        }
        if let Some((id, reason)) = run.failed.first_key_value() {
            let root = self.folder(id).map_or("", |entry| &entry.root);
            return (ERROR.into(), format!("{root}: {reason}"));
        }
        for (id, root) in &run.folders {
            let error = run.status(id, home).error;
            if !error.is_empty() {
                return (ERROR.into(), format!("{root}: {error}"));
            }
        }
        let verdict = &self.home_verdict;
        match verdict.state.is_empty() {
            true => (FIRST_SYNC.into(), String::new()),
            false => (
                verdict.state.clone(),
                verdict.error.clone().unwrap_or_default(),
            ),
        }
    }
}

#[methods]
impl Daemon {
    /// The state of the copies between machines, and its error.
    pub fn notebook_sync_settings(&self) -> (String, String) {
        self.notebook_sync().known.lock().settings()
    }

    /// How far the copies of an outpost are.
    pub fn notebook_peer_state(&self, daemon: &str, name: &str) -> OutpostNotebook {
        self.notebook_sync().known.lock().peer_state(daemon, name)
    }

    /// Shows each outpost how its copies are now, and keeps which folders have had their first sync.
    pub(super) async fn refresh_notebook_rows(self: &Arc<Self>) {
        if !self.role.active() {
            return;
        }
        let Ok(rows) = self.store.list_outposts().await else {
            return;
        };
        let (mut changed, mut moved, mut failed) = (Vec::new(), false, false);
        for row in rows.into_iter().filter(|row| !row.daemon_id.is_empty()) {
            let saved = self
                .keep_completed_notebook_folders(&row.daemon_id, &row.name)
                .await;
            let mut info = self.notebook_peer_state(&row.daemon_id, &row.name);
            if let Err(err) = saved {
                let error = format!("save first sync completion: {err}");
                (info.state, info.error) = (ERROR.into(), Some(error));
            }
            let is_error = info.state == ERROR;
            match self.machines.outposts.set_notebook(&row.id, info) {
                Shown::Changed => {
                    failed |= is_error;
                    changed.push(row.id);
                }
                Shown::Progressed => moved = true,
                Shown::Same => {}
            }
        }
        if changed.is_empty() && moved {
            self.project_snapshot(ws_outposts::EVENT).await;
        }
        self.tell_of_outposts(changed).await;
        if failed {
            pausepoint::at(NOTEBOOK_ERROR_SHOWN).await;
        }
    }

    async fn keep_completed_notebook_folders(&self, peer: &str, name: &str) -> Result<(), String> {
        if self
            .notebook_sync()
            .known
            .lock()
            .newly_completed(peer, name)
            .is_empty()
        {
            return Ok(());
        }
        let (peer, name) = (peer.to_owned(), name.to_owned());
        let complete = move |known: &Known, state: &mut NotebookState| {
            for id in known.newly_completed(&peer, &name) {
                if let Some(entry) = state.folders_mut().get_mut(&id) {
                    entry.completed.insert(peer.clone(), true);
                }
            }
            Ok(())
        };
        self.change_notebook_state(complete).await
    }

    /// Refuses until the outpost has once had everything in the Notebook of the profile.
    pub async fn notebook_ready(&self, host: &str, profile: &str) -> Result<(), HandlerError> {
        let row = self.known_machine(host).await?;
        let root = self.notebook_root(profile).await?;
        let id = self.notebook_folder_id(&root).await?;
        let known = self.notebook_sync().known.lock();
        let (peer, name) = (&row.daemon_id, &row.name);
        if let Some(reason) = known.run.as_ref().and_then(|run| run.failed.get(&id)) {
            return Err(
                format!("the Notebook folder {root} does not sync with {name}: {reason}").into(),
            );
        }
        if known.has_completed(&id, peer) {
            return Ok(());
        }
        let run = known.run.as_ref();
        let mut info = run.map_or_else(first_sync, |run| known.folder_state(run, &id, peer, name));
        if !known.error.is_empty() {
            info.error = Some(known.error.clone());
        }
        let mut remaining = remaining_work(&info);
        if let Some(error) = &info.error {
            remaining = format!("{remaining}; {error}");
        }
        Err(format!(
            "{name}'s first sync of the Notebook folder {root} has not completed: {remaining}"
        )
        .into())
    }
}
