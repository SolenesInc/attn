use std::io::Write;
use std::os::unix::fs::PermissionsExt;

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;

/// Writes each file that is not there with the same content. Another process sees the old file or the whole new one.
pub fn install(fs: &Fs, dir: &str, files: &[(&str, &[u8])], mode: u32) -> Result<(), String> {
    for (path, want) in files {
        let target = filepath::join(&[dir, path]);
        if fs.read(&target).is_ok_and(|have| have == *want) {
            continue;
        }
        let folder = filepath::dir(&target);
        filepath::mkdir_all(fs, &folder, 0o755).map_err(|err| err.to_string())?;
        write_whole(fs, &folder, &target, want, mode)?;
    }
    Ok(())
}

fn write_whole(
    fs: &Fs,
    folder: &str,
    target: &str,
    content: &[u8],
    mode: u32,
) -> Result<(), String> {
    let (mut file, staging) = fs
        .create_temp(folder, ".install-")
        .map_err(|err| PathError::new("open", &format!("{folder}/.install-*"), err).to_string())?;
    let refused = |op, err| {
        let err = PathError::new(op, &staging.to_string_lossy(), err);
        format!("write {target}: {err}")
    };
    let filled = file.write_all(content).map_err(|err| refused("write", err));
    let filled = filled.and_then(|()| {
        let mode = PermissionsExt::from_mode(mode);
        file.set_permissions(mode)
            .map_err(|err| refused("chmod", err))
    });
    let closed = files::close(file).map_err(|err| refused("close", err));
    let written = filled.and(closed).and_then(|()| {
        fs.rename(&staging, target).map_err(|err| {
            let ways = format!("{} {target}", staging.display());
            PathError::new("rename", &ways, err).to_string()
        })
    });
    if written.is_err() {
        let _ = fs.remove_file(&staging);
    }
    written
}
