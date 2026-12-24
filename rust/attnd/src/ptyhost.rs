use std::fs::{File, OpenOptions, Permissions};
use std::io::{Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use attn_rt::files::{self, Fs};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::pty::Error;

pub const BINARY_NAME: &str = "attn-pty-host";
pub const CAPABILITY_PROBE_CHILD: &str = "probe_child";
pub const PROBE_CHILD_FLAG: &str = "--probe-child";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct HostRegistry {
    pub daemon_instance_id: String,
    pub host_pid: i32,
    pub socket_path: String,
    pub control_token: String,
    #[serde(rename = "generation")]
    pub artifact_id: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct RegistryEntry {
    pub version: i64,
    pub daemon_instance_id: String,
    pub session_id: String,
    pub worker_pid: i32,
    pub child_pid: i32,
    pub socket_path: String,
    pub control_token: String,
}

pub fn root(data_root: &Path, daemon_instance_id: &str) -> PathBuf {
    data_root.join("pty-hosts").join(daemon_instance_id)
}

pub fn registry_dir(data_root: &Path, daemon_instance_id: &str) -> PathBuf {
    root(data_root, daemon_instance_id).join("registry")
}

pub fn session_registry_path(
    data_root: &Path,
    daemon_instance_id: &str,
    session_id: &str,
) -> PathBuf {
    registry_dir(data_root, daemon_instance_id).join(format!("{session_id}.json"))
}

pub fn host_registry_dir(data_root: &Path, daemon_instance_id: &str) -> PathBuf {
    root(data_root, daemon_instance_id).join("hosts")
}

pub fn host_registry_path(
    data_root: &Path,
    daemon_instance_id: &str,
    incarnation: &str,
) -> PathBuf {
    host_registry_dir(data_root, daemon_instance_id).join(format!("{incarnation}.json"))
}

pub fn log_path(data_root: &Path, daemon_instance_id: &str) -> PathBuf {
    root(data_root, daemon_instance_id)
        .join("log")
        .join("host.log")
}

pub fn socket_path(
    data_root: &Path,
    daemon_instance_id: &str,
    incarnation: &str,
) -> Result<PathBuf, Error> {
    let dir = root(data_root, daemon_instance_id).join("sock");
    let limit: usize = if cfg!(target_os = "linux") { 108 } else { 104 };
    let available = limit.saturating_sub(1 + dir.as_os_str().len() + 1 + ".sock".len());
    if available < 5 {
        return Err(Error::other(format!(
            "unix socket directory path too long: {}",
            dir.display()
        )));
    }
    Ok(dir.join(format!(
        "{}.sock",
        &incarnation[..available.min(incarnation.len())]
    )))
}

pub fn validate_socket_path(
    data_root: &Path,
    daemon_instance_id: &str,
    socket: &Path,
) -> Result<(), Error> {
    let dir = root(data_root, daemon_instance_id).join("sock");
    let inside = socket.strip_prefix(&dir).ok().filter(|rel| {
        let mut parts = rel.components();
        matches!(
            (parts.next(), parts.next()),
            (Some(Component::Normal(_)), None)
        )
    });
    match inside {
        None => Err(Error::other("host socket is outside its socket directory")),
        Some(name) if name.extension().is_none_or(|ext| ext != "sock") => {
            Err(Error::other("host socket has an invalid filename"))
        }
        Some(_) => Ok(()),
    }
}

pub fn json_files(fs: &Fs, dir: &Path) -> Vec<PathBuf> {
    let mut paths = fs.list(dir).unwrap_or_default();
    paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    paths.sort();
    paths
}

pub fn read_json<T: serde::de::DeserializeOwned>(fs: &Fs, path: &Path) -> Result<T, Error> {
    let data = fs.read(path)?;
    serde_json::from_slice(&data)
        .map_err(|err| Error::other(format!("unmarshal {}: {err}", path.display())))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Artifact {
    pub id: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactEnvironment {
    pub os: String,
    pub arch: String,
    pub core_protocol: i64,
    pub snapshot_format: String,
    pub probe_contract: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArtifactReceipt {
    pub environment: ArtifactEnvironment,
    pub passed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub checked_at: String,
}

pub fn artifacts_dir(data_root: &Path, daemon_instance_id: &str) -> PathBuf {
    root(data_root, daemon_instance_id).join("artifacts")
}

fn artifact_id(digest: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut id = String::new();
    let (mut bits, mut held) = (0u32, 0u32);
    for byte in digest {
        held = (held << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 && id.len() < 16 {
            bits -= 5;
            id.push(ALPHABET[((held >> bits) & 31) as usize] as char);
        }
    }
    id
}

fn copy_hashing(source: &mut impl Read, mut sink: Option<&mut File>) -> std::io::Result<String> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0u8; 256 * 1024];
    loop {
        let n = source.read(&mut buffer)?;
        if n == 0 {
            return Ok(artifact_id(&digest.finalize()));
        }
        digest.update(&buffer[..n]);
        if let Some(sink) = sink.as_mut() {
            sink.write_all(&buffer[..n])?;
        }
    }
}

pub fn hash_artifact(fs: &Fs, path: &Path) -> Result<String, Error> {
    fs.open(OpenOptions::new().read(true), path)
        .and_then(|mut file| copy_hashing(&mut file, None))
        .map_err(|err| Error::Io(err.kind(), format!("read PTY host binary: {err}")))
}

pub fn stored_artifact(fs: &Fs, dir: &Path, id: &str) -> Option<Artifact> {
    let path = dir.join(id).join(BINARY_NAME);
    fs.metadata(&path)
        .is_ok_and(|info| info.is_file())
        .then(|| Artifact {
            id: id.to_string(),
            path,
        })
}

pub fn import_artifact(fs: &Fs, dir: &Path, source: &Path, id: &str) -> Result<Artifact, Error> {
    if let Some(stored) = stored_artifact(fs, dir, id) {
        return Ok(stored);
    }
    let home = dir.join(id);
    fs.create_dir_all(&home, 0o700)?;
    let staged = home.join(format!("{BINARY_NAME}.{}.tmp", std::process::id()));
    let publish = || -> Result<Artifact, Error> {
        let mut tmp = fs.open(
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .mode(0o600),
            &staged,
        )?;
        if copy_hashing(
            &mut fs.open(OpenOptions::new().read(true), source)?,
            Some(&mut tmp),
        )? != id
        {
            return Err(Error::other(
                "PTY host binary changed after the daemon started",
            ));
        }
        tmp.set_permissions(Permissions::from_mode(0o500))?;
        tmp.sync_all()?;
        drop(tmp);
        let path = home.join(BINARY_NAME);
        fs.rename(&staged, &path)?;
        Ok(Artifact {
            id: id.to_string(),
            path,
        })
    };
    publish().inspect_err(|_| {
        let _ = fs.remove_file(&staged);
    })
}

pub fn stored_artifact_ids(fs: &Fs, dir: &Path) -> Vec<String> {
    let homes = fs
        .list(dir)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| fs.metadata(path).is_ok_and(|info| info.is_dir()));
    homes
        .filter_map(|path| path.file_name()?.to_str().map(String::from))
        .collect()
}

pub fn read_artifact_receipt(fs: &Fs, dir: &Path, id: &str) -> Result<ArtifactReceipt, Error> {
    read_json(fs, &dir.join(id).join("receipt.json"))
}

pub fn write_artifact_receipt(
    fs: &Fs,
    dir: &Path,
    id: &str,
    environment: ArtifactEnvironment,
    reason: Option<&str>,
    at: SystemTime,
) -> Result<(), Error> {
    let receipt = ArtifactReceipt {
        environment,
        passed: reason.is_none(),
        reason: reason.unwrap_or_default().to_string(),
        checked_at: attn_rt::golang::rfc3339_nano(at),
    };
    let path = dir.join(id).join("receipt.json");
    let staged = path.with_extension("json.tmp");
    let payload =
        serde_json::to_vec_pretty(&receipt).map_err(|err| Error::other(err.to_string()))?;
    fs.write(&staged, payload, 0o600)?;
    fs.rename(&staged, &path)?;
    Ok(())
}

pub fn create_private_dir(fs: &Fs, path: &Path) -> std::io::Result<()> {
    fs.create_dir_all(path, 0o700)
}

/// For a caller on the runtime: a registry file is small, but its disk may be slow.
pub async fn read_registry<T: serde::de::DeserializeOwned + Send + 'static>(
    path: &Path,
) -> Result<T, Error> {
    let path = path.to_path_buf();
    files::run(move |fs| read_json(fs, &path)).await
}

/// Every registry file under the folder that reads, in name order, and what is wrong with the ones that do not.
pub async fn read_registries<T: serde::de::DeserializeOwned + Send + 'static>(
    dir: PathBuf,
) -> Vec<(PathBuf, Result<T, Error>)> {
    files::run(move |fs| {
        let read = |path: PathBuf| {
            let entry = read_json(fs, &path);
            (path, entry)
        };
        json_files(fs, &dir).into_iter().map(read).collect()
    })
    .await
}

pub async fn remove_files(paths: Vec<PathBuf>) {
    files::run(move |fs| {
        for path in paths {
            let _ = fs.remove_file(path);
        }
    })
    .await;
}
