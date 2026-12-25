//! Files read and written whole, whose errors name the step that failed, as Go's os.ReadFile and os.WriteFile do.

use std::fs::OpenOptions;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;

pub(crate) fn read(fs: &Fs, path: &str) -> Result<Vec<u8>, PathError> {
    let mut file = fs
        .open(OpenOptions::new().read(true), path)
        .map_err(|err| PathError::new("open", path, err))?;
    let mut content = Vec::new();
    file.read_to_end(&mut content)
        .map_err(|err| PathError::new("read", path, err))?;
    Ok(content)
}

/// The mode applies when the file is created.
pub(crate) fn write(
    fs: &Fs,
    path: &str,
    content: impl AsRef<[u8]>,
    mode: u32,
) -> Result<(), PathError> {
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(mode);
    let file = fs
        .open(&how, path)
        .map_err(|err| PathError::new("open", path, err))?;
    files::write_and_close(file, content.as_ref())
        .map_err(|(call, err)| PathError::new(call, path, err))
}
