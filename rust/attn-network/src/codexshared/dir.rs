use std::os::unix::fs::{FileTypeExt, MetadataExt};

use attn_foundation::unixsock::{self, SocketDirKind};
use attn_rt::files::Fs;
use attn_rt::golang::filepath::{base, dir, eval_symlinks, join};
use sha2::{Digest, Sha256};

pub const WORKING_CHECK_TIMER: &str = "codex-working-check";

pub fn socket_dir(data_dir: &str) -> String {
    unixsock::socket_dir(SocketDirKind::CodexServer, data_dir)
}

/// Codex listens in a folder of its own and links to it from where it was asked to. It names the socket after the link.
pub(super) fn socket_behind_removed_link(fs: &Fs, link: &str) -> Option<String> {
    let temporary = eval_symlinks(fs, "/tmp").ok()?;
    let user = unsafe { libc::geteuid() };
    let daemon_dir = join(&[&temporary, &format!("codex-daemon-{user}")]);
    if !private_to_this_user(fs, &daemon_dir, user) {
        return None;
    }
    let folder = dir(link);
    let parent = eval_symlinks(fs, &dir(&folder)).ok()?;
    let digest = Sha256::digest(join(&[&parent, base(&folder), base(link)]));
    let name: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let socket = join(&[&daemon_dir, &name]);
    let info = fs.symlink_metadata(&socket).ok()?;
    info.file_type().is_socket().then_some(socket)
}

fn private_to_this_user(fs: &Fs, dir: &str, user: u32) -> bool {
    fs.symlink_metadata(dir)
        .is_ok_and(|info| info.is_dir() && info.mode() & 0o777 == 0o700 && info.uid() == user)
}
