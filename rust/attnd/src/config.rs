use std::fs::OpenOptions;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use attn_rt::files::Fs;

use crate::random;

const DEFAULT_DIAGNOSTICS_PORT: u16 = 6060;
const CLIENT_TOKEN_FILE: &str = "client-token";
const BROWSER_HOST_TOKEN_FILE: &str = "browser-host-token";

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

/// The path with its links resolved. The part that does not exist yet stays as it is written.
pub fn canonical_runtime_path(fs: &Fs, path: &Path) -> std::io::Result<PathBuf> {
    let absolute = std::path::absolute(path)?;
    for existing in absolute.ancestors() {
        match fs.canonicalize(existing) {
            Ok(resolved) => {
                let mut whole = resolved;
                for part in absolute.strip_prefix(existing).unwrap_or(Path::new("")) {
                    if part == ".." {
                        whole.pop();
                    } else {
                        whole.push(part);
                    }
                }
                return Ok(whole);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    Ok(absolute)
}

/// What tells the attn commands in a terminal which daemon, data and run they belong to.
pub fn run_env(fs: &Fs, data_root: &Path, lifecycle: &str) -> Vec<String> {
    let resolved = |path: PathBuf| canonical_runtime_path(fs, &path).unwrap_or(path);
    let named = |name, file: &str| {
        PathBuf::from(env_or(name, || data_root.join(file).display().to_string()))
    };
    let label = instance_label();
    let instance = if label == "default" { "" } else { &label };
    [
        ("ATTN_SESSION_HOME", resolved(data_root.into())),
        (
            "ATTN_SESSION_BINARY",
            resolved(std::env::current_exe().unwrap_or_default()),
        ),
        ("ATTN_INSTANCE", instance.into()),
        ("ATTN_DATA_DIR", data_root.into()),
        ("ATTN_DB_PATH", named("ATTN_DB_PATH", "home.db")),
        ("ATTN_SOCKET_PATH", socket_path()),
        ("ATTN_WS_PORT", ws_port().into()),
        ("ATTN_CONFIG_PATH", named("ATTN_CONFIG_PATH", "config.json")),
        ("ATTN_PLUGIN_DIR", named("ATTN_PLUGIN_DIR", "plugins")),
        ("ATTN_RUNTIME_LIFECYCLE", lifecycle.into()),
    ]
    .map(|(name, value)| format!("{name}={}", value.display()))
    .to_vec()
}

pub fn instance_label() -> String {
    let named = env_or("ATTN_INSTANCE", String::new).trim().to_lowercase();
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    if named.is_empty() || named.len() > 16 || named.starts_with('-') || !named.bytes().all(allowed)
    {
        return "default".into();
    }
    named
}

/// This daemon runs only a part of attn. On the data of an instance it would leave the work of the other parts undone, so
/// it starts only where a data directory and a port of its own are named.
pub fn check_isolated(fs: &Fs) -> Result<(), String> {
    for name in ["ATTN_DATA_DIR", "ATTN_WS_PORT"] {
        if env_or(name, String::new).is_empty() {
            return Err(format!(
                "refusing to start: {name} is not set. This daemon runs only a part of attn, so it opens no instance's data and does not read ATTN_INSTANCE. Name a data directory of its own in ATTN_DATA_DIR and a port in ATTN_WS_PORT"
            ));
        }
    }
    let resolved = |path: &Path| {
        canonical_runtime_path(fs, path)
            .map_err(|err| format!("refusing to start: resolve {}: {err}", path.display()))
    };
    let database = data_dir().join("home.db");
    let named = PathBuf::from(env_or("ATTN_DB_PATH", || database.display().to_string()));
    if resolved(&named)? != resolved(&database)? {
        return Err(format!(
            "refusing to start: ATTN_DB_PATH is {}, and this daemon opens only {}",
            named.display(),
            database.display()
        ));
    }
    let home = resolved(Path::new(&std::env::var("HOME").unwrap_or_default()))?;
    for path in [data_dir(), socket_path()] {
        let at = resolved(&path)?;
        let holder = at
            .strip_prefix(&home)
            .ok()
            .and_then(|below| below.iter().next());
        let holder = holder.unwrap_or_default().to_string_lossy();
        if holder == ".attn" || holder.starts_with(".attn-") {
            return Err(format!(
                "refusing to start: {} is in {}, where an attn instance keeps its data, and this daemon runs only a part of attn",
                path.display(),
                home.join(&*holder).display()
            ));
        }
    }
    Ok(())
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

/// Empty when no app has written one yet.
pub fn browser_host_token(fs: &Fs, dir: &Path) -> String {
    env_or("ATTN_BROWSER_HOST_TOKEN", || {
        fs.read_to_string(dir.join(BROWSER_HOST_TOKEN_FILE))
            .unwrap_or_default()
    })
    .trim()
    .to_string()
}

pub fn ensure_daemon_id(fs: &Fs, dir: &Path) -> Result<String, String> {
    kept_secret(fs, &dir.join("daemon-id"), || {
        format!("d-{}", random::hex(16))
    })
}
