//! File calls with the errors that Go's os package gives.

use std::fs::{DirEntry, File, Metadata, OpenOptions, Permissions};
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use attn_rt::files::Fs;
use attn_rt::golang::text::os_error;
use bstr::{BStr, BString, ByteSlice};
use rustix::fs::{AtFlags, Mode, OFlags};
use rustix::io::{Errno, retry_on_intr};

use crate::Result;
use crate::error::{Cause, Error};

pub fn path_of(bytes: &[u8]) -> &Path {
    Path::new(std::ffi::OsStr::from_bytes(bytes))
}

/// A path inside a repository, on the disk. Git gives it clean.
pub fn inside(root: &str, path: &BStr) -> PathBuf {
    Path::new(root).join(path_of(path))
}

fn failed(op: &str, path: &Path, err: std::io::Error) -> Error {
    let shown = path.as_os_str().as_bytes().to_str_lossy();
    let message = format!("{op} {shown}: {}", os_error(&err));
    Error::caused(message, Cause::File(err.kind()))
}

pub fn stat(fs: &Fs, path: impl AsRef<Path>) -> Result<Metadata> {
    let path = path.as_ref();
    fs.metadata(path).map_err(|err| failed("stat", path, err))
}

pub fn lstat(fs: &Fs, path: impl AsRef<Path>) -> Result<Metadata> {
    let path = path.as_ref();
    fs.symlink_metadata(path)
        .map_err(|err| failed("lstat", path, err))
}

pub fn open(fs: &Fs, path: impl AsRef<Path>) -> Result<File> {
    let path = path.as_ref();
    fs.open(OpenOptions::new().read(true), path)
        .map_err(|err| failed("open", path, err))
}

pub fn read(fs: &Fs, path: impl AsRef<Path>) -> Result<Vec<u8>> {
    let path = path.as_ref();
    let mut content = Vec::new();
    open(fs, path)?
        .read_to_end(&mut content)
        .map_err(|err| failed("read", path, err))?;
    Ok(content)
}

pub fn read_text(fs: &Fs, path: impl AsRef<Path>) -> Result<String> {
    Ok(read(fs, path)?.to_str_lossy().into_owned())
}

pub fn read_dir(fs: &Fs, path: impl AsRef<Path>) -> Result<Vec<DirEntry>> {
    let path = path.as_ref();
    fs.read_dir(path).map_err(|err| failed("open", path, err))
}

pub fn read_link(fs: &Fs, path: impl AsRef<Path>) -> Result<BString> {
    let path = path.as_ref();
    let target = fs
        .read_link(path)
        .map_err(|err| failed("readlink", path, err))?;
    Ok(target.into_os_string().into_vec().into())
}

/// Go's os.WriteFile: what is there is emptied, and the mode is for a new file.
pub fn write(fs: &Fs, path: impl AsRef<Path>, content: &[u8], mode: u32) -> Result<File> {
    let path = path.as_ref();
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(true).mode(mode);
    let mut file = fs
        .open(&how, path)
        .map_err(|err| failed("open", path, err))?;
    file.write_all(content)
        .map_err(|err| failed("write", path, err))?;
    Ok(file)
}

pub fn create_new(fs: &Fs, path: impl AsRef<Path>, mode: u32) -> Result<File> {
    let path = path.as_ref();
    let mut how = OpenOptions::new();
    how.write(true).create_new(true).mode(mode);
    fs.open(&how, path).map_err(|err| failed("open", path, err))
}

pub fn append(file: &mut File, path: &Path, content: &[u8]) -> Result<()> {
    file.write_all(content)
        .map_err(|err| failed("write", path, err))
}

pub fn change_mode(file: &File, path: &Path, mode: u32) -> Result<()> {
    file.set_permissions(Permissions::from_mode(mode))
        .map_err(|err| failed("chmod", path, err))
}

/// Go's os.MkdirAll.
pub fn make_dirs(fs: &Fs, path: impl AsRef<Path>, mode: u32) -> Result<()> {
    let path = path.as_ref();
    match fs.metadata(path) {
        Ok(info) if info.is_dir() => return Ok(()),
        Ok(_) => {
            return Err(failed(
                "mkdir",
                path,
                std::io::Error::from_raw_os_error(libc::ENOTDIR),
            ));
        }
        Err(_) => {}
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        make_dirs(fs, parent, mode)?;
    }
    match fs.create_dir(path, mode) {
        Err(err) if !fs.symlink_metadata(path).is_ok_and(|info| info.is_dir()) => {
            Err(failed("mkdir", path, err))
        }
        _ => Ok(()),
    }
}

pub fn make_temp_dir(fs: &Fs, dir: impl AsRef<Path>, prefix: &str) -> Result<PathBuf> {
    let dir = dir.as_ref();
    fs.create_temp_dir(dir, prefix)
        .map_err(|err| failed("mkdir", &dir.join(prefix), err))
}

pub fn symlink(fs: &Fs, target: &[u8], link: &Path) -> Result<()> {
    fs.symlink(path_of(target), link)
        .map_err(|err| failed(&format!("symlink {}", target.to_str_lossy()), link, err))
}

pub fn rename(fs: &Fs, from: &str, to: &str) -> Result<()> {
    fs.rename(from, to).map_err(|err| {
        let message = format!("rename {from} {to}: {}", os_error(&err));
        Error::caused(message, Cause::File(err.kind()))
    })
}

/// Go's os.Remove for a file, or nothing when it is not there.
pub fn remove_file_if_any(fs: &Fs, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    match fs.remove_file(path) {
        Err(err) if err.kind() != ErrorKind::NotFound => Err(failed("remove", path, err)),
        _ => Ok(()),
    }
}

/// Go's os.RemoveAll: a file, a link or a whole folder, and no error when nothing is there. It goes on after what cannot
/// be removed, and names the first of those.
pub fn remove_all(_: &Fs, path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    if rustix::fs::unlink(path).is_ok() || rustix::fs::rmdir(path).is_ok() {
        return Ok(());
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        let refused = std::io::Error::from_raw_os_error(libc::EINVAL);
        return Err(failed("RemoveAll", path, refused));
    };
    let parent = match parent.as_os_str().is_empty() {
        true => Path::new("."),
        false => parent,
    };
    match open_dir(rustix::fs::CWD, parent, OFlags::empty()) {
        Ok(above) => remove_from(above.as_fd(), Path::new(name), path),
        Err(Errno::NOENT) => Ok(()),
        Err(err) => Err(failed("open", parent, err.into())),
    }
}

fn open_dir(above: BorrowedFd<'_>, name: &Path, how: OFlags) -> Result<OwnedFd, Errno> {
    let how = how | OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    retry_on_intr(|| rustix::fs::openat(above, name, how, Mode::empty()))
}

/// Goes through open folders, so that a link put in the place of a folder meanwhile leads nowhere.
fn remove_from(above: BorrowedFd<'_>, name: &Path, path: &Path) -> Result<()> {
    let unlink = |how| match retry_on_intr(|| rustix::fs::unlinkat(above, name, how)) {
        Err(Errno::NOENT) => Ok(()),
        removed => removed,
    };
    let refused = match unlink(AtFlags::empty()) {
        Ok(()) => return Ok(()),
        Err(err) => err,
    };
    if !matches!(refused, Errno::ISDIR | Errno::PERM | Errno::ACCESS) {
        return Err(failed("unlinkat", path, refused.into()));
    }
    let left = match open_dir(above, name, OFlags::NOFOLLOW) {
        Ok(dir) => {
            let names = names_in(&dir).map_err(|err| failed("readdirnames", path, err.into()))?;
            let mut left = None;
            for name in &names {
                let name = path_of(name);
                if let Err(err) = remove_from(dir.as_fd(), name, &path.join(name)) {
                    left.get_or_insert(err);
                }
            }
            left
        }
        Err(Errno::NOENT) => return Ok(()),
        Err(Errno::NOTDIR | Errno::LOOP) => return Err(failed("unlinkat", path, refused.into())),
        Err(err) => Some(failed("openfdat", path, err.into())),
    };
    unlink(AtFlags::REMOVEDIR)
        .map_err(|err| left.unwrap_or_else(|| failed("unlinkat", path, err.into())))
}

fn names_in(dir: &OwnedFd) -> Result<Vec<Vec<u8>>, Errno> {
    let mut names = Vec::new();
    for entry in rustix::fs::Dir::read_from(dir)? {
        let name = entry?.file_name().to_bytes().to_vec();
        if name != b"." && name != b".." {
            names.push(name);
        }
    }
    Ok(names)
}

/// Go's os.TempDir, for which an empty TMPDIR is none.
pub fn temp_dir() -> PathBuf {
    match std::env::var_os("TMPDIR") {
        Some(dir) if !dir.is_empty() => dir.into(),
        _ => "/tmp".into(),
    }
}

/// True unless the disk says that nothing is there: what cannot be looked at may exist.
pub fn exists(fs: &Fs, path: &str) -> bool {
    !lstat(fs, path).is_err_and(|err| err.not_found())
}

/// Go's fs.FileMode for a file, whose bits are not the system's.
pub fn go_mode(info: &Metadata) -> u32 {
    const KINDS: [(u32, u32); 6] = [
        (0o040_000, 1 << 31),
        (0o120_000, 1 << 27),
        (0o010_000, 1 << 25),
        (0o140_000, 1 << 24),
        (0o060_000, 1 << 26),
        (0o020_000, 1 << 26 | 1 << 21),
    ];
    const MARKS: [(u32, u32); 3] = [(0o4000, 1 << 23), (0o2000, 1 << 22), (0o1000, 1 << 20)];
    let mode = info.mode();
    let kind = KINDS
        .iter()
        .filter(|(system, _)| mode & 0o170_000 == *system);
    let marks = MARKS.iter().filter(|(system, _)| mode & system != 0);
    kind.chain(marks)
        .fold(mode & 0o777, |bits, (_, go)| bits | go)
}

/// True for Go's setuid, setgid and sticky bits.
pub fn is_marked(go_mode: u32) -> bool {
    go_mode & (1 << 23 | 1 << 22 | 1 << 20) != 0
}

/// The text of Go's FileMode.Type.
pub fn go_type(info: &Metadata) -> String {
    let mode = go_mode(info);
    let letters = (0..32u32).filter(|bit| mode >> (31 - bit) & 1 == 1);
    let kinds: String = letters
        .filter_map(|bit| match bit {
            0 => Some('d'),
            4 => Some('L'),
            5 => Some('D'),
            6 => Some('p'),
            7 => Some('S'),
            10 => Some('c'),
            _ => None,
        })
        .collect();
    let kinds = if kinds.is_empty() { "-" } else { &kinds };
    format!("{kinds}---------")
}

/// What a walk does with the entry it was shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Walk {
    On,
    /// Does not enter the folder.
    Skip,
}

pub struct Entry<'a> {
    pub path: &'a Path,
    pub name: &'a BStr,
    pub is_dir: bool,
    /// Why the folder, which was shown before without an error, cannot be read, or why the root cannot be looked at.
    pub error: Option<Error>,
}

/// Go's filepath.WalkDir: each entry by name, a folder before what it holds, and links not followed.
pub fn walk(fs: &Fs, root: &Path, see: &mut dyn FnMut(Entry<'_>) -> Result<Walk>) -> Result<()> {
    let (is_dir, error) = match lstat(fs, root) {
        Ok(info) => (info.is_dir(), None),
        Err(err) => (false, Some(err)),
    };
    let unseen = error.is_some();
    let name = root.file_name().unwrap_or(root.as_os_str()).as_bytes();
    let entry = Entry {
        path: root,
        name: name.into(),
        is_dir,
        error,
    };
    if see(entry)? == Walk::On && is_dir && !unseen {
        walk_dir(fs, root, name.into(), see)?;
    }
    Ok(())
}

fn walk_dir(
    fs: &Fs,
    dir: &Path,
    name: &BStr,
    see: &mut dyn FnMut(Entry<'_>) -> Result<Walk>,
) -> Result<()> {
    let entries = match read_dir(fs, dir) {
        Ok(entries) => entries,
        Err(err) => {
            let unread = Entry {
                path: dir,
                name,
                is_dir: true,
                error: Some(err),
            };
            see(unread)?;
            return Ok(());
        }
    };
    for entry in entries {
        let (path, name) = (entry.path(), entry.file_name());
        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
        let seen = see(Entry {
            path: &path,
            name: name.as_bytes().into(),
            is_dir,
            error: None,
        })?;
        match seen {
            Walk::On if is_dir => walk_dir(fs, &path, name.as_bytes().into(), see)?,
            Walk::Skip if !is_dir => return Ok(()),
            _ => {}
        }
    }
    Ok(())
}
