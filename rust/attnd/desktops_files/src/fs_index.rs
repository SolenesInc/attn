//! Every file below a folder, for a search by name.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;

use attn_foundation::config;
use attn_git::git::Operation;
use attn_git::git_executor::{GitTask, GitTaskKind, QUEUE_SATURATED};
use attn_protocol::{FsIndexMessage, FsIndexResultMessage};
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::filepath::{Walk, walk_dir};
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::receive::{Beside, From, Recovery, Rules};
use attn_rt::{CancelCtx, files, golang};

use crate::fs::of_shown_profile;
use crate::notebooks_of_others::NotebooksOfOthers;
use crate::prelude::*;
use attnd_base::daemon::settings_registry::{canonicalize_for_comparison, in_data_folder};
use attnd_base::desktops_files::fs_index::Index;
use attnd_base::desktops_files::notebooks_of_others::{FolderOnDisk, file_id};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// Go's own number.
const MAX_FS_INDEX_ENTRIES: usize = 25_000;

#[methods]
impl Index {
    /// False when the index is full.
    fn add(&mut self, rel: String) -> bool {
        self.truncated = self.files.len() >= MAX_FS_INDEX_ENTRIES;
        if !self.truncated {
            self.files.push(rel);
        }
        !self.truncated
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::fs_index,
        Beside,
        of_shown_profile(),
        Recovery::Served,
        Rules::default(),
    );
}

pub fn normalize_extensions(extensions: &[String]) -> Vec<String> {
    let bare = extensions.iter().map(|extension| {
        let extension = extension.trim();
        to_lower(extension.strip_prefix('.').unwrap_or(extension).trim())
    });
    bare.filter(|extension| !extension.is_empty()).collect()
}

/// Whether the file has one of the extensions. Without any every file does.
pub fn matches_extension(name: &str, extensions: &[String]) -> bool {
    if extensions.is_empty() {
        return true;
    }
    let extension = to_lower(filepath::ext(name).trim_start_matches('.'));
    !extension.is_empty() && extensions.contains(&extension)
}

pub fn skipped_dir_name(name: &str) -> bool {
    name == ".git"
}

fn index_of_git(
    fs: &Fs,
    root: &str,
    listed: &[u8],
    others: &NotebooksOfOthers,
    extensions: &[String],
) -> Index {
    let mut index = Index::default();
    let mut seen = HashSet::new();
    let mut held = others.folders_held_under(fs, root);
    for raw in listed.split(|byte| *byte == 0) {
        let rel = &*golang::tolerant_text(raw);
        let is_wanted = !rel.is_empty()
            && !rel.split('/').any(skipped_dir_name)
            && matches_extension(rel, extensions)
            && !held.hold(fs, &filepath::dir(rel));
        if !is_wanted || seen.contains(raw) {
            continue;
        }
        let info = fs.symlink_metadata(Path::new(root).join(OsStr::from_bytes(raw)));
        if !info.is_ok_and(|info| info.is_file()) {
            continue;
        }
        if !index.add(rel.to_owned()) {
            break;
        }
        seen.insert(raw);
    }
    index.sorted()
}

fn index_by_walk(fs: &Fs, root: &str, others: &NotebooksOfOthers, extensions: &[String]) -> Index {
    let mut index = Index::default();
    let top = canonicalize_for_comparison(fs, root);
    let walked: Result<(), String> = walk_dir(fs, root, &mut |at, kind| {
        let Ok(kind) = kind else {
            return Ok(Walk::On);
        };
        if at == root {
            return Ok(Walk::On);
        }
        let name = filepath::base(at);
        if kind.is_dir() {
            if skipped_dir_name(name) || name == "node_modules" {
                return Ok(Walk::PastDir);
            }
            if others.is_empty() {
                return Ok(Walk::On);
            }
            let resolved = format!("{top}{}", at.strip_prefix(root).unwrap_or(at));
            let info = fs.symlink_metadata(at).ok();
            let is_kept_out =
                info.is_none_or(|info| others.start_at(&resolved, Some(file_id(&info))));
            return Ok(if is_kept_out { Walk::PastDir } else { Walk::On });
        }
        if !kind.is_file() || !matches_extension(name, extensions) {
            return Ok(Walk::On);
        }
        let Ok(rel) = filepath::rel(root, at) else {
            return Ok(Walk::On);
        };
        Ok(if index.add(rel) { Walk::On } else { Walk::Stop })
    });
    debug_assert!(walked.is_ok(), "no visit of the walk fails");
    index.sorted()
}

#[methods]
impl Daemon {
    async fn fs_index(self: Arc<Self>, from: From<Self>, msg: FsIndexMessage) {
        let mut answer = FsIndexResultMessage {
            request_id: msg.request_id.clone().unwrap_or_default(),
            ..FsIndexResultMessage::default()
        };
        let indexed = match self.resolve_fs_root(&from, msg.root.as_deref()).await {
            Ok(root) => {
                answer.root.clone_from(&root);
                let extensions = msg.extensions.unwrap_or_default();
                self.index_for(&from.profile, root, &extensions).await
            }
            Err(err) => Err(err),
        };
        match indexed {
            Ok(Index { files, truncated }) => {
                (answer.success, answer.files, answer.truncated) = (true, files, truncated);
            }
            Err(err) => answer.error = Some(err),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn index_for(
        &self,
        profile_id: &str,
        root: String,
        extensions: &[String],
    ) -> Result<Index, String> {
        let mut others = self.notebooks_of_others(profile_id).await;
        let folder = root.clone();
        let look = move |fs: &Fs| {
            others.refuse(fs, &folder)?;
            if !in_data_folder(fs, &folder) {
                others.add(FolderOnDisk::at(fs, &config::data_dir()));
            }
            let info = fs
                .metadata(&folder)
                .map_err(|err| PathError::new("stat", &folder, err).to_string())?;
            match info.is_dir() {
                true => Ok(others),
                false => Err(format!("root {folder} is not a directory")),
            }
        };
        let others = files::outside(move |fs| look(fs)).await?;
        let wanted = normalize_extensions(extensions);
        let folder = root.clone();
        let task = GitTask::interactive(GitTaskKind::FileIndex);
        let listed = self
            .repositories
            .git
            .run(&CancelCtx::background(), task, |ctx, client| async move {
                let args = [
                    "ls-files",
                    "-z",
                    "--cached",
                    "--others",
                    "--exclude-standard",
                ];
                let out = client
                    .output(&ctx, Operation::Metadata, &folder, &args)
                    .await;
                Ok(out?)
            })
            .await;
        match listed {
            Err(err) if err.is_named(QUEUE_SATURATED) => Err(err.to_string()),
            Err(_) => {
                Ok(files::outside(move |fs| index_by_walk(fs, &root, &others, &wanted)).await)
            }
            Ok(listed) => {
                let index = move |fs: &Fs| index_of_git(fs, &root, &listed, &others, &wanted);
                Ok(files::outside(move |fs| index(fs)).await)
            }
        }
    }
}
