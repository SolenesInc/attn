use std::fs::{File, OpenOptions, Permissions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::time::{SystemTime, UNIX_EPOCH};

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{self, join};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::{golang, process};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use super::registry::{BINARY_NAME, root};
use crate::records::{self, ReadError, Step};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Artifact {
    pub id: String,
    pub path: String,
}

/// A build whose file stays until this is dropped.
pub struct KeptArtifact {
    pub artifact: Artifact,
    pub kept: Box<dyn Send + Sync>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactEnvironment {
    pub os: String,
    pub arch: String,
    pub core_protocol: i32,
    pub snapshot_format: String,
    pub probe_contract: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ArtifactReceipt {
    pub environment: ArtifactEnvironment,
    pub passed: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(serialize_with = "write_time", deserialize_with = "read_time")]
    pub checked_at: SystemTime,
}

impl Default for ArtifactReceipt {
    fn default() -> ArtifactReceipt {
        ArtifactReceipt {
            environment: ArtifactEnvironment::default(),
            passed: false,
            reason: String::new(),
            checked_at: golang::parse_rfc3339("0001-01-01T00:00:00Z").unwrap_or(UNIX_EPOCH),
        }
    }
}

fn write_time<S: Serializer>(time: &SystemTime, to: S) -> Result<S::Ok, S::Error> {
    to.serialize_str(&golang::rfc3339_nano(*time))
}

fn read_time<'de, D: Deserializer<'de>>(from: D) -> Result<SystemTime, D::Error> {
    let text = String::deserialize(from)?;
    golang::parse_rfc3339(&text)
        .ok_or_else(|| D::Error::custom(format!("{} is no RFC 3339 time", golang::quote(&text))))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportError {
    /// The binary is no longer the one that was hashed.
    Changed,
    Failed(String),
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ImportError::Changed => {
                to.write_str("PTY host binary changed after the daemon started")
            }
            ImportError::Failed(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for ImportError {}

pub fn artifacts_dir(data_root: &str, daemon_instance_id: &str) -> String {
    join(&[&root(data_root, daemon_instance_id), "artifacts"])
}

pub fn artifact_path(dir: &str, id: &str) -> String {
    join(&[dir, id, BINARY_NAME])
}

fn receipt_path(dir: &str, id: &str) -> String {
    join(&[dir, id, "receipt.json"])
}

fn open_binary(fs: &Fs, path: &str) -> Result<File, String> {
    fs.open(OpenOptions::new().read(true), path).map_err(|err| {
        let why = PathError::new("open", path, err);
        format!("read PTY host binary: {why}")
    })
}

pub fn hash_artifact(fs: &Fs, path: &str) -> Result<String, String> {
    let binary = open_binary(fs, path)?;
    copy_hashing(binary, path, std::io::sink(), "")
        .map_err(|err| format!("read PTY host binary: {err}"))
}

/// Copies to the end and returns the id of what it copied.
fn copy_hashing(
    mut from: impl Read,
    source: &str,
    mut to: impl Write,
    target: &str,
) -> Result<String, PathError> {
    let mut digest = Sha256::new();
    let mut buffer = vec![0; 256 * 1024];
    loop {
        let read = match from.read(&mut buffer) {
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            read => read.map_err(|err| PathError::new("read", source, err))?,
        };
        if read == 0 {
            return Ok(artifact_id(&digest.finalize()));
        }
        digest.update(&buffer[..read]);
        to.write_all(&buffer[..read])
            .map_err(|err| PathError::new("write", target, err))?;
    }
}

/// The first 16 letters of the digest in base32: 5 bits a letter.
fn artifact_id(digest: &[u8]) -> String {
    const LETTERS: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let bit = |at: usize| digest[at / 8] >> (7 - at % 8) & 1;
    let letter = |at: usize| (at * 5..at * 5 + 5).fold(0, |value, at| value << 1 | bit(at));
    (0..16)
        .map(|at| char::from(LETTERS[usize::from(letter(at))]))
        .collect()
}

fn failed(what: &str, why: impl std::fmt::Display) -> ImportError {
    ImportError::Failed(format!("{what}: {why}"))
}

/// Keeps a copy of the binary under its id, unless there is one.
pub fn import_artifact(
    fs: &Fs,
    dir: &str,
    source: &str,
    id: &str,
) -> Result<Artifact, ImportError> {
    if let Some(stored) = stored_artifact(fs, dir, id) {
        return Ok(stored);
    }
    let home = join(&[dir, id]);
    filepath::mkdir_all(fs, &home, 0o700)
        .map_err(|err| failed("create PTY host artifact directory", err))?;
    let binary = open_binary(fs, source).map_err(ImportError::Failed)?;

    let _none_starts = process::hold_starts();
    let (staged, path) = fs
        .create_temp(&home, &format!("{BINARY_NAME}."))
        .map_err(|err| PathError::new("open", &home, err))
        .map_err(|err| failed("stage PTY host artifact", err))?;
    let staged_path = path.to_string_lossy();
    let on_staged = |call, err| PathError::new(call, &staged_path, err);
    let publish = || {
        let copied = copy_hashing(binary, source, &staged, &staged_path)
            .map_err(|err| failed("copy PTY host artifact", err))?;
        if copied != id {
            return Err(ImportError::Changed);
        }
        staged
            .set_permissions(Permissions::from_mode(0o500))
            .map_err(|err| failed("protect PTY host artifact", on_staged("chmod", err)))?;
        staged
            .sync_all()
            .map_err(|err| failed("flush PTY host artifact", on_staged("sync", err)))?;
        files::close(staged)
            .map_err(|err| failed("flush PTY host artifact", on_staged("close", err)))?;
        let artifact = Artifact {
            id: id.into(),
            path: artifact_path(dir, id),
        };
        fs.rename(&path, &artifact.path).map_err(|err| {
            let why = format!("rename {staged_path} {}: {}", artifact.path, os_error(&err));
            failed("publish PTY host artifact", why)
        })?;
        Ok(artifact)
    };
    publish().inspect_err(|_| {
        let _ = fs.remove_file(&path);
    })
}

pub fn stored_artifact(fs: &Fs, dir: &str, id: &str) -> Option<Artifact> {
    let path = artifact_path(dir, id);
    let stored = fs.metadata(&path).is_ok_and(|info| info.is_file());
    stored.then(|| Artifact {
        id: id.into(),
        path,
    })
}

pub fn stored_artifact_ids(fs: &Fs, dir: &str) -> Vec<String> {
    let entries = fs.read_dir(dir).unwrap_or_default();
    entries
        .iter()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect()
}

pub fn remove_artifact(fs: &Fs, dir: &str, id: &str) -> Result<(), String> {
    let home = join(&[dir, id]);
    match fs.remove_dir_all(&home) {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            Err(PathError::new("unlinkat", &home, err).to_string())
        }
        _ => Ok(()),
    }
}

pub fn read_artifact_receipt(fs: &Fs, dir: &str, id: &str) -> Result<ArtifactReceipt, ReadError> {
    records::read(fs, &receipt_path(dir, id))
}

pub fn write_artifact_receipt(
    fs: &Fs,
    dir: &str,
    id: &str,
    receipt: &ArtifactReceipt,
) -> Result<(), String> {
    records::write_atomic(fs, &receipt_path(dir, id), receipt).map_err(|(step, why)| {
        let what = match step {
            Step::Folder => "create receipt.json directory",
            Step::Encode => "marshal receipt.json",
            Step::Write => "write receipt.json",
            Step::Publish => "publish receipt.json",
        };
        format!("{what}: {why}")
    })
}
