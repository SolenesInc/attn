//! Fetches the programs that attn installs on demand: an archive pinned by its digest, unpacked into a staging folder that
//! takes the place of the program's folder only once it is whole.

use std::fs::{File, OpenOptions};
use std::io::{BufReader, Read, Write};
use std::os::unix::fs::OpenOptionsExt;

use attn_foundation::http::Proxies;
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, dir as parent_of, is_local, join, mkdir_all};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{quote, tolerant_text};
use bzip2::read::MultiBzDecoder;
use flate2::read::MultiGzDecoder;
use reqwest::{Response, StatusCode};
use sha2::{Digest, Sha256, Sha512};
use tar::EntryType;
use zip::ZipArchive;

use crate::disk;
use crate::http::{client, innermost, status_line, unanswered};
use crate::json::record;

/// A tripwire on a download's size, so a server that streams without end fails here and not when the disk is full. Receipt
/// (2026-12-20): the largest archive attn downloads, OpenCode 2.4.5 for linux-x64, is 133,365,866 bytes, by the
/// Content-Length its release answers.
const MOST_ARCHIVE_BYTES: u64 = 1 << 30;

/// How much of a download is written at a time.
const WRITTEN_AT_ONCE: usize = 1 << 20;

/// In the folder of a program attn downloaded, holds the version attn downloaded.
const VERSION_FILE: &str = ".attn-version";

record! {
    /// One platform's download: where it is, and its digest as "<algorithm>:<hex>".
    Archive {
        url: String = "url",
        digest: String = "digest",
    }
}

/// Puts a version of a program in `dir`. `fill` writes the program into its second folder and may keep its working files in
/// the first. The program takes the place of `dir` only once `fill` succeeds, so `dir` never holds a partial one. A caller
/// ends it through the context of `fill` and awaits it: dropped, it leaves its working folder until the next install.
pub async fn install<F: Future<Output = Result<(), String>>>(
    dir: &str,
    version: &str,
    fill: impl FnOnce(String, String) -> F,
) -> Result<(), String> {
    let at = dir.to_string();
    let scratch = files::run(move |fs| staging(fs, &at)).await?;
    let into = join(&[&scratch, "program"]);
    let filled = fill(scratch.clone(), into.clone()).await;
    let (dir, version) = (dir.to_string(), format!("{version}\n"));
    files::run(move |fs| {
        let installed = filled.and_then(|()| {
            let recorded = join(&[&into, VERSION_FILE]);
            disk::write(fs, &recorded, version, 0o644).map_err(|err| err.to_string())?;
            remove_all(fs, &dir)?;
            fs.rename(&into, &dir)
                .map_err(|err| format!("rename {into} {dir}: {}", os_error(&err)))
        });
        let _ = remove_all(fs, &scratch);
        installed
    })
    .await
}

/// A new folder beside the program's, once those that earlier installs left are gone.
fn staging(fs: &Fs, dir: &str) -> Result<String, String> {
    let parent = parent_of(dir);
    mkdir_all(fs, &parent, 0o755).map_err(|err| err.to_string())?;
    let prefix = format!(".install-{}-", base(dir));
    for entry in fs.read_dir(&parent).unwrap_or_default() {
        if entry.file_name().to_string_lossy().starts_with(&prefix) {
            let _ = fs.remove_dir_all(entry.path());
        }
    }
    let made = fs.create_temp_dir(&parent, &prefix);
    let made = made.map_err(|err| PathError::new("mkdir", &parent, err).to_string())?;
    Ok(made.to_string_lossy().into_owned())
}

fn remove_all(fs: &Fs, path: &str) -> Result<(), String> {
    let removed = match fs.symlink_metadata(path) {
        Ok(info) if !info.is_dir() => fs.remove_file(path),
        _ => fs.remove_dir_all(path),
    };
    match removed {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => {
            Err(PathError::new("unlinkat", path, err).to_string())
        }
        _ => Ok(()),
    }
}

/// The version that `install` last put in `dir`, or nothing when it put none there.
pub fn version(fs: &Fs, dir: &str) -> String {
    let recorded = fs.read(join(&[dir, VERSION_FILE])).unwrap_or_default();
    tolerant_text(&recorded).trim().to_string()
}

/// Fetches the archive into `scratch`, checks its digest, and unpacks it into `into`.
pub async fn unpacked(
    ctx: &CancelCtx,
    archive: &Archive,
    scratch: &str,
    into: &str,
) -> Result<(), String> {
    let file = join(&[scratch, "archive"]);
    fetch(ctx, archive, &file).await?;
    let (url, into) = (archive.url.clone(), into.to_string());
    files::run(move |fs| {
        unpack(fs, &file, &url, &into).map_err(|err| format!("unpack {url}: {err}"))
    })
    .await
}

enum Sum {
    Sha256(Sha256),
    Sha512(Sha512),
}

impl Sum {
    fn of(algorithm: &str) -> Option<Sum> {
        match algorithm {
            "sha256" => Some(Sum::Sha256(Sha256::new())),
            "sha512" => Some(Sum::Sha512(Sha512::new())),
            _ => None,
        }
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            Sum::Sha256(sum) => sum.update(data),
            Sum::Sha512(sum) => sum.update(data),
        }
    }

    fn hex(self) -> String {
        let bytes = match self {
            Sum::Sha256(sum) => sum.finalize().to_vec(),
            Sum::Sha512(sum) => sum.finalize().to_vec(),
        };
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

async fn fetch(ctx: &CancelCtx, archive: &Archive, path: &str) -> Result<(), String> {
    let Archive { url, digest } = archive;
    let (algorithm, want) = digest.split_once(':').unwrap_or((digest, ""));
    let Some(sum) = Sum::of(algorithm) else {
        let digest = quote(digest);
        return Err(format!("attn cannot check the digest {digest} of {url}"));
    };
    let client = client(Proxies::of_environment()).await?;
    let failed = |why: String| format!("download {url}: {why}");
    let answer = ctx.wait(client.get(url).send()).await;
    let answer = answer.map_err(|ended| failed(ended.to_string()))?;
    let answer = answer.map_err(|err| failed(unanswered("Get", url, &err)))?;
    if answer.status() != StatusCode::OK {
        return Err(format!("{url} answered {}", status_line(&answer)));
    }
    let created = path.to_string();
    let file = files::run(move |fs| {
        let mut how = OpenOptions::new();
        how.write(true).create(true).truncate(true).mode(0o666);
        fs.open(&how, &created)
            .map_err(|err| PathError::new("open", &created, err).to_string())
    });
    let received = receive(ctx, answer, file.await?, sum)
        .await
        .map_err(failed)?;
    match received {
        None => Err(format!("{url} sent more than {MOST_ARCHIVE_BYTES} bytes")),
        Some(sum) if sum != want.to_lowercase() => {
            Err(format!("{url} does not match its {algorithm} digest"))
        }
        Some(_) => Ok(()),
    }
}

/// The digest of what was written, or nothing when the answer is too long.
async fn receive(
    ctx: &CancelCtx,
    mut answer: Response,
    mut file: File,
    mut sum: Sum,
) -> Result<Option<String>, String> {
    let mut received = 0;
    loop {
        let mut batch = Vec::with_capacity(WRITTEN_AT_ONCE);
        let mut more = true;
        while more && batch.len() < WRITTEN_AT_ONCE {
            let chunk = ctx.wait(answer.chunk()).await;
            let chunk = chunk.map_err(|ended| ended.to_string())?;
            match chunk.map_err(|err| innermost(&err))? {
                Some(chunk) => batch.extend_from_slice(&chunk),
                None => more = false,
            }
        }
        received += batch.len() as u64;
        if received > MOST_ARCHIVE_BYTES {
            return Ok(None);
        }
        (file, sum) = files::run(move |_| {
            sum.update(&batch);
            file.write_all(&batch).map(|()| (file, sum))
        })
        .await
        .map_err(|err| os_error(&err))?;
        if !more {
            let closed = files::run(move |_| files::close(file)).await;
            closed.map_err(|err| os_error(&err))?;
            return Ok(Some(sum.hex()));
        }
    }
}

fn unpack(fs: &Fs, path: &str, url: &str, into: &str) -> Result<(), String> {
    let mut how = OpenOptions::new();
    let file = fs
        .open(how.read(true), path)
        .map_err(|err| PathError::new("open", path, err).to_string())?;
    let file = BufReader::new(file);
    if url.ends_with(".zip") {
        unzip(fs, file, into)
    } else if url.ends_with(".tar.bz2") {
        untar(fs, MultiBzDecoder::new(file), into)
    } else {
        untar(fs, MultiGzDecoder::new(file), into)
    }
}

fn neither(name: &str) -> String {
    format!("{name} is neither a file nor a folder")
}

fn untar(fs: &Fs, stream: impl Read, into: &str) -> Result<(), String> {
    let mut archive = tar::Archive::new(stream);
    for entry in archive.entries().map_err(|err| os_error(&err))? {
        let mut entry = entry.map_err(|err| os_error(&err))?;
        let name = tolerant_text(&entry.path_bytes()).into_owned();
        if is_sparse(&mut entry).map_err(|err| os_error(&err))? {
            return Err(format!(
                "{name} is a sparse file, which attn does not unpack"
            ));
        }
        let is_old_folder = entry.header().as_old().linkflag == [0] && name.ends_with('/');
        match entry.header().entry_type() {
            EntryType::Regular if is_old_folder => mkdir(fs, into, &name)?,
            EntryType::Directory => mkdir(fs, into, &name)?,
            EntryType::Regular => {
                let mode = entry.header().mode().map_err(|err| os_error(&err))?;
                place(fs, into, &name, mode & 0o777, &mut entry)?;
            }
            _ => return Err(neither(&name)),
        }
    }
    Ok(())
}

/// Whether the entry holds only the parts of a file that are not empty.
fn is_sparse(entry: &mut tar::Entry<impl Read>) -> std::io::Result<bool> {
    for extension in entry.pax_extensions()?.into_iter().flatten() {
        if extension?.key_bytes().starts_with(b"GNU.sparse.") {
            return Ok(true);
        }
    }
    Ok(false)
}

fn unzip(fs: &Fs, file: BufReader<File>, into: &str) -> Result<(), String> {
    const KIND: u32 = 0o170_000;
    const REGULAR: u32 = 0o100_000;
    const FOLDER: u32 = 0o040_000;
    let mut archive = ZipArchive::new(file).map_err(|err| innermost(&err))?;
    for at in 0..archive.len() {
        let mut entry = archive.by_index(at).map_err(|err| innermost(&err))?;
        let name = tolerant_text(entry.name_raw()).into_owned();
        let mode = entry.unix_mode().unwrap_or(0o666);
        if entry.is_dir() || mode & KIND == FOLDER {
            mkdir(fs, into, &name)?;
        } else if matches!(mode & KIND, 0 | REGULAR) {
            place(fs, into, &name, mode & 0o777, &mut entry)?;
        } else {
            return Err(neither(&name));
        }
    }
    Ok(())
}

fn inside(into: &str, name: &str) -> Result<String, String> {
    if is_local(name) {
        Ok(join(&[into, name]))
    } else {
        Err(format!("{name} is outside the archive"))
    }
}

fn mkdir(fs: &Fs, into: &str, name: &str) -> Result<(), String> {
    mkdir_all(fs, &inside(into, name)?, 0o755).map_err(|err| err.to_string())
}

fn place(fs: &Fs, into: &str, name: &str, mode: u32, from: &mut impl Read) -> Result<(), String> {
    let path = inside(into, name)?;
    mkdir_all(fs, &parent_of(&path), 0o755).map_err(|err| err.to_string())?;
    let mut how = OpenOptions::new();
    how.write(true).create_new(true).mode(mode | 0o200);
    let mut out = fs
        .open(&how, &path)
        .map_err(|err| PathError::new("open", &path, err).to_string())?;
    std::io::copy(from, &mut out).map_err(|err| os_error(&err))?;
    files::close(out).map_err(|err| os_error(&err))
}
