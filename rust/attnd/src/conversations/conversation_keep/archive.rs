//! The packed copy of one conversation: a tar of its files, named from the harness's home, inside one zstd stream. Go
//! packs and reads the same.

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use attn_foundation::config;
use attn_harness::harness::{ConversationFileSystem, KeptFile};
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use attn_store::KeptConversation;
use tar::{Builder, EntryType, Header};

type Decoder = zstd::Decoder<'static, io::BufReader<File>>;
type Encoder = zstd::Encoder<'static, File>;

/// Go's SpeedDefault.
const LEVEL: i32 = zstd::DEFAULT_COMPRESSION_LEVEL;

/// Where the packed copy of a conversation is, whether or not there is one, and whose files it holds.
pub struct Archive {
    pub agent: String,
    pub resume_id: String,
    pub path: String,
    /// The home of the harnesses, from which the files are named.
    pub home: String,
    /// What a file is to the conversation, by its name.
    pub classify: Box<dyn Fn(&str) -> KeptFile + Send>,
}

/// A new copy that has taken its place. The one that was there stays until `settle` or `undo`.
pub struct Packed {
    pub stored_bytes: i64,
    at: String,
    previous: PathBuf,
}

pub fn path_of(agent: &str, resume_id: &str) -> String {
    let file = format!("{resume_id}.tar.zst");
    filepath::join(&[&config::conversations_dir(), agent, &file])
}

fn said(err: io::Error) -> String {
    os_error(&err)
}

fn at(op: &'static str, path: &str) -> impl FnOnce(io::Error) -> String {
    let path = path.to_string();
    move |err| PathError::new(op, &path, err).to_string()
}

/// Go's LinkError.
fn between(op: &str, from: impl AsRef<Path>, to: impl AsRef<Path>, err: io::Error) -> String {
    let (from, to) = (from.as_ref().display(), to.as_ref().display());
    format!("{op} {from} {to}: {}", said(err))
}

/// Gives as many bytes as the entry's header says, and fails when the file has fewer or more.
struct Sized<R> {
    from: R,
    left: u64,
}

impl<R: Read> Read for Sized<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let read = self.from.read(into)?;
        match self.left.checked_sub(read as u64) {
            None => Err(io::Error::other("archive/tar: write too long")),
            Some(left) if read == 0 && left > 0 && !into.is_empty() => Err(io::Error::other(
                format!("archive/tar: missed writing {left} bytes"),
            )),
            Some(left) => {
                self.left = left;
                Ok(read)
            }
        }
    }
}

impl Archive {
    fn open(&self, fs: &Fs) -> Result<Option<(File, tar::Archive<Decoder>)>, String> {
        let path = &self.path;
        let file = match fs.open(OpenOptions::new().read(true), path) {
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
            opened => opened.map_err(at("open", path))?,
        };
        let packed = file.try_clone().map_err(said)?;
        let decoder = zstd::Decoder::new(packed).map_err(said)?;
        Ok(Some((file, tar::Archive::new(decoder))))
    }

    /// What the copy holds. None when there is no copy.
    pub fn read(&self, fs: &Fs) -> Result<Option<KeptConversation>, String> {
        let Some((file, mut archive)) = self.open(fs)? else {
            return Ok(None);
        };
        let about = file.metadata().map_err(said)?;
        let mut main: Option<(String, u64)> = None;
        for entry in archive.entries().map_err(said)? {
            let entry = entry.map_err(said)?;
            let name = name_of(&entry);
            let larger = main.as_ref().is_none_or(|(_, bytes)| entry.size() > *bytes);
            if larger
                && entry.header().entry_type().is_file()
                && (self.classify)(&name) == KeptFile::Main
            {
                main = Some((name, entry.size()));
            }
        }
        let Some((name, bytes)) = main else {
            let path = &self.path;
            return Err(format!("archive {path} has no main conversation file"));
        };
        Ok(Some(KeptConversation {
            agent: self.agent.clone(),
            resume_id: self.resume_id.clone(),
            source_path: filepath::join(&[&self.home, &name]),
            bytes: bytes as i64,
            stored_bytes: about.len() as i64,
            copied_at: about.modified().ok(),
            ..KeptConversation::default()
        }))
    }

    /// Puts a copy of the files in the place of the one that is there, and keeps what only that one still has.
    pub fn pack(&self, fs: &Fs, files: &[String]) -> Result<Packed, String> {
        let dir = filepath::dir(&self.path);
        fs.create_dir_all(&dir, 0o700).map_err(at("mkdir", &dir))?;
        let made = fs.create_temp(&dir, ".copy-").map_err(at("open", &dir));
        let (file, temporary) = made?;
        let placed = self
            .fill(fs, file, files)
            .and_then(|stored_bytes| self.place(fs, &temporary, stored_bytes));
        let _ = fs.remove_file(&temporary);
        placed
    }

    fn fill(&self, fs: &Fs, file: File, files: &[String]) -> Result<i64, String> {
        let mut encoder = zstd::Encoder::new(file, LEVEL).map_err(said)?;
        encoder.include_checksum(true).map_err(said)?;
        let inputs =
            ConversationFileSystem::open_home(fs, &self.home).map_err(|err| err.to_string())?;
        let mut packing = Packing {
            of: self,
            fs,
            inputs,
            to: Builder::new(encoder),
            written: HashSet::new(),
        };
        for path in files {
            let name = filepath::rel(&self.home, path).ok();
            let name = name.filter(|name| (self.classify)(name) != KeptFile::None);
            let Some(name) = name else {
                return Err(format!("invalid {} conversation file: {path}", self.agent));
            };
            packing.add_root(&name)?;
        }
        packing.add_missing()?;
        let file = packing
            .to
            .into_inner()
            .and_then(Encoder::finish)
            .map_err(said)?;
        file.sync_all().map_err(said)?;
        let stored = file.metadata().map_err(said)?.len();
        files::close(file).map_err(said)?;
        Ok(stored as i64)
    }

    fn place(&self, fs: &Fs, temporary: &Path, stored_bytes: i64) -> Result<Packed, String> {
        let mut previous = temporary.as_os_str().to_owned();
        previous.push(".previous");
        let packed = Packed {
            stored_bytes,
            at: self.path.clone(),
            previous: previous.into(),
        };
        match fs.hard_link(&packed.at, &packed.previous) {
            Err(err) if err.kind() != ErrorKind::NotFound => {
                return Err(between("link", &self.path, &packed.previous, err));
            }
            _ => {}
        }
        if let Err(err) = fs.rename(temporary, &packed.at) {
            packed.settle(fs);
            return Err(between("rename", temporary, &self.path, err));
        }
        Ok(packed)
    }

    /// Puts the files that are gone from the harness's home back there.
    pub fn restore(&self, fs: &Fs, now: SystemTime) -> Result<(), String> {
        let outputs =
            ConversationFileSystem::open_home(fs, &self.home).map_err(|err| err.to_string())?;
        let Some((_, mut archive)) = self.open(fs)? else {
            let gone = io::Error::from_raw_os_error(libc::ENOENT);
            return Err(at("open", &self.path)(gone));
        };
        for entry in archive.entries().map_err(said)? {
            let mut entry = entry.map_err(said)?;
            let name = name_of(&entry);
            if (self.classify)(&name) == KeptFile::None {
                return Err(format!("invalid {} archive path: {name}", self.agent));
            }
            let restored = match entry.header().entry_type() {
                EntryType::Directory => outputs.restore_dir(fs, &name),
                EntryType::Regular => outputs.restore(fs, &mut entry, &name, now),
                _ => return Err(format!("unsupported archive file: {name}")),
            };
            restored.map_err(|err| err.to_string())?;
        }
        Ok(())
    }
}

impl Packed {
    /// The store knows of the new copy, so the one before it goes.
    pub fn settle(self, fs: &Fs) {
        let _ = fs.remove_file(&self.previous);
    }

    /// Puts the copy back that was there before.
    pub fn undo(self, fs: &Fs) -> Result<(), String> {
        if fs.metadata(&self.previous).is_err() {
            return fs.remove_file(&self.at).map_err(at("remove", &self.at));
        }
        let back = fs.rename(&self.previous, &self.at);
        let back = back.map_err(|err| between("rename", &self.previous, &self.at, err));
        self.settle(fs);
        back
    }
}

fn name_of<R: Read>(entry: &tar::Entry<'_, R>) -> String {
    String::from_utf8_lossy(&entry.path_bytes()).into_owned()
}

struct Packing<'a> {
    of: &'a Archive,
    fs: &'a Fs,
    inputs: ConversationFileSystem,
    to: Builder<Encoder>,
    written: HashSet<String>,
}

impl Packing<'_> {
    /// Leaves out a file that is not there.
    fn add_root(&mut self, name: &str) -> Result<(), String> {
        match self.inputs.open(self.fs, name) {
            Err(err) if err.not_found() => Ok(()),
            Err(err) => Err(err.to_string()),
            Ok(file) => self.add(name, file),
        }
    }

    fn add(&mut self, name: &str, file: File) -> Result<(), String> {
        if (self.of.classify)(name) == KeptFile::None {
            return Err(format!("invalid conversation file: {name}"));
        }
        let about = file.metadata().map_err(said)?;
        if !about.is_dir() && !about.is_file() {
            return Err(format!("unsupported conversation file: {name}"));
        }
        let mut header = Header::new_gnu();
        header.set_metadata(&about);
        header.set_mode(about.permissions().mode() & 0o7777);
        self.append(header, name, file, about.is_file())?;
        if !about.is_dir() {
            return Ok(());
        }
        let inside = match self.inputs.read_dir(self.fs, name) {
            Err(err) if err.not_found() => return Ok(()),
            read => read.map_err(|err| err.to_string())?,
        };
        for entry in inside {
            let name = format!("{name}/{}", entry.name);
            let file = self.inputs.open(self.fs, &name);
            self.add(&name, file.map_err(|err| err.to_string())?)?;
        }
        Ok(())
    }

    fn append(
        &mut self,
        mut header: Header,
        name: &str,
        from: impl Read,
        holds_data: bool,
    ) -> Result<(), String> {
        let left = header.size().map_err(said)?;
        let appended = match holds_data {
            true => self.to.append_data(&mut header, name, Sized { from, left }),
            false => self.to.append_data(&mut header, name, io::empty()),
        };
        appended.map_err(said)?;
        self.written.insert(name.into());
        Ok(())
    }

    /// Takes over what travels with the conversation and only the last copy still has. The transcript itself is never
    /// taken from there.
    fn add_missing(&mut self) -> Result<(), String> {
        let Some((_, mut before)) = self.of.open(self.fs)? else {
            return Ok(());
        };
        for entry in before.entries().map_err(said)? {
            let entry = entry.map_err(said)?;
            let name = name_of(&entry);
            if self.written.contains(&name) {
                continue;
            }
            match (self.of.classify)(&name) {
                KeptFile::None => {
                    let agent = &self.of.agent;
                    return Err(format!("invalid {agent} archive path: {name}"));
                }
                KeptFile::Main => continue,
                KeptFile::Auxiliary => {}
            }
            let before = entry.header();
            let kind = before.entry_type();
            let mut header = Header::new_gnu();
            header.set_entry_type(kind);
            header.set_mode(before.mode().map_err(said)?);
            header.set_mtime(before.mtime().map_err(said)?);
            header.set_size(entry.size());
            self.append(header, &name, entry, kind.is_file())?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use attn_rt::files::here;

    use super::*;

    const ID: &str = "5f0c2f6e-3c0b-4a57-9d5c-0a3f6b1f2d10";
    const MAIN: &str = "{\"type\":\"user\"}\n";

    /// As `conversation_archive_values_test.go` has them.
    fn beside_the_transcript() -> [(String, &'static str); 3] {
        let folder = format!(".claude/projects/-work-api/{ID}");
        [
            (
                format!("{folder}/subagents/agent-1.jsonl"),
                "the subagent\n",
            ),
            (
                format!("{folder}/subagents/{}.jsonl", "é".repeat(100)),
                "a long name\n",
            ),
            (format!("{folder}/tool-results/empty.txt"), ""),
        ]
    }

    fn transcript() -> String {
        format!(".claude/projects/-work-api/{ID}.jsonl")
    }

    fn classify(name: &str) -> KeptFile {
        let folder = format!(".claude/projects/-work-api/{ID}");
        match name.strip_prefix(&folder) {
            Some(".jsonl") => KeptFile::Main,
            Some(rest) if rest.is_empty() || rest.starts_with('/') => KeptFile::Auxiliary,
            _ => KeptFile::None,
        }
    }

    struct World(tempfile::TempDir);

    impl World {
        fn new() -> World {
            let world = World(tempfile::tempdir().unwrap());
            here(|fs| fs.create_dir_all(world.at("home"), 0o700)).unwrap();
            world
        }

        fn at(&self, name: &str) -> String {
            self.0.path().join(name).to_string_lossy().into_owned()
        }

        fn archive(&self) -> Archive {
            Archive {
                agent: "claude".into(),
                resume_id: ID.into(),
                path: self.at("conversations/claude/copy.tar.zst"),
                home: self.at("home"),
                classify: Box::new(classify),
            }
        }

        fn write(&self, name: &str, text: &str) -> String {
            let path = self.at(&format!("home/{name}"));
            here(|fs| {
                fs.create_dir_all(filepath::dir(&path), 0o700)?;
                fs.write(&path, text, 0o600)
            })
            .unwrap();
            path
        }

        fn write_all(&self) -> Vec<String> {
            let main = self.write(&transcript(), MAIN);
            for (name, text) in beside_the_transcript() {
                self.write(&name, text);
            }
            let folder = main.strip_suffix(".jsonl").unwrap().to_string();
            vec![main, folder]
        }

        fn text(&self, name: &str) -> Option<String> {
            here(|fs| fs.read_to_string(self.at(&format!("home/{name}")))).ok()
        }

        fn has_all(&self) {
            assert_eq!(self.text(&transcript()).as_deref(), Some(MAIN));
            for (name, text) in beside_the_transcript() {
                assert_eq!(self.text(&name).as_deref(), Some(text), "{name}");
            }
        }
    }

    fn holds_all(archive: &Archive) {
        let kept = here(|fs| archive.read(fs)).unwrap().unwrap();
        assert_eq!(kept.bytes, MAIN.len() as i64);
        let named = filepath::join(&[&archive.home, &transcript()]);
        assert_eq!(kept.source_path, named);
    }

    #[test]
    fn a_copy_that_go_packed_comes_back_whole() {
        let world = World::new();
        let archive = world.archive();
        let packed = include_bytes!("../../../testdata/conversation_by_go.tar.zst");
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        here(|fs| {
            fs.create_dir_all(filepath::dir(&archive.path), 0o700)?;
            fs.write(&archive.path, packed, 0o600)
        })
        .unwrap();
        holds_all(&archive);
        here(|fs| archive.restore(fs, now)).unwrap();
        world.has_all();
        let restored = here(|fs| fs.metadata(world.at(&format!("home/{}", transcript()))));
        assert_eq!(restored.unwrap().modified().unwrap(), now);
    }

    #[test]
    fn a_copy_that_go_packed_is_packed_again_and_comes_back_whole() {
        let world = World::new();
        let archive = world.archive();
        let folder = format!(".claude/projects/-work-api/{ID}");
        let dots = format!(
            "{folder}/{}/..{}",
            "d".repeat(97 - folder.len() - 1),
            "n".repeat(100)
        );
        here(|fs| {
            fs.create_dir_all(filepath::dir(&archive.path), 0o700)?;
            let packed = include_bytes!("../../../testdata/conversation_by_go.tar.zst");
            let mut from = tar::Archive::new(zstd::Decoder::new(&packed[..])?);
            let mut to = Builder::new(zstd::Encoder::new(Vec::new(), LEVEL)?);
            for entry in from.entries()? {
                let entry = entry?;
                let mut header = entry.header().clone();
                to.append_pax_extensions([("path", &*entry.path_bytes())])?;
                header.set_path("named before")?;
                header.set_cksum();
                to.append(&header, entry)?;
            }
            to.append_pax_extensions([("path", dots.as_bytes())])?;
            let mut header = Header::new_ustar();
            header.set_path("named before")?;
            header.set_mode(0o600);
            header.set_size(4);
            header.set_cksum();
            to.append(&header, &b"dots"[..])?;
            fs.write(&archive.path, to.into_inner()?.finish()?, 0o600)
        })
        .unwrap();
        let main = world.write(&transcript(), MAIN);
        let files = [main.clone(), main.strip_suffix(".jsonl").unwrap().into()];
        for _ in 0..2 {
            let packed = here(|fs| archive.pack(fs, &files)).unwrap();
            here(|fs| packed.settle(fs));
        }
        here(|fs| fs.remove_file(&main)).unwrap();
        here(|fs| archive.restore(fs, UNIX_EPOCH)).unwrap();
        world.has_all();
        assert_eq!(world.text(&dots).as_deref(), Some("dots"));
        let (_, mut again) = here(|fs| archive.open(fs)).unwrap().unwrap();
        for entry in again.entries().unwrap() {
            let entry = entry.unwrap();
            assert!(entry.header().as_gnu().is_some(), "{}", name_of(&entry));
        }
    }

    #[test]
    #[ignore = "writes the copy that TestGoReadsTheConversationsThatRustPacked reads"]
    fn packs_the_copy_that_go_reads() {
        let world = World::new();
        let archive = world.archive();
        let files = world.write_all();
        here(|fs| archive.pack(fs, &files).map(|packed| packed.settle(fs))).unwrap();
        let to = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/testdata/conversation_by_rust.tar.zst"
        );
        here(|fs| fs.write(to, fs.read(&archive.path)?, 0o644)).unwrap();
    }

    #[test]
    fn a_new_copy_keeps_what_only_the_last_one_has() {
        let world = World::new();
        let archive = world.archive();
        let files = world.write_all();
        let packed = here(|fs| archive.pack(fs, &files)).unwrap();
        here(|fs| packed.settle(fs));
        holds_all(&archive);
        here(|fs| fs.remove_dir_all(&files[1])).unwrap();
        let grown = format!("{MAIN}{MAIN}");
        world.write(&transcript(), &grown);
        let packed = here(|fs| archive.pack(fs, &files)).unwrap();
        here(|fs| packed.settle(fs));
        here(|fs| fs.remove_file(&files[0])).unwrap();
        here(|fs| archive.restore(fs, UNIX_EPOCH)).unwrap();
        assert_eq!(world.text(&transcript()), Some(grown));
        for (name, text) in beside_the_transcript() {
            assert_eq!(world.text(&name).as_deref(), Some(text), "{name}");
        }
        let left = here(|fs| fs.list(filepath::dir(&archive.path))).unwrap();
        assert_eq!(left.len(), 1, "{left:?}");
    }

    #[test]
    fn a_copy_the_store_does_not_know_of_gives_way_to_the_last_one() {
        let world = World::new();
        let archive = world.archive();
        let files = world.write_all();
        let first = here(|fs| archive.pack(fs, &files)).unwrap();
        here(|fs| first.undo(fs)).unwrap();
        assert!(here(|fs| archive.read(fs)).unwrap().is_none());
        let first = here(|fs| archive.pack(fs, &files)).unwrap();
        here(|fs| first.settle(fs));
        world.write(&transcript(), "longer than what the first copy holds\n");
        let second = here(|fs| archive.pack(fs, &files)).unwrap();
        here(|fs| second.undo(fs)).unwrap();
        holds_all(&archive);
        let third = here(|fs| archive.pack(fs, &files)).unwrap();
        here(|fs| {
            fs.remove_file(&archive.path)?;
            fs.create_dir_all(filepath::join(&[&archive.path, "in the way"]), 0o700)
        })
        .unwrap();
        assert!(here(|fs| third.undo(fs)).is_err());
        let left = here(|fs| fs.list(filepath::dir(&archive.path))).unwrap();
        assert_eq!(left.len(), 1, "{left:?}");
    }

    #[test]
    fn a_transcript_that_grows_while_it_is_packed_fails_the_copy() {
        let read = |left| {
            let mut all = Vec::new();
            let mut from = Sized {
                from: &b"four"[..],
                left,
            };
            from.read_to_end(&mut all).map(|_| all)
        };
        assert_eq!(read(4).unwrap(), b"four");
        assert!(read(3).is_err() && read(5).is_err());
    }
}
