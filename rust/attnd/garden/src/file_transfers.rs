//! Moves a file into a seed's folder or out of it. A receipt on disk says how far the move came, so the same command
//! after a crash goes on where it stopped.

use std::io::{Error as IoError, ErrorKind};
use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::crashpoint;
use attn_rt::files::Fs;
use attn_rt::golang;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{filepath, quote};

use attnd_base::garden::file_transfers::{
    Done, Receipt, STAGED, Transfer, VERSION, at, hash_regular_file, modified_ns, receipt_path,
    sync_directory, taken, write_receipt,
};
use attnd_macros::methods;

const INSTALLED: &str = "installed";

const COMPLETE: &str = "complete";

const CRASH_AFTER_INSTALLED: &str = "seed-file-installed";

#[methods]
impl Receipt {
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

fn is_missing(fs: &Fs, path: &str) -> bool {
    let info = fs.symlink_metadata(path);
    info.is_err_and(|err| err.kind() == ErrorKind::NotFound)
}

fn holds(fs: &Fs, path: &str, hash: &str) -> bool {
    hash_regular_file(fs, path).is_ok_and(|got| got == hash)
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

#[methods]
impl Transfer {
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
