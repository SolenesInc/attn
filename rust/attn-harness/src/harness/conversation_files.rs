use std::fmt;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::fd::{AsFd, OwnedFd};
use std::time::{SystemTime, UNIX_EPOCH};

use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::random;
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, Timespec, Timestamps};
use rustix::io::Errno;

/// The files below the harness home, reached without following a link.
pub struct ConversationFileSystem {
    home: File,
}

#[derive(Debug)]
pub enum ConversationFileError {
    InvalidPath(String),
    NotRegular(String),
    Path(PathError),
    System(io::Error),
}

use ConversationFileError::{InvalidPath, NotRegular};

type Result<T> = std::result::Result<T, ConversationFileError>;

impl ConversationFileError {
    pub fn not_found(&self) -> bool {
        match self {
            ConversationFileError::Path(err) => err.err.kind() == ErrorKind::NotFound,
            ConversationFileError::System(err) => err.kind() == ErrorKind::NotFound,
            InvalidPath(_) | NotRegular(_) => false,
        }
    }
}

impl fmt::Display for ConversationFileError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            InvalidPath(name) => write!(to, "invalid conversation path: {name}"),
            NotRegular(name) => {
                write!(to, "conversation destination is not a regular file: {name}")
            }
            ConversationFileError::Path(err) => err.fmt(to),
            ConversationFileError::System(err) => to.write_str(&os_error(err)),
        }
    }
}

impl std::error::Error for ConversationFileError {}

impl From<Errno> for ConversationFileError {
    fn from(err: Errno) -> ConversationFileError {
        ConversationFileError::System(err.into())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationDirEntry {
    pub name: String,
    pub is_dir: bool,
}

const PRIVATE_DIR: Mode = Mode::RWXU;
const PRIVATE_FILE: Mode = Mode::RUSR.union(Mode::WUSR);

fn open_dir(above: &OwnedFd, name: &str) -> std::result::Result<OwnedFd, Errno> {
    let how = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    rustix::fs::openat(above, name, how, Mode::empty())
}

/// Go's fs.ValidPath without the root.
fn valid(name: &str) -> bool {
    let mut parts = name.split('/');
    parts.all(|part| !matches!(part, "" | "." | ".."))
}

impl ConversationFileSystem {
    pub fn open_home(fs: &Fs, home: &str) -> Result<ConversationFileSystem> {
        let opened = fs.open(OpenOptions::new().read(true), home);
        let failed = |err| ConversationFileError::Path(PathError::new("open", home, err));
        opened
            .map(|home| ConversationFileSystem { home })
            .map_err(failed)
    }

    /// The open folder that a file lies in, and the file's name there.
    fn parent<'a>(&self, name: &'a str, create: bool) -> Result<(OwnedFd, &'a str)> {
        if !valid(name) {
            return Err(InvalidPath(name.into()));
        }
        let (folders, leaf) = name.rsplit_once('/').unwrap_or(("", name));
        let mut above = rustix::io::fcntl_dupfd_cloexec(&self.home, 0)?;
        for part in folders.split('/').filter(|part| !part.is_empty()) {
            let mut next = open_dir(&above, part);
            if create && next.as_ref().is_err_and(|err| *err == Errno::NOENT) {
                make_dir(&above, part)?;
                next = open_dir(&above, part);
            }
            above = next.map_err(|err| {
                let op = "open conversation directory";
                ConversationFileError::Path(PathError::new(op, name, err.into()))
            })?;
        }
        Ok((above, leaf))
    }

    pub fn open(&self, _: &Fs, name: &str) -> Result<File> {
        let (parent, leaf) = self.parent(name, false)?;
        let how = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let opened = rustix::fs::openat(&parent, leaf, how, Mode::empty());
        opened.map(File::from).map_err(|err| {
            let op = "open conversation file";
            ConversationFileError::Path(PathError::new(op, name, err.into()))
        })
    }

    /// What is in a folder, by name.
    pub fn read_dir(&self, fs: &Fs, name: &str) -> Result<Vec<ConversationDirEntry>> {
        let folder = self.open(fs, name)?;
        let mut entries = Vec::new();
        for entry in Dir::read_from(&folder)? {
            let entry = entry?;
            if matches!(entry.file_name().to_bytes(), b"." | b"..") {
                continue;
            }
            let is_dir = match entry.file_type() {
                FileType::Unknown => {
                    let found =
                        rustix::fs::statat(&folder, entry.file_name(), AtFlags::SYMLINK_NOFOLLOW);
                    match found {
                        Err(Errno::NOENT) => continue,
                        found => FileType::from_raw_mode(found?.st_mode) == FileType::Directory,
                    }
                }
                kind => kind == FileType::Directory,
            };
            entries.push(ConversationDirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_dir,
            });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(entries)
    }

    pub fn restore_dir(&self, _: &Fs, name: &str) -> Result<()> {
        let (parent, leaf) = self.parent(name, true)?;
        make_dir(&parent, leaf)?;
        open_dir(&parent, leaf)?;
        Ok(())
    }

    /// Leaves a file that is there as it is.
    pub fn restore(&self, _: &Fs, from: &mut dyn Read, name: &str, now: SystemTime) -> Result<()> {
        let (parent, leaf) = self.parent(name, true)?;
        match is_file(&parent, leaf) {
            Ok(true) => return Ok(()),
            Ok(false) => return Err(NotRegular(name.into())),
            Err(Errno::NOENT) => {}
            Err(err) => return Err(err.into()),
        }
        let temporary = format!(".restore-{}", random::hex(16));
        let how =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let mut output = File::from(rustix::fs::openat(&parent, &temporary, how, PRIVATE_FILE)?);
        let placed = fill_and_link(&parent, &mut output, from, &temporary, leaf, now);
        let _ = rustix::fs::unlinkat(&parent, &temporary, AtFlags::empty());
        match placed {
            Ok(()) => Ok(()),
            Err(ConversationFileError::System(err)) if err.kind() == ErrorKind::AlreadyExists => {
                match is_file(&parent, leaf)? {
                    true => Ok(()),
                    false => Err(NotRegular(name.into())),
                }
            }
            Err(err) => Err(err),
        }
    }
}

fn make_dir(above: &OwnedFd, name: &str) -> Result<()> {
    match rustix::fs::mkdirat(above, name, PRIVATE_DIR) {
        Err(err) if err != Errno::EXIST => Err(err.into()),
        _ => Ok(()),
    }
}

fn is_file(above: &OwnedFd, name: &str) -> std::result::Result<bool, Errno> {
    let found = rustix::fs::statat(above, name, AtFlags::SYMLINK_NOFOLLOW)?;
    Ok(FileType::from_raw_mode(found.st_mode) == FileType::RegularFile)
}

fn fill_and_link(
    parent: &OwnedFd,
    output: &mut File,
    from: &mut dyn Read,
    temporary: &str,
    leaf: &str,
    now: SystemTime,
) -> Result<()> {
    io::copy(from, output).map_err(ConversationFileError::System)?;
    let since = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let stamp = Timespec {
        tv_sec: since.as_secs() as i64,
        tv_nsec: since.subsec_nanos() as _,
    };
    let stamps = Timestamps {
        last_access: stamp,
        last_modification: stamp,
    };
    rustix::fs::futimens(output.as_fd(), &stamps)?;
    rustix::fs::linkat(parent, temporary, parent, leaf, AtFlags::empty())?;
    Ok(())
}
