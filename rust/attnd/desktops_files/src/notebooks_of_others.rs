//! Keeps a profile out of the Notebook folders of the others.

use std::collections::HashMap;
use std::fs::Metadata;

use attn_rt::files;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;

use crate::prelude::*;
use attnd_base::daemon::settings_registry::canonicalize_for_comparison;
use attnd_base::desktops_files::notebooks_of_others::{
    FileId, FolderOnDisk, file_id, folders_up_from,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[derive(Clone, Default)]
pub struct NotebooksOfOthers {
    own: FolderOnDisk,
    others: Vec<FolderOnDisk>,
}

impl NotebooksOfOthers {
    pub fn is_empty(&self) -> bool {
        self.others.is_empty()
    }

    /// Keeps the profile out of one more folder.
    pub fn add(&mut self, folder: FolderOnDisk) {
        self.others.push(folder);
    }

    pub fn refuse(&self, fs: &Fs, path: &str) -> Result<(), String> {
        match self.hold(fs, path) {
            true => Err(format!("{path} is in another profile's Notebook")),
            false => Ok(()),
        }
    }

    pub fn hold(&self, fs: &Fs, path: &str) -> bool {
        !self.is_empty() && self.hold_resolved(fs, &canonicalize_for_comparison(fs, path))
    }

    fn hold_resolved(&self, fs: &Fs, resolved: &str) -> bool {
        for (folder, file) in folders_up_from(fs, resolved) {
            if self.own.is(&folder, file) {
                return false;
            }
            if self.start_at(&folder, file) {
                return true;
            }
        }
        false
    }

    pub fn without(&self, fs: &Fs, root: &str, paths: Vec<String>) -> Vec<String> {
        let held = |rel: &String| self.hold(fs, &filepath::join(&[root, rel]));
        paths.into_iter().filter(|rel| !held(rel)).collect()
    }

    /// Whether the folder is the top of one of them.
    pub fn start_at(&self, resolved: &str, file: Option<FileId>) -> bool {
        self.others.iter().any(|other| other.is(resolved, file))
    }

    pub fn folders_held_under(&self, fs: &Fs, root: &str) -> HeldFolders<'_> {
        let mut known = HashMap::new();
        if !self.is_empty() {
            let resolved = canonicalize_for_comparison(fs, root);
            let held = self.hold_resolved(fs, &resolved);
            known.insert(".".to_owned(), Folder { resolved, held });
        }
        HeldFolders { of: self, known }
    }
}

#[derive(Clone)]
struct Folder {
    resolved: String,
    held: bool,
}

/// Answers for many folders below one root, and looks at each of them once.
pub struct HeldFolders<'a> {
    of: &'a NotebooksOfOthers,
    known: HashMap<String, Folder>,
}

impl HeldFolders<'_> {
    pub fn hold(&mut self, fs: &Fs, rel_dir: &str) -> bool {
        !self.of.is_empty() && self.find(fs, rel_dir).held
    }

    fn find(&mut self, fs: &Fs, rel_dir: &str) -> Folder {
        if let Some(found) = self.known.get(rel_dir) {
            return found.clone();
        }
        let parent = self.find(fs, &filepath::dir(rel_dir));
        let mut resolved = format!("{}/{}", parent.resolved, filepath::base(rel_dir));
        let info = fs.symlink_metadata(&resolved).ok();
        let held = if info.as_ref().is_some_and(Metadata::is_symlink) {
            resolved = canonicalize_for_comparison(fs, &resolved);
            self.of.hold_resolved(fs, &resolved)
        } else {
            let file = info.as_ref().map(file_id);
            !self.of.own.is(&resolved, file) && (parent.held || self.of.start_at(&resolved, file))
        };
        let found = Folder { resolved, held };
        self.known.insert(rel_dir.to_owned(), found.clone());
        found
    }
}

#[methods]
impl Daemon {
    pub async fn notebooks_of_others(&self, profile_id: &str) -> NotebooksOfOthers {
        let own = self.notebook_root(profile_id).await.ok();
        let roots = self.notebook_roots().await;
        files::outside(move |fs| {
            let own = own.map(|root| FolderOnDisk::at(fs, &root));
            let own = own.unwrap_or_default();
            let folders = roots.iter().map(|root| FolderOnDisk::at(fs, root));
            let others = folders.filter(|folder| !own.is(&folder.path, folder.file));
            NotebooksOfOthers {
                others: others.collect(),
                own,
            }
        })
        .await
    }

    pub async fn refuse_other_profiles_notebook(
        &self,
        profile_id: &str,
        path: &str,
    ) -> Result<(), String> {
        let (others, path) = (self.notebooks_of_others(profile_id).await, path.to_owned());
        files::outside(move |fs| others.refuse(fs, &path)).await
    }
}
