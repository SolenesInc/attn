use std::fs::Metadata;
use std::os::unix::fs::MetadataExt;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;

use crate::daemon::settings_registry::canonicalize_for_comparison;

/// What tells that two paths lead to one file.
pub type FileId = (u64, u64);

pub fn file_id(info: &Metadata) -> FileId {
    (info.dev(), info.ino())
}

/// A folder that is the same whatever path leads to it.
#[derive(Clone, Default)]
pub struct FolderOnDisk {
    pub path: String,
    pub file: Option<FileId>,
}

impl FolderOnDisk {
    pub fn at(fs: &Fs, root: &str) -> FolderOnDisk {
        let path = canonicalize_for_comparison(fs, root);
        FolderOnDisk {
            file: fs.metadata(&path).ok().as_ref().map(file_id),
            path,
        }
    }

    pub fn is(&self, resolved: &str, file: Option<FileId>) -> bool {
        self.path == resolved || (self.file.is_some() && self.file == file)
    }

    /// Whether the path is the folder or lies in it.
    pub fn holds(&self, fs: &Fs, path: &str) -> bool {
        folders_up_from(fs, path).any(|(folder, file)| self.is(&folder, file))
    }
}

pub fn folders_up_from(fs: &Fs, path: &str) -> impl Iterator<Item = (String, Option<FileId>)> {
    let folders = std::iter::successors(Some(path.to_owned()), |folder| {
        let parent = filepath::dir(folder);
        (parent != *folder).then_some(parent)
    });
    folders.map(|folder| {
        let file = fs.metadata(&folder).ok().as_ref().map(file_id);
        (folder, file)
    })
}
