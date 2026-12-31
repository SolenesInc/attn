//! How a moving home travels: one line of JSON that says what comes, then a tar of the databases and the files inside one
//! zstd stream. Go sends and reads the same.

use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions, Permissions};
use std::io;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::Arc;

use attn_asks::homemove;
use attn_asks::homemove::Record;
use attn_git::disk;
use attn_git::disk::Walk;
use attn_harness::chatlog;
use attn_links::bridge::{BulkStream, Conn};
use attn_rt::files::Fs;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, files, gojson, golang};
use sha2::{Digest, Sha256};
use tar::{Archive, Builder, EntryType, Header};
use tokio::runtime::Handle;

use crate::analytics::encode_hex;
use crate::home_move::{STAGE_CHANNEL, Stage, Staged, Steps};
use crate::prelude::*;
use attnd_base::home::home_move_unit::{at, is_there};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

/// Go's SpeedFastest.
const LEVEL: i32 = 1;

/// The buffer of Go's io.Copy.
const COPY_BUFFER: usize = 32 << 10;

const HOME_DB: &str = "home.db";

const FILES: &str = "files/";

const CHATS: &str = "chats/";

/// What the name of a link's target has room for in a tar's header.
const LINK_ROOM: usize = 100;

/// The copies of the home's databases, by their paths.
pub struct MovedDatabases {
    pub home: String,
    /// The folder of the chats.
    pub chats: Option<String>,
}

/// The stream of a bridge, for a thread that may block.
#[derive(Clone)]
pub(super) struct Blocking {
    stream: Arc<BulkStream>,
    runtime: Handle,
}

impl Blocking {
    /// Called inside the runtime, before the thread that blocks begins.
    pub fn new(stream: Arc<BulkStream>) -> Blocking {
        Blocking {
            stream,
            runtime: Handle::current(),
        }
    }
}

impl Read for Blocking {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        #[expect(
            clippy::disallowed_methods,
            reason = "blocking Read/Write adapter bridges async stream on a worker thread"
        )]
        let read = self.runtime.block_on(self.stream.read(to));
        read.or_else(|err| match err.is_eof() {
            true => Ok(0),
            false => Err(io::Error::other(err)),
        })
    }
}

impl Write for Blocking {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        #[expect(
            clippy::disallowed_methods,
            reason = "blocking Read/Write adapter bridges async stream on a worker thread"
        )]
        let written = self.runtime.block_on(self.stream.write(data));
        written.map(|()| data.len()).map_err(io::Error::other)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn said(err: impl Into<io::Error>) -> String {
    os_error(&err.into())
}

/// The next line, as Go's decoder reads one value.
pub(super) fn line_of(from: &mut impl BufRead) -> Result<Vec<u8>, String> {
    let mut line = Vec::new();
    from.read_until(b'\n', &mut line).map_err(said)?;
    match line.last() {
        None => Err("EOF".into()),
        Some(b'\n') => Ok(line),
        Some(_) => Err("unexpected EOF".into()),
    }
}

pub(super) fn list_moving_files(
    fs: &Fs,
    root: &str,
    roots: &[String],
) -> Result<Vec<homemove::File>, String> {
    homemove::check_roots(roots)?;
    let mut files = Vec::new();
    for moving in roots {
        let from = filepath::join(&[root, moving]);
        if !is_there(fs, &from) {
            continue;
        }
        let walked = disk::walk(fs, Path::new(&from), &mut |entry| {
            if let Some(err) = entry.error {
                return Err(err);
            }
            if entry.is_dir {
                return Ok(Walk::On);
            }
            let info = disk::lstat(fs, entry.path)?;
            let path = entry.path.to_string_lossy();
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let mut file = homemove::File {
                path: relative.trim_start_matches('/').into(),
                ..homemove::File::default()
            };
            if info.is_symlink() {
                file.link = disk::read_link(fs, entry.path)?.to_string();
            } else if info.is_file() {
                let content = disk::open(fs, entry.path)?;
                let (sum, size) = sum_of(content, &mut io::sink())
                    .map_err(|err| attn_git::Error::new(at("read", &path)(err)))?;
                file.sha256 = sum;
                file.size = size;
                file.mode = info.permissions().mode() & 0o777;
            } else {
                return Ok(Walk::On);
            }
            files.push(file);
            Ok(Walk::On)
        });
        walked.map_err(|err| err.to_string())?;
    }
    Ok(files)
}

/// Reads as many bytes as the header has said, and counts them for the caller of the move.
struct Counted<'a> {
    from: File,
    left: u64,
    total: i64,
    steps: &'a mut Steps,
}

impl Read for Counted<'_> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            return match self.from.read(&mut [0])? {
                0 => Ok(0),
                _ => Err(io::Error::other("archive/tar: write too long")),
            };
        }
        let room = to
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let count = self.from.read(&mut to[..room])?;
        if count == 0 {
            let missed = self.left;
            return Err(io::Error::other(format!(
                "archive/tar: missed writing {missed} bytes"
            )));
        }
        self.left -= count as u64;
        self.steps.copied(count, self.total);
        Ok(count)
    }
}

/// Counts what goes over the bridge.
struct Wired {
    to: Blocking,
    count: usize,
}

impl Write for Wired {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let count = self.to.write(data)?;
        self.count += count;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

fn add(
    fs: &Fs,
    archive: &mut Builder<impl Write>,
    name: &str,
    path: &str,
    file: &homemove::File,
    total: i64,
    steps: &mut Steps,
) -> Result<(), String> {
    let mut header = Header::new_gnu();
    if !file.link.is_empty() {
        let link = fs.read_link(path).map_err(at("readlink", path))?;
        let link = link.as_os_str().as_bytes();
        if link.len() > LINK_ROOM {
            let whole = [("linkpath", link)];
            archive.append_pax_extensions(whole).map_err(said)?;
        }
        let shown = &link[..link.len().min(LINK_ROOM)];
        header.set_link_name_literal(shown).map_err(said)?;
        header.set_entry_type(EntryType::Symlink);
        header.set_mode(0o777);
        header.set_size(0);
        return archive
            .append_data(&mut header, name, io::empty())
            .map_err(said);
    }
    let mut how = OpenOptions::new();
    let from = fs.open(how.read(true), path).map_err(at("open", path))?;
    let size = from.metadata().map_err(at("stat", path))?.len();
    header.set_entry_type(EntryType::Regular);
    header.set_mode(file.mode);
    header.set_size(size);
    let content = Counted {
        from,
        left: size,
        total,
        steps,
    };
    archive
        .append_data(&mut header, name, content)
        .map_err(said)
}

fn send(
    fs: &Fs,
    root: &str,
    stage: &Stage,
    databases: &MovedDatabases,
    stream: &Blocking,
    steps: &mut Steps,
) -> Result<(), String> {
    let mut header = golang::json(stage).map_err(|err| err.to_string())?;
    header.push('\n');
    let files = &stage.record.files;
    let mut total: i64 = files.iter().map(|file| file.size).sum();
    let mut named = vec![(HOME_DB.to_string(), databases.home.clone())];
    if let Some(chats) = &databases.chats {
        for chat in fs.list(chats).map_err(at("open", chats))? {
            let path = chat.to_string_lossy().into_owned();
            named.push((format!("{CHATS}{}", filepath::base(&path)), path));
        }
    }
    for (_, path) in &named {
        total += fs.metadata(path).map_err(at("stat", path))?.len() as i64;
    }
    let wired = Wired {
        to: stream.clone(),
        count: 0,
    };
    let mut writer = BufWriter::new(wired);
    writer.write_all(header.as_bytes()).map_err(said)?;
    let mut encoder = zstd::Encoder::new(writer, LEVEL).map_err(said)?;
    encoder.include_checksum(true).map_err(said)?;
    let mut archive = Builder::new(encoder);
    let of_database = homemove::File {
        mode: 0o600,
        ..homemove::File::default()
    };
    for (name, path) in &named {
        add(fs, &mut archive, name, path, &of_database, total, steps)?;
    }
    for file in files {
        let (name, path) = (
            format!("{FILES}{}", file.path),
            filepath::join(&[root, &file.path]),
        );
        add(fs, &mut archive, &name, &path, file, total, steps)?;
    }
    let mut writer = archive
        .into_inner()
        .and_then(zstd::Encoder::finish)
        .map_err(said)?;
    writer.flush().map_err(said)?;
    steps.wired(writer.get_ref().count);
    steps.tell(total);
    steps.begin("build");
    let line = line_of(&mut BufReader::new(stream.clone()));
    let staged =
        line.and_then(|line| gojson::parse::<Staged>(&line).map_err(|err| err.to_string()));
    let staged = staged.map_err(|err| format!("read the outcome: {err}"))?;
    match staged.error.is_empty() {
        true => Ok(()),
        false => Err(staged.error),
    }
}

#[methods]
impl Daemon {
    /// Sends the home to the target and waits until it has built its own of it.
    pub(super) async fn send_home_move_stage(
        &self,
        ctx: &CancelCtx,
        conn: &Conn,
        stage: Stage,
        databases: MovedDatabases,
        mut steps: Steps,
    ) -> (Steps, Result<(), String>) {
        let (channel, requests) = match conn.open(ctx, STAGE_CHANNEL, &[]).await {
            Ok(opened) => opened,
            Err(err) => return (steps, Err(err.to_string())),
        };
        let stream = Arc::new(conn.bulk(ctx, channel, requests));
        let (root, blocking) = (self.root(), Blocking::new(stream.clone()));
        files::outside(move |fs| {
            let sent = send(fs, &root, &stage, &databases, &blocking, &mut steps);
            stream.close();
            (steps, sent)
        })
        .await
    }
}

/// Copies everything, and gives its sha256 and its size.
fn sum_of(mut from: impl Read, to: &mut impl Write) -> io::Result<(String, i64)> {
    let mut sum = Sha256::new();
    let mut chunk = vec![0; COPY_BUFFER];
    let mut size = 0;
    loop {
        let count = from.read(&mut chunk)?;
        if count == 0 {
            return Ok((encode_hex(&sum.finalize()), size));
        }
        to.write_all(&chunk[..count])?;
        sum.update(&chunk[..count]);
        size += count as i64;
    }
}

fn write_staged(fs: &Fs, path: &str, from: &mut impl Read) -> Result<(String, i64), String> {
    let dir = filepath::dir(path);
    fs.create_dir_all(&dir, 0o700).map_err(at("mkdir", &dir))?;
    let mut how = OpenOptions::new();
    how.create(true).write(true).truncate(true).mode(0o600);
    let mut file = fs.open(&how, path).map_err(at("open", path))?;
    let written = sum_of(from, &mut file).map_err(said)?;
    files::close(file).map_err(at("close", path))?;
    Ok(written)
}

fn stage_link(fs: &Fs, path: &str, link: &str) -> Result<(), String> {
    let dir = filepath::dir(path);
    fs.create_dir_all(&dir, 0o700).map_err(at("mkdir", &dir))?;
    match fs.remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => return Err(at("remove", path)(err)),
        _ => {}
    }
    fs.symlink(link, path).map_err(at("symlink", path))
}

/// The name of a file of the chats, which is in no folder of its own.
fn chat_file(name: &str) -> Option<&str> {
    let file = name.strip_prefix(CHATS)?;
    let is_plain = !file.is_empty() && file != "." && file != ".." && !file.contains('/');
    is_plain.then_some(file)
}

/// Writes what the home sends into the move's folder. Fails when anything of it differs from what the record names.
pub(super) fn receive_files(
    fs: &Fs,
    root: &str,
    record: &Record,
    stream: impl BufRead,
) -> Result<(), String> {
    let id = &record.id;
    let expected = record.files.iter();
    let expected: HashMap<String, &homemove::File> = expected
        .map(|file| (format!("{FILES}{}", file.path), file))
        .collect();
    let broken = |err: io::Error| format!("read the staged files: {}", said(err));
    let mut archive = Archive::new(zstd::Decoder::with_buffer(stream).map_err(said)?);
    let mut received = HashSet::new();
    for entry in archive.entries().map_err(broken)? {
        let mut entry = entry.map_err(broken)?;
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let want = expected.get(&name).copied();
        let target = match want {
            _ if name == HOME_DB => homemove::snapshot(root, id),
            _ if name == chatlog::FILE_NAME => homemove::staged_chat_log(root, id),
            _ if chat_file(&name).is_some() => {
                let staged = homemove::staged_chats(root, id);
                filepath::join(&[&staged, chat_file(&name).unwrap_or_default()])
            }
            Some(want) => filepath::join(&[&homemove::staged_files(root, id), &want.path]),
            None => {
                let name = quote(&name);
                return Err(format!("the home sent {name}, which a move does not carry"));
            }
        };
        if let Some(want) = want.filter(|want| !want.link.is_empty()) {
            let (path, link) = (&want.path, &want.link);
            let is_link = entry.header().entry_type() == EntryType::Symlink;
            let arrived = entry.link_name_bytes();
            if !is_link || arrived.as_deref() != Some(link.as_bytes()) {
                return Err(format!(
                    "{path} arrived as something other than its link to {link}"
                ));
            }
            stage_link(fs, &target, link)?;
            received.insert(name);
            continue;
        }
        let (sum, size) = write_staged(fs, &target, &mut entry)?;
        if let Some(want) = want {
            if sum != want.sha256 || size != want.size {
                return Err(format!(
                    "{} arrived as {size} bytes with sha256 {sum}; the home sent {} bytes with sha256 {}",
                    want.path, want.size, want.sha256
                ));
            }
            if want.mode != 0 {
                let mode = Permissions::from_mode(want.mode);
                fs.set_permissions(&target, mode)
                    .map_err(at("chmod", &target))?;
            }
        }
        received.insert(name);
    }
    if !received.contains(HOME_DB) {
        return Err("the home's database did not arrive".into());
    }
    match expected.keys().find(|name| !received.contains(*name)) {
        Some(name) => Err(format!(
            "{} did not arrive",
            name.strip_prefix(FILES).unwrap_or(name)
        )),
        None => Ok(()),
    }
}
