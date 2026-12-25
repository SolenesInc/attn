use std::fs::OpenOptions;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;

use super::{data_dir, trimmed_env};

pub const CLIENT_TOKEN_FILE: &str = "client-token";

pub fn client_token_path() -> String {
    filepath::join(&[&data_dir(), CLIENT_TOKEN_FILE])
}

/// Empty when the daemon has written none yet.
pub fn client_token(fs: &Fs) -> String {
    let named = trimmed_env("ATTN_CLIENT_TOKEN");
    if !named.is_empty() {
        return named;
    }
    kept_token(fs, &client_token_path())
}

fn kept_token(fs: &Fs, path: &str) -> String {
    let raw = fs.read(path).unwrap_or_default();
    String::from_utf8_lossy(&raw).trim().to_string()
}

pub fn ensure_client_token(fs: &Fs, dir: &str) -> Result<String, String> {
    let named = trimmed_env("ATTN_CLIENT_TOKEN");
    if !named.is_empty() {
        return Ok(named);
    }
    let path = filepath::join(&[dir, CLIENT_TOKEN_FILE]);
    let kept = kept_token(fs, &path);
    if !kept.is_empty() {
        return Ok(kept);
    }
    filepath::mkdir_all(fs, dir, 0o700)
        .map_err(|err| format!("create data directory {dir}: {err}"))?;
    let token = attn_rt::random::hex(32);
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(0o600);
    let file = fs
        .open(&how, &path)
        .map_err(|err| PathError::new("open", &path, err))
        .map_err(|err| format!("write client token {path}: {err}"))?;
    files::write_and_close(file, token.as_bytes())
        .map_err(|(call, err)| PathError::new(call, &path, err))
        .map_err(|err| format!("write client token {path}: {err}"))?;
    fs.set_permissions(&path, PermissionsExt::from_mode(0o600))
        .map_err(|err| PathError::new("chmod", &path, err))
        .map_err(|err| format!("secure client token {path}: {err}"))?;
    Ok(token)
}
