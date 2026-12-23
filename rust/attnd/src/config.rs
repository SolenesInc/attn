use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use attn_rt::files::Fs;

use crate::random;

const DEFAULT_DIAGNOSTICS_PORT: u16 = 6060;
const CLIENT_TOKEN_FILE: &str = "client-token";

pub fn env_or(name: &str, fallback: impl FnOnce() -> String) -> String {
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(fallback)
}

pub fn data_dir() -> PathBuf {
    PathBuf::from(env_or("ATTN_DATA_DIR", || {
        format!("{}/.attn", std::env::var("HOME").unwrap_or_default())
    }))
}

pub fn socket_path() -> PathBuf {
    PathBuf::from(env_or("ATTN_SOCKET_PATH", || {
        data_dir().join("attn.sock").display().to_string()
    }))
}

pub fn ws_bind_address() -> String {
    env_or("ATTN_WS_BIND", || "127.0.0.1".into())
}

pub fn ws_port() -> String {
    env_or("ATTN_WS_PORT", || "9849".into())
}

/// Where the diagnostics are served, always on loopback, or None when nobody asked for them.
pub fn diagnostics_address() -> Option<String> {
    let asked = env_or("ATTN_PPROF", String::new).trim().to_lowercase();
    let port = match &asked[..] {
        "" | "0" | "off" | "false" | "no" => return None,
        "1" | "on" | "true" | "yes" => DEFAULT_DIAGNOSTICS_PORT,
        _ => asked
            .rsplit(':')
            .next()?
            .parse()
            .ok()
            .filter(|port| *port > 0)?,
    };
    Some(format!("127.0.0.1:{port}"))
}

fn kept_secret(fs: &Fs, path: &Path, mint: impl FnOnce() -> String) -> Result<String, String> {
    if let Ok(kept) = fs.read_to_string(path)
        && !kept.trim().is_empty()
    {
        return Ok(kept.trim().to_string());
    }
    let minted = mint();
    let write = || {
        let mut file = fs.open(
            OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600),
            path,
        )?;
        std::io::Write::write_all(&mut file, minted.as_bytes())
    };
    write().map_err(|err: std::io::Error| format!("write {}: {err}", path.display()))?;
    Ok(minted)
}

pub fn ensure_client_token(fs: &Fs, dir: &Path) -> Result<String, String> {
    match std::env::var("ATTN_CLIENT_TOKEN") {
        Ok(token) if !token.trim().is_empty() => Ok(token.trim().to_string()),
        _ => kept_secret(fs, &dir.join(CLIENT_TOKEN_FILE), || random::hex(32)),
    }
}

pub fn ensure_daemon_id(fs: &Fs, dir: &Path) -> Result<String, String> {
    kept_secret(fs, &dir.join("daemon-id"), || {
        format!("d-{}", random::hex(16))
    })
}
