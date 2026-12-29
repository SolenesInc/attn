//! The copies that the engine leaves when both sides changed a file. Only the home looks for them, and tells of each once.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::sync::Arc;

use attn_documents::{attndoc, notebook};
use attn_rt::files;
use attn_rt::golang::filepath;
use attn_rt::golang::filepath::Walk;
use attn_rt::golang::text::PathError;
use attn_store::{NotificationRecord, NotificationSeverity};
use unicode_normalization::UnicodeNormalization;

use crate::attndoc_files::{conflict_original, is_conflict};
use crate::prelude::*;
use attnd_base::daemon::facts::NOTIFICATION_CREATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::sync_engine::SyncEngine;

fn conflict_copies(fs: &files::Outside, root: &str) -> Result<Vec<String>, PathError> {
    let mut found = Vec::new();
    filepath::walk_dir(fs, root, &mut |path, kind| {
        let kind = match kind {
            Ok(kind) => kind,
            Err(err) if err.err.kind() == ErrorKind::NotFound => return Ok(Walk::On),
            Err(err) => return Err(err),
        };
        let rel = filepath::rel(root, path).unwrap_or_default();
        if kind.is_dir() && rel == ".attn" {
            return Ok(Walk::PastDir);
        }
        if kind.is_file() && is_conflict(&rel) {
            found.push(rel.nfc().collect());
        }
        Ok(Walk::On)
    })?;
    Ok(found)
}

#[methods]
impl Daemon {
    /// Looks through every folder for conflict copies.
    pub(super) async fn refresh_notebook_conflicts(self: &Arc<Self>, engine: &Arc<SyncEngine>) {
        let sync = self.notebook_sync();
        let folders = {
            let mut known = sync.known.lock();
            match known.run_of(engine) {
                Some(run) if run.is_home => run.folders.clone(),
                _ => return,
            }
        };
        let mut found = BTreeMap::new();
        for (id, root) in folders {
            let looking = root.clone();
            let copies = match files::outside(move |fs| conflict_copies(fs, &looking)).await {
                Ok(copies) => copies,
                Err(err) => return self.logf(&format!("Notebook conflicts in {root}: {err}")),
            };
            let mut kept = BTreeSet::new();
            for rel in copies {
                match self.settle_notebook_conflict(&id, &root, &rel).await {
                    Ok(true) => {}
                    Ok(false) => _ = kept.insert(rel),
                    Err(err) => return self.logf(&format!("Notebook conflicts in {root}: {err}")),
                }
            }
            found.insert(id, kept);
        }
        if let Some(run) = sync.known.lock().run_of(engine) {
            run.conflicts = found;
            sync.tell_changed();
        }
    }

    /// Takes in the conflict copies of one folder that came or went.
    pub(super) async fn update_notebook_conflicts(
        self: &Arc<Self>,
        engine: &Arc<SyncEngine>,
        folder: &str,
        paths: &BTreeSet<String>,
    ) {
        let sync = self.notebook_sync();
        for rel in paths {
            let rel: String = rel.nfc().collect();
            let (root, is_known) = {
                let mut known = sync.known.lock();
                let Some(run) = known.run_of(engine).filter(|run| run.is_home) else {
                    return;
                };
                let Some(root) = run.folders.get(folder) else {
                    return;
                };
                let conflicts = run.conflicts.get(folder);
                (
                    root.clone(),
                    conflicts.is_some_and(|copies| copies.contains(&rel)),
                )
            };
            let (path, takes_folders) =
                (filepath::join(&[&root, &rel]), engine.attnsync().is_some());
            let there = files::outside(move |fs| match fs.symlink_metadata(&path) {
                Ok(info) => Ok(info.is_file() || takes_folders),
                Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
                Err(err) => Err(PathError::new("lstat", &path, err)),
            });
            let mut stays = match there.await {
                Ok(there) => there,
                Err(err) => {
                    self.logf(&format!("Notebook conflict {rel}: {err}"));
                    continue;
                }
            };
            if stays && (!is_known || attndoc::is_attndoc_path(&rel)) {
                stays = match self.settle_notebook_conflict(folder, &root, &rel).await {
                    Ok(merged) => !merged,
                    Err(err) => {
                        self.logf(&format!("Notebook conflict {rel}: {err}"));
                        continue;
                    }
                };
            }
            if stays == is_known {
                continue;
            }
            if let Some(run) = sync.known.lock().run_of(engine) {
                let copies = run.conflicts.entry(folder.into()).or_default();
                match stays {
                    true => copies.insert(rel),
                    false => copies.remove(&rel),
                };
                sync.tell_changed();
            }
        }
    }

    /// True when the copy was merged into its document. The user hears of one that stays.
    async fn settle_notebook_conflict(
        self: &Arc<Self>,
        folder: &str,
        root: &str,
        rel: &str,
    ) -> Result<bool, String> {
        if attndoc::is_attndoc_path(rel) && self.settle_attn_doc_conflict(root, rel).await.is_ok() {
            return Ok(true);
        }
        let users = {
            let known = self.notebook_sync().known.lock();
            let entry = known.folder(folder);
            entry
                .map(|entry| entry.profiles.clone())
                .unwrap_or_default()
        };
        let path = filepath::join(&[root, rel]);
        for profile in users {
            let of = notebook::hash(format!("{profile}\0{root}\0{rel}").as_bytes());
            let notification = NotificationRecord {
                id: format!("notebook-conflict-{of}"),
                kind: "notebook_sync_conflict".into(),
                severity: NotificationSeverity::Warning,
                title: "Notebook conflict copy".into(),
                body: format!(
                    "Both versions were kept. Compare {} and {path}, merge what you need, then remove the conflict copy.",
                    conflict_original(&path)
                ),
                source_kind: "notebook".into(),
                source_id: rel.into(),
                profile_id: profile,
                ..NotificationRecord::default()
            };
            let now = self.clock.wall();
            let ensured = self
                .store
                .ensure_notification(notification, now, NOTIFICATION_CREATED);
            let (_, is_new) = ensured.await.map_err(|err| err.to_string())?;
            if is_new {
                self.announce_committed().await;
            }
        }
        Ok(false)
    }
}
