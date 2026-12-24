use std::path::Path;

use attn_rt::files::Fs;

/// Go's removeSQLiteFiles.
pub(crate) fn remove_sqlite_files(fs: &Fs, path: &Path) {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut file = path.as_os_str().to_owned();
        file.push(suffix);
        let _ = fs.remove_file(file);
    }
}
