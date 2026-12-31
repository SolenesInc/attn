use std::os::unix::fs::{MetadataExt, PermissionsExt};
#[expect(
    clippy::disallowed_types,
    reason = "binds a std UnixListener atomically before handoff to tokio"
)]
use std::os::unix::net::UnixListener;

use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocketDirKind {
    AttnxServer,
    ClaudeMod,
    CodexServer,
    OpenCodeView,
}

const SOCKET_DIR_KINDS: [SocketDirKind; 4] = [
    SocketDirKind::AttnxServer,
    SocketDirKind::ClaudeMod,
    SocketDirKind::CodexServer,
    SocketDirKind::OpenCodeView,
];

pub fn socket_dir(kind: SocketDirKind, data_dir: &str) -> String {
    let kind = match kind {
        SocketDirKind::AttnxServer => "ax",
        SocketDirKind::ClaudeMod => "cm",
        SocketDirKind::CodexServer => "cx",
        SocketDirKind::OpenCodeView => "oc",
    };
    let sum = Sha256::digest(data_dir.as_bytes());
    let sum: String = sum[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("/tmp/attn-{kind}-{sum}")
}

pub fn socket_dirs(data_dir: &str) -> [String; 4] {
    SOCKET_DIR_KINDS.map(|kind| socket_dir(kind, data_dir))
}

pub fn ensure_private_dir(fs: &Fs, dir: &str) -> Result<(), String> {
    let refused = |op, err| PathError::new(op, dir, err).to_string();
    match fs.create_dir(dir, 0o700) {
        Err(err) if err.kind() != std::io::ErrorKind::AlreadyExists => {
            return Err(refused("mkdir", err));
        }
        _ => {}
    }
    let info = fs
        .symlink_metadata(dir)
        .map_err(|err| refused("lstat", err))?;
    if !info.is_dir() || info.uid() != unsafe { libc::getuid() } {
        return Err(format!(
            "the socket directory {dir} is not a directory of this user"
        ));
    }
    fs.set_permissions(dir, PermissionsExt::from_mode(0o700))
        .map_err(|err| refused("chmod", err))
}

/// A listener at the path, which a caller finds either as the last one or as this one, never missing. It does not block,
/// so a runtime can take it with UnixListener::from_std.
#[expect(
    clippy::disallowed_types,
    reason = "binds a std UnixListener atomically before handoff to tokio"
)]
pub fn listen_atomically(fs: &Fs, path: &str) -> Result<UnixListener, String> {
    let staging = format!("{path}.listen");
    let _ = fs.remove_file(&staging);
    let refused = |err: std::io::Error| {
        let why = err.raw_os_error().map(|_| os_error(&err));
        let why = why.unwrap_or_else(|| "invalid argument".into());
        format!("listen unix {staging}: bind: {why}")
    };
    let listener = UnixListener::bind(&staging).map_err(refused)?;
    listener.set_nonblocking(true).map_err(refused)?;
    let _ = fs.remove_file(path);
    if let Err(err) = fs.rename(&staging, path) {
        let _ = fs.remove_file(&staging);
        let ways = format!("{staging} {path}");
        return Err(PathError::new("rename", &ways, err).to_string());
    }
    Ok(listener)
}
