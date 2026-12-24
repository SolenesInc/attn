use std::io::Write;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;

use super::{instance, socket_path, user_home_dir, ws_port};

/// Says which instance a command acts on, unless it is the production one.
pub fn print_instance_banner(fs: &Fs, mut to: impl Write) {
    let instance = instance();
    if instance.is_empty() {
        return;
    }
    let (socket, port) = (collapse_home(&socket_path()), ws_port(fs));
    let _ = writeln!(to, "[attn instance={instance} socket={socket} port={port}]");
}

pub fn collapse_home(path: &str) -> String {
    let Some(home) = user_home_dir() else {
        return path.to_string();
    };
    match filepath::clean(path).strip_prefix(&filepath::clean(&home)) {
        Some(below) if below.is_empty() || below.starts_with('/') => format!("~{below}"),
        _ => path.to_string(),
    }
}
