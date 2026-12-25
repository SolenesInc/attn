//! Moves a file into a seed's folder or out of it. A receipt on disk says how far the move came, so the same command
//! after a crash goes on where it stopped.

use std::fs::{File, Metadata, OpenOptions, Permissions};
use std::io::{Error as IoError, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_documents::notebook::seed_file_transfers_dir;
use attn_foundation::crashpoint;
use attn_garden::garden::LinkedDocument;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{filepath, quote, zero_if_null};
use attn_rt::{clock, golang};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const VERSION: i64 = 1;
const STAGED: &str = "staged";
const INSTALLED: &str = "installed";
const COMPLETE: &str = "complete";
const CRASH_AFTER_STAGED: &str = "seed-file-staged";
const CRASH_AFTER_INSTALLED: &str = "seed-file-installed";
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

    pub fn modified_at(&self) -> SystemTime {
        let since = Duration::from_nanos(self.mod_time_ns.unsigned_abs());
        match self.mod_time_ns < 0 {
            true => UNIX_EPOCH - since,
            false => UNIX_EPOCH + since,
        }
    }

    fn superseded(&self, fs: &Fs) -> bool {
        if self.state == COMPLETE && is_missing(fs, &self.destination) {
            return true;
        }
        if self.operation == "detach" || is_missing(fs, &self.source) {
            return false;
        }
        if self.state == COMPLETE && self.operation == "move" {
            return true;
        }
        if !holds(fs, &self.source, &self.hash) {
            return true;
        }
        self.state != STAGED && !holds(fs, &self.destination, &self.hash)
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

/// A transfer that began earlier: one to go on with, or one that newer files replaced.
#[derive(Default)]
pub struct Earlier {
    pub resumable: Option<Receipt>,
    superseded: Option<Receipt>,
}

pub struct Transferred {
    pub receipt: Receipt,
    pub recovered: bool,
    pub replaced: bool,
}

fn at<'a>(op: &'static str, path: &'a str) -> impl Fn(IoError) -> String + 'a {
    move |err| PathError::new(op, path, err).to_string()
}

fn is_missing(fs: &Fs, path: &str) -> bool {
    let info = fs.symlink_metadata(path);
    info.is_err_and(|err| err.kind() == ErrorKind::NotFound)
}

fn modified_ns(info: &Metadata) -> i64 {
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

fn holds(fs: &Fs, path: &str, hash: &str) -> bool {
    hash_regular_file(fs, path).is_ok_and(|got| got == hash)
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

fn sync_directory(fs: &Fs, path: &str) -> Done<()> {
    let dir = fs.open(OpenOptions::new().read(true), path);
    let dir = dir.map_err(at("open", path))?;
    dir.sync_all().map_err(at("sync", path))
}

fn receipt_path(root: &str, id: &str) -> String {
    filepath::join(&[&seed_file_transfers_dir(root), &format!("{id}.json")])
}

fn read_receipt(fs: &Fs, root: &str, id: &str) -> Done<Option<Receipt>> {
    let path = receipt_path(root, id);
    let raw = match fs.read(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(at("open", &path)(err)),
    };
    let receipt: Receipt = serde_json::from_str(&golang::tolerant_json(&raw))
        .map_err(|err| format!("read transfer receipt {id}: {err}"))?;
    if receipt.version != VERSION || receipt.id != id {
        return Err(format!(
            "transfer receipt {id} has an unsupported identity or version"
        ));
    }
    Ok(Some(receipt))
}

fn write_receipt(fs: &Fs, root: &str, receipt: &mut Receipt) -> Done<()> {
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
    fn receipt_id(&self) -> String {
        let parts = [&self.seed, &self.operation, &self.source, &self.destination];
        let parts: Vec<&str> = parts.into_iter().map(String::as_str).collect();
        checksum(parts.join("\0").as_bytes())
    }

    pub fn earlier(&self, fs: &Fs) -> Done<Earlier> {
        let id = self.receipt_id();
        let Some(receipt) = read_receipt(fs, &self.root, &id)? else {
            return Ok(Earlier::default());
        };
        let of = (&receipt.seed_id, &receipt.operation);
        let between = (&receipt.source, &receipt.destination);
        if of != (&self.seed, &self.operation) || between != (&self.source, &self.destination) {
            return Err(format!(
                "transfer receipt {id} does not match this operation"
            ));
        }
        Ok(match receipt.superseded(fs) {
            true => Earlier {
                superseded: Some(receipt),
                resumable: None,
            },
            false => Earlier {
                resumable: Some(receipt),
                superseded: None,
            },
        })
    }

    pub fn run(&self, fs: &Fs) -> Done<Transferred> {
        let earlier = self.earlier(fs)?;
        let recovered = earlier.resumable.is_some();
        let mut receipt = match earlier.resumable {
            Some(receipt) if receipt.state == COMPLETE => {
                verify_completed_detach(fs, &receipt)?;
                return Ok(Transferred {
                    receipt,
                    recovered: true,
                    replaced: false,
                });
            }
            Some(receipt) => receipt,
            None => self.stage(fs, earlier.superseded.as_ref())?,
        };
        if receipt.state == STAGED {
            install(fs, &receipt)?;
            receipt.state = INSTALLED.into();
            receipt.stage = String::new();
            write_receipt(fs, &self.root, &mut receipt)?;
            crashpoint::at_blocking(CRASH_AFTER_INSTALLED);
        }
        if receipt.state != INSTALLED {
            return Err(format!(
                "transfer receipt {} has unknown state {}",
                receipt.id,
                quote(&receipt.state)
            ));
        }
        if self.operation != "copy" {
            remove_unchanged_source(fs, &receipt)?;
        }
        receipt.state = COMPLETE.into();
        write_receipt(fs, &self.root, &mut receipt)?;
        Ok(Transferred {
            recovered,
            replaced: receipt.replaces,
            receipt,
        })
    }

    fn stage(&self, fs: &Fs, superseded: Option<&Receipt>) -> Done<Receipt> {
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

fn taken(destination: &str) -> String {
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

fn install(fs: &Fs, receipt: &Receipt) -> Done<()> {
    let (stage, destination) = (&receipt.stage, &receipt.destination);
    if stage.is_empty() {
        return Err("staged transfer has no staging file".into());
    }
    let (installed, rename) = match receipt.operation == "detach" {
        true => (rename_without_replacing(stage, destination), String::new()),
        false => (
            fs.rename(stage, destination),
            format!("rename {stage} {destination}: "),
        ),
    };
    if let Err(err) = installed {
        let settled = matches!(
            err.kind(),
            ErrorKind::AlreadyExists | ErrorKind::DirectoryNotEmpty | ErrorKind::NotFound
        );
        if !settled {
            return Err(format!("install seed file: {rename}{}", os_error(&err)));
        }
        if !holds(fs, destination, &receipt.hash) {
            return Err(taken(destination));
        }
    }
    sync_directory(fs, &filepath::dir(destination))
        .map_err(|err| format!("sync the seed's folder: {err}"))?;
    match fs.remove_file(stage) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(format!(
            "remove seed file staging file: {}",
            at("remove", stage)(err)
        )),
        _ => Ok(()),
    }
}

fn rename_without_replacing(from: &str, to: &str) -> std::io::Result<()> {
    let (from, to) = (std::ffi::CString::new(from)?, std::ffi::CString::new(to)?);
    #[cfg(target_os = "linux")]
    let renamed = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let renamed = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    match renamed {
        0 => Ok(()),
        _ => Err(IoError::last_os_error()),
    }
}

fn remove_unchanged_source(fs: &Fs, receipt: &Receipt) -> Done<()> {
    let source = &receipt.source;
    let installed = format!(
        "destination is installed at {}, but source {}",
        quote(&receipt.destination),
        quote(source)
    );
    let info = match fs.symlink_metadata(source) {
        Ok(info) => info,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(at("lstat", source)(err)),
    };
    if !info.is_file() {
        return Err(format!(
            "{installed} is no longer the same regular file; it was not removed"
        ));
    }
    let same = info.len() as i64 == receipt.size
        && modified_ns(&info) == receipt.mod_time_ns
        && (info.dev(), info.ino()) == (receipt.device, receipt.inode)
        && holds(fs, source, &receipt.hash);
    if !same {
        return Err(format!(
            "{installed} changed; the newer source was not removed"
        ));
    }
    fs.remove_file(source).map_err(|err| {
        let err = at("remove", source)(err);
        format!("{installed} could not be removed: {err}")
    })?;
    sync_directory(fs, &filepath::dir(source))
        .map_err(|err| format!("source removed, but its directory could not be synced: {err}"))
}

fn verify_completed_detach(fs: &Fs, receipt: &Receipt) -> Done<()> {
    if receipt.operation != "detach" {
        return Ok(());
    }
    let destination = quote(&receipt.destination);
    if !holds(fs, &receipt.destination, &receipt.hash) {
        return Err(format!(
            "completed transfer destination {destination} is missing or changed"
        ));
    }
    match is_missing(fs, &receipt.source) {
        true => Ok(()),
        false => Err(format!(
            "transfer already completed at {destination}, but a file now exists again at source {}",
            quote(&receipt.source)
        )),
    }
}
