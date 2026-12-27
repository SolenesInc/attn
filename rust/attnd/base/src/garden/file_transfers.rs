use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io::{Error as IoError, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

use attn_documents::notebook::seed_file_transfers_dir;
use attn_foundation::crashpoint;
use attn_garden::garden::LinkedDocument;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{filepath, quote, zero_if_null};
use attn_rt::{clock, files, golang};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const VERSION: i64 = 1;

pub const STAGED: &str = "staged";

const CRASH_AFTER_STAGED: &str = "seed-file-staged";

/// Go's io.Copy buffer.
const COPY_BYTES: usize = 32 * 1024;

pub type Done<T> = std::result::Result<T, String>;

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Receipt {
    #[serde(deserialize_with = "zero_if_null")]
    pub version: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub id: String,
    #[serde(deserialize_with = "zero_if_null", skip_serializing_if = "is_default")]
    pub event_source: String,
    #[serde(deserialize_with = "zero_if_null", skip_serializing_if = "is_default")]
    pub replaces_event_source: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub seed_id: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub operation: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub source: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub destination: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub filename: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub hash: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub size: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub mod_time_ns: i64,
    #[serde(deserialize_with = "zero_if_null")]
    pub device: u64,
    #[serde(deserialize_with = "zero_if_null")]
    pub inode: u64,
    #[serde(deserialize_with = "zero_if_null", skip_serializing_if = "is_default")]
    pub stage: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub legacy: Option<LinkedDocument>,
    #[serde(deserialize_with = "zero_if_null", skip_serializing_if = "is_default")]
    pub replaces: bool,
    #[serde(deserialize_with = "zero_if_null")]
    pub updated_at: String,
}

impl Receipt {
    /// What the event of this transfer is stored under, so that a repeated command tells it once.
    pub fn event_source(&self) -> &str {
        match self.event_source.trim() {
            "" => &self.id,
            source => source,
        }
    }
}

/// What to transfer, with every path absolute and clean.
#[derive(Clone)]
pub struct Transfer {
    pub root: String,
    pub seed: String,
    pub operation: String,
    pub source: String,
    pub destination: String,
    pub filename: String,
    pub legacy: Option<LinkedDocument>,
}

pub fn at<'a>(op: &'static str, path: &'a str) -> impl Fn(IoError) -> String + 'a {
    move |err| PathError::new(op, path, err).to_string()
}

pub fn modified_ns(info: &Metadata) -> i64 {
    info.mtime() * 1_000_000_000 + info.mtime_nsec()
}

fn same_file(one: &Metadata, other: &Metadata) -> bool {
    (one.dev(), one.ino()) == (other.dev(), other.ino())
}

fn hex(sum: impl AsRef<[u8]>) -> String {
    let bytes = sum.as_ref().iter();
    bytes.map(|byte| format!("{byte:02x}")).collect()
}

pub fn checksum(content: &[u8]) -> String {
    hex(Sha256::digest(content))
}

/// Copies what the file holds to the writer, and answers with its hash and its size.
fn hash_into(
    from: &mut File,
    mut to: impl FnMut(&[u8]) -> Done<()>,
    path: &str,
) -> Done<(String, i64)> {
    let mut hasher = Sha256::new();
    let mut size = 0;
    let mut buffer = vec![0; COPY_BYTES];
    loop {
        let read = match from.read(&mut buffer) {
            Err(err) if err.kind() == ErrorKind::Interrupted => continue,
            read => read.map_err(at("read", path))?,
        };
        if read == 0 {
            return Ok((hex(hasher.finalize()), size));
        }
        to(&buffer[..read])?;
        hasher.update(&buffer[..read]);
        size += read as i64;
    }
}

fn open_regular(fs: &Fs, path: &str) -> Result<(File, Metadata), HashError> {
    let mut how = OpenOptions::new();
    how.read(true).custom_flags(libc::O_NOFOLLOW);
    let file = fs.open(&how, path).map_err(|err| HashError {
        missing: err.kind() == ErrorKind::NotFound,
        text: os_error(&err),
    })?;
    let info = file.metadata().map_err(at("stat", path))?;
    if !info.is_file() {
        return Err(format!("{} is not a regular file", quote(path)).into());
    }
    Ok((file, info))
}

#[derive(Debug)]
pub struct HashError {
    pub missing: bool,
    pub text: String,
}

impl From<String> for HashError {
    fn from(text: String) -> HashError {
        HashError {
            missing: false,
            text,
        }
    }
}

pub fn hash_regular_file(fs: &Fs, path: &str) -> Result<String, HashError> {
    let (mut file, _) = open_regular(fs, path)?;
    let (hash, _) = hash_into(&mut file, |_| Ok(()), path)?;
    Ok(hash)
}

pub fn validate_source(fs: &Fs, source: &str) -> Done<()> {
    let info = fs.symlink_metadata(source).map_err(|err| {
        let err = PathError::new("lstat", source, err);
        format!("inspect source {}: {err}", quote(source))
    })?;
    match info.is_file() {
        true => Ok(()),
        false => Err(format!("{} is not a regular file", quote(source))),
    }
}

pub fn sync_directory(fs: &Fs, path: &str) -> Done<()> {
    let dir = fs.open(OpenOptions::new().read(true), path);
    let dir = dir.map_err(at("open", path))?;
    dir.sync_all().map_err(at("sync", path))
}

pub fn receipt_path(root: &str, id: &str) -> String {
    filepath::join(&[&seed_file_transfers_dir(root), &format!("{id}.json")])
}

pub fn write_receipt(fs: &Fs, root: &str, receipt: &mut Receipt) -> Done<()> {
    let dir = seed_file_transfers_dir(root);
    filepath::mkdir_all(fs, &dir, 0o700).map_err(|err| err.to_string())?;
    receipt.updated_at = golang::rfc3339_nano(clock::process().wall());
    let (mut file, path) = fs
        .create_temp(&dir, ".receipt-")
        .map_err(at("open", &dir))?;
    let path = path.to_string_lossy().into_owned();
    let written = || -> Done<()> {
        let text = golang::json(receipt).map_err(|err| err.to_string())? + "\n";
        let saved = file.write_all(text.as_bytes());
        saved.map_err(at("write", &path))?;
        file.sync_all().map_err(at("sync", &path))?;
        files::close(file).map_err(at("close", &path))?;
        let to = receipt_path(root, &receipt.id);
        fs.rename(&path, &to)
            .map_err(|err| format!("rename {path} {to}: {}", os_error(&err)))
    };
    written().inspect_err(|_| {
        let _ = fs.remove_file(&path);
    })?;
    sync_directory(fs, &dir)
}

impl Transfer {
    pub fn receipt_id(&self) -> String {
        let parts = [&self.seed, &self.operation, &self.source, &self.destination];
        let parts: Vec<&str> = parts.into_iter().map(String::as_str).collect();
        checksum(parts.join("\0").as_bytes())
    }

    pub fn stage(&self, fs: &Fs, superseded: Option<&Receipt>) -> Done<Receipt> {
        if self.operation == "detach" {
            match fs.symlink_metadata(&self.destination) {
                Ok(_) => return Err(taken(&self.destination)),
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => return Err(at("lstat", &self.destination)(err)),
            }
        }
        let replaces = fs.symlink_metadata(&self.destination).is_ok();
        let staged = stage_file(fs, &self.source, &filepath::dir(&self.destination))?;
        let mut receipt = Receipt {
            version: VERSION,
            id: self.receipt_id(),
            event_source: uuid::Uuid::new_v4().to_string(),
            replaces_event_source: superseded
                .map(|superseded| superseded.event_source().to_string())
                .unwrap_or_default(),
            seed_id: self.seed.clone(),
            operation: self.operation.clone(),
            source: self.source.clone(),
            destination: self.destination.clone(),
            filename: self.filename.clone(),
            state: STAGED.into(),
            legacy: self.legacy.clone(),
            replaces,
            ..staged
        };
        if let Err(err) = write_receipt(fs, &self.root, &mut receipt) {
            let _ = fs.remove_file(&receipt.stage);
            return Err(err);
        }
        if let Some(superseded) = superseded.filter(|superseded| !superseded.stage.is_empty()) {
            let _ = fs.remove_file(&superseded.stage);
        }
        crashpoint::at_blocking(CRASH_AFTER_STAGED);
        Ok(receipt)
    }
}

pub fn taken(destination: &str) -> String {
    format!(
        "destination {} already exists; choose another path",
        quote(destination)
    )
}

/// Copies the source beside its destination. The receipt has only what the copy says.
fn stage_file(fs: &Fs, source: &str, dir: &str) -> Done<Receipt> {
    validate_source(fs, source)?;
    let before = fs.symlink_metadata(source).map_err(at("lstat", source))?;
    let folder = fs.metadata(dir).map_err(at("stat", dir));
    let folder = folder.and_then(|info| match info.is_dir() {
        true => Ok(()),
        false => Err("not a directory".into()),
    });
    folder.map_err(|err| format!("destination directory {}: {err}", quote(dir)))?;
    let (mut from, opened) = open_regular(fs, source).map_err(|err| err.text)?;
    if !same_file(&before, &opened) {
        return Err(format!(
            "source {} changed before it could be read",
            quote(source)
        ));
    }
    let (mut stage, path) = fs
        .create_temp(dir, ".seed-transfer-")
        .map_err(at("open", dir))?;
    let path = path.to_string_lossy().into_owned();
    let copy = || -> Done<Receipt> {
        let write = |part: &[u8]| stage.write_all(part).map_err(at("write", &path));
        let (hash, size) = hash_into(&mut from, write, source)?;
        stage.sync_all().map_err(at("sync", &path))?;
        let mode = Permissions::from_mode(before.mode() & 0o777);
        stage.set_permissions(mode).map_err(at("chmod", &path))?;
        files::close(stage).map_err(at("close", &path))?;
        let after = fs.symlink_metadata(source).ok();
        let unchanged = after.is_some_and(|after| {
            same_file(&before, &after)
                && before.len() == after.len()
                && modified_ns(&before) == modified_ns(&after)
        });
        if !unchanged || size != before.len() as i64 {
            return Err(format!(
                "source {} changed while it was being copied; nothing was installed",
                quote(source)
            ));
        }
        Ok(Receipt {
            stage: path.clone(),
            hash,
            size,
            mod_time_ns: modified_ns(&before),
            device: before.dev(),
            inode: before.ino(),
            ..Receipt::default()
        })
    };
    copy().inspect_err(|_| {
        let _ = fs.remove_file(&path);
    })
}
