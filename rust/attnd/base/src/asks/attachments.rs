use std::path::{Path, PathBuf};

use attn_protocol::Session;
use attn_rt::golang::text::PathError;

pub const OF_ASK: &str = "ask";

pub const OF_CHAT: &str = "chat";

/// Where the bytes of an attachment are while they arrive, and once they are all here.
#[derive(Clone)]
pub struct Places {
    pub stage: PathBuf,
    pub file: PathBuf,
}

pub fn failed(op: &'static str, path: &Path) -> impl FnOnce(std::io::Error) -> PathError {
    let path = path.to_string_lossy().into_owned();
    move |err| PathError::new(op, &path, err)
}

/// For a step that takes two paths. Go's error names both.
pub fn failed_between(
    op: &'static str,
    from: &Path,
    to: &Path,
) -> impl FnOnce(std::io::Error) -> PathError {
    let paths = format!("{} {}", from.display(), to.display());
    move |err| PathError::new(op, &paths, err)
}

pub fn is_chat(session: &Session) -> bool {
    session.kind == attn_foundation::protocol::SESSION_KIND_CHAT
}
