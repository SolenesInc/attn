use std::os::unix::fs::MetadataExt;
use std::path::Path;

use attn_foundation::setting;
use attn_rt::files::Fs;

use crate::daemon::{Daemon, canonicalize_for_comparison};

/// A folder that is the same whatever path leads to it.
pub struct FolderOnDisk {
    path: String,
    file: Option<(u64, u64)>,
}

fn file_at(fs: &Fs, path: &Path) -> Option<(u64, u64)> {
    let info = fs.metadata(path).ok()?;
    Some((info.dev(), info.ino()))
}

impl FolderOnDisk {
    pub fn at(fs: &Fs, root: &str) -> FolderOnDisk {
        let path = canonicalize_for_comparison(fs, root);
        FolderOnDisk {
            file: file_at(fs, path.as_ref()),
            path,
        }
    }

    /// Whether the path is the folder or lies in it.
    pub fn holds(&self, fs: &Fs, path: &str) -> bool {
        Path::new(path).ancestors().any(|folder| {
            folder == Path::new(&self.path)
                || self.file.is_some() && file_at(fs, folder) == self.file
        })
    }
}

impl Daemon {
    /// Forgets the cached files when they came from another home. No file is cached yet.
    pub async fn file_cache_belongs_to(&self, _: &str) {}

    pub fn open_sent_files_enabled(&self) -> bool {
        self.on(&setting::OPEN_SENT_FILES_ENABLED)
    }

    /// What opens each type of file in the profile, as chosen and as modules declare. Neither is read yet.
    pub async fn file_openers_setting(&self, _: &str) -> String {
        String::new()
    }
}
