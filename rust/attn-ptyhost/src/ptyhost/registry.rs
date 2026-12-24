use attn_rt::files::Fs;
use attn_rt::golang::filepath::{clean, ext, join, rel};
use serde::{Deserialize, Serialize};

use crate::records::{self, ReadError};

pub const BINARY_NAME: &str = "attn-pty-host";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct HostRegistry {
    pub version: i32,
    pub daemon_instance_id: String,
    pub host_pid: i32,
    pub socket_path: String,
    pub control_token: String,
    pub executable: String,
    pub started_at: String,
    pub snapshot_format: String,
    #[serde(rename = "generation")]
    pub artifact_id: String,
}

pub fn root(data_root: &str, daemon_instance_id: &str) -> String {
    join(&[data_root, "pty-hosts", daemon_instance_id])
}

pub fn registry_dir(data_root: &str, daemon_instance_id: &str) -> String {
    join(&[&root(data_root, daemon_instance_id), "registry"])
}

pub fn session_registry_path(
    data_root: &str,
    daemon_instance_id: &str,
    session_id: &str,
) -> String {
    let name = format!("{session_id}.json");
    join(&[&registry_dir(data_root, daemon_instance_id), &name])
}

pub fn host_registry_dir(data_root: &str, daemon_instance_id: &str) -> String {
    join(&[&root(data_root, daemon_instance_id), "hosts"])
}

pub fn host_registry_path(data_root: &str, daemon_instance_id: &str, incarnation: &str) -> String {
    let name = format!("{incarnation}.json");
    join(&[&host_registry_dir(data_root, daemon_instance_id), &name])
}

pub fn log_path(data_root: &str, daemon_instance_id: &str) -> String {
    join(&[&root(data_root, daemon_instance_id), "log", "host.log"])
}

fn socket_dir(data_root: &str, daemon_instance_id: &str) -> String {
    join(&[&root(data_root, daemon_instance_id), "sock"])
}

pub fn socket_path(
    data_root: &str,
    daemon_instance_id: &str,
    incarnation: &str,
) -> Result<String, String> {
    socket_path_in(&socket_dir(data_root, daemon_instance_id), incarnation)
}

/// The path is cut to what the system allows for a socket.
pub fn socket_path_in(root: &str, incarnation: &str) -> Result<String, String> {
    const LIMIT: usize = if cfg!(target_os = "linux") { 108 } else { 104 };
    let incarnation = incarnation.trim();
    if incarnation.is_empty() || incarnation.contains(['/', '\\']) {
        return Err("invalid host incarnation".into());
    }
    let available = LIMIT.saturating_sub(1 + root.len() + 1 + ".sock".len());
    if available < 5 {
        return Err(format!("unix socket directory path too long: {root}"));
    }
    let kept = &incarnation[..incarnation.floor_char_boundary(available)];
    Ok(join(&[root, &format!("{kept}.sock")]))
}

pub fn validate_socket_path(
    data_root: &str,
    daemon_instance_id: &str,
    socket_path: &str,
) -> Result<(), String> {
    validate_socket_path_in(&socket_dir(data_root, daemon_instance_id), socket_path)
}

pub fn validate_socket_path_in(root: &str, socket_path: &str) -> Result<(), String> {
    let inside = rel(&clean(root), &clean(socket_path))
        .ok()
        .filter(|name| name != "." && !name.starts_with("..") && !name.contains('/'));
    match inside {
        None => Err("host socket is outside its socket directory".into()),
        Some(name) if ext(&name) != ".sock" => Err("host socket has an invalid filename".into()),
        Some(_) => Ok(()),
    }
}

pub fn read_host_registry(fs: &Fs, path: &str) -> Result<HostRegistry, ReadError> {
    records::read(fs, path).map_err(|err| err.within("unmarshal PTY host registry"))
}
