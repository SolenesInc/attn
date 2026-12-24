use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

/// Puts `bytes` at `path` whole or not at all, and returns once the disk has them.
pub(crate) fn commit(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("Cache path has no parent")?;
    fn io(p: &Path) -> impl Fn(std::io::Error) -> String + '_ {
        move |e| format!("{}: {e}", p.display())
    }
    fs::create_dir_all(parent).map_err(io(parent))?;
    let temporary = path.with_extension("tmp");
    let mut file = File::create(&temporary).map_err(io(&temporary))?;
    file.write_all(bytes).map_err(io(&temporary))?;
    file.sync_all().map_err(io(&temporary))?;
    fs::rename(&temporary, path).map_err(io(path))?;
    File::open(parent)
        .and_then(|dir| dir.sync_all())
        .map_err(io(parent))
}
