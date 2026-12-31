//! The copies that the engine leaves when both sides changed a file. Only the home looks for them, and tells of each once.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::sync::Arc;

use attn_documents::{attndoc, notebook};
use attn_protocol::NotificationSeverity;
use attn_rt::files;
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_store::NotificationRecord;
use unicode_normalization::UnicodeNormalization;

use crate::attndoc_files::conflict_original;
use crate::prelude::*;
use attnd_base::daemon::facts::NOTIFICATION_CREATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::documents::sync_engine::SyncEngine;

#[methods]
impl Daemon {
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
            let path = filepath::join(&[&root, &rel]);
            let there = files::outside(move |fs| match fs.symlink_metadata(&path) {
                Ok(_) => Ok(true),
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
