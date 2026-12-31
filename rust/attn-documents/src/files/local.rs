use std::fs::{File as Handle, Metadata, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

use attn_foundation::{config, filetypes};
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use futures_util::{StreamExt, stream};

use super::{Content, Error, File, Info, NoFile, check_range};
use crate::disk::{self, nanos};

pub struct Local {
    path: String,
    info: Info,
}

pub fn from_home_folder(path: &str) -> String {
    let Some(home) = config::user_home_dir() else {
        return path.to_owned();
    };
    if path == "~" {
        return filepath::clean(&home);
    }
    match path.strip_prefix("~/") {
        Some(rest) => filepath::join(&[&home, rest]),
        None => path.to_owned(),
    }
}

pub fn open_path(fs: &Fs, path: &str, data_folder: &str) -> Result<Local, Error> {
    let path = from_home_folder(path);
    if !filepath::is_abs(&path) {
        return Err(format!("the path must be absolute: {path}").into());
    }
    let resolved = filepath::eval_symlinks(fs, &path).map_err(|err| no_file(&path, err))?;
    if is_inside(fs, &filepath::dir(&resolved), data_folder)? {
        return Err(
            format!("{path} is in attn's own data folder, and attn opens no path there").into(),
        );
    }
    open_resolved(fs, &path, &resolved)
}

pub fn open_inside(fs: &Fs, folder: &str, path: &str) -> Result<Local, Error> {
    if !filepath::is_local(path) {
        return Err(format!("{path} is not a path inside {folder}").into());
    }
    let path = filepath::join(&[folder, path]);
    let resolved = filepath::eval_symlinks(fs, &path).map_err(|err| no_file(&path, err))?;
    if !is_inside(fs, &filepath::dir(&resolved), folder)? {
        return Err(format!("{path} leads out of {folder}").into());
    }
    open_resolved(fs, &path, &resolved)
}

pub fn open_held(fs: &Fs, path: &str, name: &str, media_type: &str) -> Result<Local, Error> {
    let info = Info {
        path: path.to_owned(),
        name: name.to_owned(),
        media_type: media_type.to_owned(),
        ..Info::default()
    };
    open_here(fs, path, info)
}

fn open_resolved(fs: &Fs, path: &str, resolved: &str) -> Result<Local, Error> {
    let link = disk::lstat(fs, path).map_err(|err| err.to_string())?;
    let name = filepath::base(path);
    let mut info = Info {
        path: path.to_owned(),
        media_type: filetypes::media_type(name).to_owned(),
        name: name.to_owned(),
        resolved: resolved.to_owned(),
        last_link: last_link(fs, path),
        ..Info::default()
    };
    if link.is_symlink() {
        resolved.clone_into(&mut info.leads_to);
    }
    open_here(fs, resolved, info)
}

fn last_link(fs: &Fs, path: &str) -> String {
    let mut steps = Path::new(path).ancestors();
    let link = steps.find(|step| {
        let info = fs.symlink_metadata(step);
        info.is_ok_and(|info| info.is_symlink())
    });
    link.map_or(String::new(), |link| link.to_string_lossy().into_owned())
}

pub(super) fn is_inside(fs: &Fs, folder: &str, parent: &str) -> Result<bool, String> {
    let place = |path: &str| match disk::stat(fs, path) {
        Ok(info) => Ok((info.dev(), info.ino())),
        Err(err) => Err(err.to_string()),
    };
    let outer = place(parent)?;
    let mut folder = folder.to_owned();
    loop {
        if place(&folder)? == outer {
            return Ok(true);
        }
        let up = filepath::dir(&folder);
        if up == folder {
            return Ok(false);
        }
        folder = up;
    }
}

const SNIFFED_BYTES: u64 = 8 << 10;

fn open_here(fs: &Fs, path: &str, mut info: Info) -> Result<Local, Error> {
    let (opened, stat) = open_regular(fs, path).map_err(|refused| match refused {
        Refused::Irregular => irregular(&info.path),
        Refused::Failed(err) => no_file(&info.path, err),
    })?;
    info.bytes = stat.len();
    info.version = version_of(&stat);
    let head = read_at(&opened, path, 0, SNIFFED_BYTES.min(stat.len()))?;
    info.text = begins_as_text(&head, stat.len());
    let path = path.to_owned();
    Ok(Local { path, info })
}

pub(super) fn begins_as_text(head: &[u8], size: u64) -> bool {
    let is_cut = (head.len() as u64) < size;
    let is_utf8 = match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(err) => is_cut && err.error_len().is_none(),
    };
    is_utf8 && !head.contains(&0)
}

enum Refused {
    Irregular,
    Failed(PathError),
}

fn irregular(path: &str) -> Error {
    Error::NoFile(NoFile {
        path: path.to_owned(),
        irregular: true,
        ..NoFile::default()
    })
}

/// A file opened by the path it is at follows no symbolic link, which the kernel says with ELOOP.
fn no_file(path: &str, err: PathError) -> Error {
    match err.err.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => Error::NoFile(NoFile {
            path: path.to_owned(),
            ..NoFile::default()
        }),
        _ if err.err.raw_os_error() == Some(libc::ELOOP) => irregular(path),
        _ => Error::Other(err.to_string()),
    }
}

fn open_regular(fs: &Fs, path: &str) -> Result<(Handle, Metadata), Refused> {
    let mut how = OpenOptions::new();
    how.read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    let failed = |call, err| Refused::Failed(PathError::new(call, path, err));
    let opened = fs.open(&how, path).map_err(|err| failed("open", err))?;
    let stat = opened.metadata().map_err(|err| failed("stat", err))?;
    if !stat.is_file() {
        return Err(Refused::Irregular);
    }
    Ok((opened, stat))
}

fn version_of(stat: &Metadata) -> String {
    let modified = stat.modified().map(nanos).unwrap_or_default();
    format!("{}-{modified}", stat.len())
}

fn read_at(opened: &Handle, path: &str, at: u64, most: u64) -> Result<Vec<u8>, Error> {
    let mut content = vec![0; usize::try_from(most).unwrap_or(usize::MAX)];
    loop {
        match opened.read_at(&mut content, at) {
            Ok(count) => {
                content.truncate(count);
                return Ok(content);
            }
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(PathError::new("read", path, err).to_string().into()),
        }
    }
}

// Reads 5 GB/s of cached files. 32 KiB reads 1.3 and 1 MiB 5.3 (oma, 2026-12-24).
const PART: u64 = 256 << 10;

/// An open file between two reads. It is closed where a disk that never answers holds nothing up.
struct Reading {
    opened: Option<Handle>,
    path: String,
    version: String,
    at: u64,
    left: u64,
}

impl Drop for Reading {
    fn drop(&mut self) {
        if let Some(opened) = self.opened.take() {
            files::drop_outside(opened);
        }
    }
}

impl Reading {
    fn open(fs: &Fs, path: String, version: String, at: u64, left: u64) -> Result<Reading, Error> {
        let (opened, stat) = open_regular(fs, &path).map_err(|refused| match refused {
            Refused::Irregular => Error::Other("not a regular file".to_owned()),
            Refused::Failed(err) if disk::is_missing(&err) => Error::Changed,
            Refused::Failed(err) => Error::Other(err.to_string()),
        })?;
        if version_of(&stat) != version {
            return Err(Error::Changed);
        }
        Ok(Reading {
            opened: Some(opened),
            path,
            version,
            at,
            left,
        })
    }

    fn part(mut self) -> Result<Option<(Bytes, Reading)>, Error> {
        let Some(opened) = self.opened.take() else {
            return Ok(None);
        };
        let part = read_at(&opened, &self.path, self.at, PART.min(self.left))?;
        let stat = opened.metadata();
        let stat = stat.map_err(|err| PathError::new("stat", &self.path, err).to_string())?;
        if part.is_empty() || version_of(&stat) != self.version {
            return Err(Error::Changed);
        }
        self.at += part.len() as u64;
        self.left -= part.len() as u64;
        self.opened = (self.left > 0).then_some(opened);
        Ok(Some((Bytes::from(part), self)))
    }
}

impl File for Local {
    fn info(&self) -> &Info {
        &self.info
    }

    fn read<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        from: u64,
        length: u64,
    ) -> BoxFuture<'a, Result<Content, Error>> {
        Box::pin(async move {
            check_range(&self.info, from, length)?;
            let (path, version) = (self.path.clone(), self.info.version.clone());
            let open = files::outside(move |fs| Reading::open(fs, path, version, from, length));
            let reading = ctx.wait(open).await.map_err(Error::Ended)??;
            if length == 0 {
                return Ok(stream::empty().boxed());
            }
            let ctx = ctx.clone();
            let parts = stream::try_unfold(reading, move |reading| {
                let ctx = ctx.clone();
                async move {
                    if reading.opened.is_none() {
                        return Ok(None);
                    }
                    let part = files::outside(move |_| reading.part());
                    ctx.wait(part).await.map_err(Error::Ended)?
                }
            });
            Ok(parts.boxed())
        })
    }
}
