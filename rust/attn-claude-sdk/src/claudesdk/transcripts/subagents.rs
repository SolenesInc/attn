use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::CString;
use std::fs::{Metadata, OpenOptions};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use attn_rt::files::Fs;
use serde::{Deserialize, Serialize};

use super::entry::{Fields, literal, quote, read_fields};
use super::stats::read_dir;
use crate::claudesdk::initialize_settings::clean;
use crate::claudesdk::opt::{marshal, zero, zero_list};
use crate::claudesdk::{decode_utf8, json_stringify};

// SDK 0.3.356 copied a transcript of 536,870,888 bytes and refused one of 536,870,889.
const MAX_SUBAGENT_TRANSCRIPT: u64 = (512 << 20) - 24;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SubagentCopyOptions {
    #[serde(deserialize_with = "zero")]
    pub source_file: String,
    #[serde(deserialize_with = "zero")]
    pub fork_file: String,
    #[serde(deserialize_with = "zero_list")]
    pub agent_ids: Vec<String>,
}

/// What a copy of subagents asks of its caller.
pub trait SubagentCopyHost {
    /// Writes one file of the fork, whose folder is there by then. The copy goes on with the next subagent when it
    /// fails.
    fn create_file(&mut self, fs: &Fs, folder: &Path, name: &str, content: &str) -> io::Result<()>;

    fn warn(&mut self, message: String);
}

/// Copies subagents from a session to its fork: those in agent_ids, those that the fork's transcript launched, and
/// those that they launched. It reads each transcript whole, and gives each copy its source's time.
pub fn copy_subagents_for_fork(fs: &Fs, o: &SubagentCopyOptions, host: &mut dyn SubagentCopyHost) {
    let mut c = SubagentCopy {
        fs,
        o,
        host,
        from: subagent_folder(&o.source_file),
        to: subagent_folder(&o.fork_file),
        present: Vec::new(),
        strays: HashSet::new(),
        queue: VecDeque::new(),
        queued: HashSet::new(),
        trusted: HashSet::new(),
    };
    if !c.list() {
        return;
    }
    c.first();
    while let Some(next) = c.queue.pop_front() {
        c.copy(next);
    }
}

/// Go's filepath.Join, which also cleans the path.
fn subagent_folder(transcript: &str) -> PathBuf {
    let session = transcript.strip_suffix(".jsonl").unwrap_or(transcript);
    if session.is_empty() {
        return PathBuf::from("subagents");
    }
    PathBuf::from(clean(&format!("{session}/subagents")))
}

struct SubagentCopy<'a> {
    fs: &'a Fs,
    o: &'a SubagentCopyOptions,
    host: &'a mut dyn SubagentCopyHost,
    from: PathBuf,
    to: PathBuf,
    /// Newest first.
    present: Vec<String>,
    /// Subagents that a file other than their own two is named for.
    strays: HashSet<String>,
    queue: VecDeque<QueuedSubagent>,
    queued: HashSet<String>,
    /// By the JSON text of the id, as a parentAgentId may be no text.
    trusted: HashSet<String>,
}

/// A subagent to copy. A nested one was launched by another subagent of the fork.
struct QueuedSubagent {
    id: String,
    nested: bool,
}

fn agent_id(id: &str) -> bool {
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn transcript_name(id: &str) -> String {
    format!("agent-{id}.jsonl")
}

fn meta_name(id: &str) -> String {
    format!("agent-{id}.meta.json")
}

impl SubagentCopy<'_> {
    /// Finds the subagents of the source, and reports whether the copy goes on, as it does without a folder. Any file
    /// named for one stands for a subagent, and one without a transcript comes last.
    fn list(&mut self) -> bool {
        for folder in [self.from.parent().unwrap_or(&self.from), &self.from] {
            if self.fs.symlink_metadata(folder).is_ok_and(|m| !m.is_dir()) {
                return false;
            }
        }
        let entries = match read_dir(self.fs, &self.from) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                self.host.warn(format!(
                    "Couldn't list the subagents to copy: {}",
                    error_code(&e)
                ));
                return false;
            }
        };
        let mut written: HashMap<String, Option<SystemTime>> = HashMap::new();
        for path in entries {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(rest) = name.strip_prefix("agent-") else {
                continue;
            };
            let id = rest.split_once('.').map_or(rest, |(id, _)| id).to_string();
            let mut at = written.get(&id).copied().flatten();
            if name == transcript_name(&id)
                && let Ok(info) = self.fs.symlink_metadata(&path)
            {
                at = info.modified().ok();
            }
            written.insert(id.clone(), at);
            if name != transcript_name(&id) && name != meta_name(&id) {
                self.strays.insert(id);
            }
        }
        let mut present: Vec<(String, Option<SystemTime>)> = written.into_iter().collect();
        present.sort_by(|(a, a_at), (b, b_at)| {
            b_at.cmp(a_at)
                .then_with(|| transcript_name(a).cmp(&transcript_name(b)))
        });
        self.present = present.into_iter().map(|(id, _)| id).collect();
        true
    }

    fn first(&mut self) {
        let mut launched = Vec::new();
        if self.present.iter().any(|id| !self.o.agent_ids.contains(id)) {
            let (found, failed) = launched_in(self.fs, Path::new(&self.o.fork_file));
            launched = found;
            if let Some(e) = failed {
                self.host.warn(format!(
                    "Couldn't read the fork for its subagents: {}",
                    error_code(&e)
                ));
            }
        }
        for id in self.present.clone() {
            if self.o.agent_ids.contains(&id) || launched.contains(&id) {
                self.add(id, false);
            }
        }
        for id in &self.o.agent_ids {
            if agent_id(id) {
                self.add(id.clone(), false);
            }
        }
    }

    fn add(&mut self, id: String, nested: bool) {
        if self.queued.insert(id.clone()) {
            self.queue.push_back(QueuedSubagent { id, nested });
        }
    }

    fn copy(&mut self, s: QueuedSubagent) {
        let name = transcript_name(&s.id);
        let (info, content) = read_subagent_file(self.fs, &self.from.join(&name));
        let (Some(info), Some(content)) = (info, content) else {
            self.host
                .warn(format!("{name} is unreadable or over the size limit"));
            return;
        };
        let (created, failed) = self.write(&s, &info, &content);
        if let Some(e) = failed {
            self.host
                .warn(format!("Couldn't copy {name}: {}", error_code(&e)));
        }
        if !created {
            return;
        }
        for id in launched_by(&content[..]).0 {
            if self.present.contains(&id) {
                self.add(id, true);
            }
        }
    }

    /// Whether the fork's files were created, which they are even when giving them their time fails.
    fn write(
        &mut self,
        s: &QueuedSubagent,
        transcript: &Metadata,
        content: &[u8],
    ) -> (bool, Option<io::Error>) {
        if let Err(e) = make_folder(self.fs, &self.to) {
            return (false, Some(e));
        }
        let (meta_info, meta_content) =
            read_subagent_file(self.fs, &self.from.join(meta_name(&s.id)));
        let meta = self.meta(s, &meta_content.unwrap_or_default());
        if !meta.is_empty()
            && let Err(e) = self
                .host
                .create_file(self.fs, &self.to, &meta_name(&s.id), &meta)
        {
            return (false, Some(e));
        }
        let name = transcript_name(&s.id);
        if let Err(e) = self
            .host
            .create_file(self.fs, &self.to, &name, &decode_utf8(content))
        {
            return (false, Some(e));
        }
        if let Err(e) = self.keep_time(&name, transcript) {
            return (true, Some(e));
        }
        match meta_info {
            Some(info) if !meta.is_empty() => {
                (true, self.keep_time(&meta_name(&s.id), &info).err())
            }
            _ => (true, None),
        }
    }

    /// Gives a copy its source's time, as the order of a later fork's subagents follows it. Where the copy is a link,
    /// the file it points to keeps its own.
    fn keep_time(&self, name: &str, source: &Metadata) -> io::Result<()> {
        let path = CString::new(self.to.join(name).as_os_str().as_bytes())?;
        #[expect(
            clippy::disallowed_methods,
            reason = "it is the time a file gets, which other programs compare with the time of the machine"
        )]
        let accessed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let modified_nanos =
            i128::from(source.mtime()) * 1_000_000_000 + i128::from(source.mtime_nsec());
        let modified = (modified_nanos + 500_000).div_euclid(1_000_000);
        let times = [
            libc::timespec {
                tv_sec: accessed.as_secs() as libc::time_t,
                tv_nsec: (accessed.subsec_micros() * 1000).into(),
            },
            libc::timespec {
                tv_sec: modified.div_euclid(1000) as libc::time_t,
                tv_nsec: (modified.rem_euclid(1000) * 1_000_000) as _,
            },
        ];
        // SAFETY: path ends in a zero byte and times holds the two entries utimensat reads.
        let done = unsafe {
            libc::utimensat(
                libc::AT_FDCWD,
                path.as_ptr(),
                times.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            )
        };
        if done != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// The fork's .meta.json for a subagent, or "" for none. A built-in subagent that the session launched keeps its
    /// own once it has finished, and so does one that a trusted subagent copied before it launched. A trusted one is a
    /// general-purpose subagent that is itself kept. Any other is stopped, and has to ask before it uses a tool, and so
    /// is one that another file is named for.
    fn meta(&mut self, s: &QueuedSubagent, source: &[u8]) -> String {
        let f = read_fields(&json_stringify(&decode_utf8(source))).unwrap_or_default();
        let holds = |key: &str, value: &str| f.last(key).is_some_and(|v| v.get() == value);
        let stop_known = f.last("stoppedByUser").is_some();
        let parent = f.last("parentAgentId");
        let finished = holds("finished", "true");
        let built_in = holds("isBuiltIn", "true");
        let general = holds("agentType", "\"general-purpose\"") || holds("isFork", "true");
        let launcher_trusted = match parent {
            None => !s.nested,
            Some(parent) => self.trusted.contains(parent.get()),
        };
        let keeps = !self.strays.contains(&s.id)
            && launcher_trusted
            && !holds("isBuiltIn", "false")
            && (!stop_known || holds("stoppedByUser", "false"))
            && f.0.iter().all(|(key, _)| KEPT_META.contains(&key.as_str()));
        if keeps && general && (finished || parent.is_none()) {
            self.trusted.insert(quote(&s.id));
            if !finished {
                return String::new();
            }
            return general_meta(f).text();
        }
        if keeps && built_in && finished {
            return f.text();
        }
        stopped_meta(&f, finished, built_in).text()
    }
}

/// Fails with the codes of Node's recursive mkdir, since a warning names them.
fn make_folder(fs: &Fs, path: &Path) -> io::Result<()> {
    let Err(err) = mkdir_all(fs, path) else {
        return Ok(());
    };
    if !matches!(err.raw_os_error(), Some(libc::ENOTDIR | libc::EEXIST)) {
        return Err(err);
    }
    match fs.symlink_metadata(path) {
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Err(e),
        Err(_) => return Err(io::Error::from_raw_os_error(libc::ENOTDIR)),
        Ok(_) => {}
    }
    fs.metadata(path)?;
    Err(io::Error::from_raw_os_error(libc::EEXIST))
}

/// Go's os.MkdirAll.
fn mkdir_all(fs: &Fs, path: &Path) -> io::Result<()> {
    if let Ok(found) = fs.metadata(path) {
        if found.is_dir() {
            return Ok(());
        }
        return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
    }
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        mkdir_all(fs, parent)?;
    }
    match fs.create_dir(path, 0o700) {
        Err(err) if !fs.symlink_metadata(path).is_ok_and(|m| m.is_dir()) => Err(err),
        _ => Ok(()),
    }
}

/// What stands in the file's place, also when that is no file it can read.
fn read_subagent_file(fs: &Fs, path: &Path) -> (Option<Metadata>, Option<Vec<u8>>) {
    let Ok(info) = fs.symlink_metadata(path) else {
        return (None, None);
    };
    if !info.is_file() || info.len() > MAX_SUBAGENT_TRANSCRIPT {
        return (Some(info), None);
    }
    let content = fs.read(path).ok();
    (Some(info), content)
}

/// The fields a subagent's .meta.json may hold and still be kept. Of the 2,319 names in the declarations and the
/// recorded transcripts, and the fields of the recorded metas, the SDK took no other.
const KEPT_META: [&str; 17] = [
    "agentType",
    "description",
    "effort",
    "finished",
    "isBuiltIn",
    "isFork",
    "launchedWithDefaults",
    "model",
    "modelNotNamed",
    "name",
    "parentAgentId",
    "pickedEffortModel",
    "requestNonInteractive",
    "requestShape",
    "spawnDepth",
    "stoppedByUser",
    "toolUseId",
];

/// The built-in subagents that keep their type in the fork even when they are stopped.
const READ_ONLY_TYPES: [&str; 3] = ["Explore", "Plan", "web-fetch"];

fn general_meta(mut f: Fields) -> Fields {
    f.set("agentType", literal("\"general-purpose\""));
    f.0.retain(|(key, _)| key != "isFork");
    f
}

fn stopped_meta(f: &Fields, finished: bool, built_in: bool) -> Fields {
    let (yes, no) = (literal("true"), literal("false"));
    let agent_type = f.str("agentType").unwrap_or_default();
    let read_only = built_in && READ_ONLY_TYPES.contains(&agent_type.as_str());
    let holds = |key: &str| f.last(key).is_some_and(|v| v.get() == "true");
    let by_person = holds("stoppedByUser");
    let mut kept = Fields::default();
    if read_only {
        kept.set("agentType", literal(&quote(&agent_type)));
        kept.set("isBuiltIn", yes.clone());
    }
    if finished {
        kept.set("finished", yes.clone());
    }
    kept.set("requireCanUseTool", yes.clone());
    if read_only && finished && !by_person {
        kept.set("stoppedByUser", no);
    } else if !read_only && finished && (!by_person || holds("stoppedForCopy")) {
        kept.set("stoppedByUser", yes.clone());
        kept.set("stoppedForCopy", yes);
    } else {
        kept.set("stoppedByUser", yes);
    }
    for key in ["toolUseId", "parentAgentId"] {
        if let Some(value) = f.last(key) {
            kept.set(key, value.clone());
        }
    }
    kept
}

fn launched_in(fs: &Fs, path: &Path) -> (Vec<String>, Option<io::Error>) {
    let mut how = OpenOptions::new();
    how.read(true).custom_flags(libc::O_NOFOLLOW);
    match fs.open(&how, path) {
        Ok(file) => launched_by(file),
        Err(e) => (Vec::new(), Some(e)),
    }
}

/// The subagents that a transcript's tool results name. An id with half a surrogate pair names none, since no file
/// name holds one.
fn launched_by(transcript: impl Read) -> (Vec<String>, Option<io::Error>) {
    let mut ids = Vec::new();
    let mut lines = BufReader::new(transcript);
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = lines.read_until(b'\n', &mut line);
        if line.windows(7).any(|w| w == b"agentId")
            && let Some(id) = launched_on(&line)
        {
            ids.push(id);
        }
        match read {
            Err(e) => return (ids, Some(e)),
            Ok(0) => return (ids, None),
            Ok(_) if line.last() != Some(&b'\n') => return (ids, None),
            Ok(_) => {}
        }
    }
}

fn launched_on(line: &[u8]) -> Option<String> {
    let f = read_fields(&decode_utf8(line))?;
    let launch = read_fields(f.last("toolUseResult")?.get())?;
    let raw = launch.last("agentId")?;
    let id = launch.str("agentId")?;
    (json_stringify(raw.get()) == json_stringify(&marshal(&id))).then_some(id)
}

/// The name Node gives an operating system error; the SDK writes undefined for an error without one.
fn error_code(err: &io::Error) -> &'static str {
    let Some(errno) = err.raw_os_error() else {
        return "undefined";
    };
    match errno {
        libc::EPERM => "EPERM",
        libc::ENOENT => "ENOENT",
        libc::EINTR => "EINTR",
        libc::EIO => "EIO",
        libc::ENXIO => "ENXIO",
        libc::EBADF => "EBADF",
        libc::EAGAIN => "EAGAIN",
        libc::ENOMEM => "ENOMEM",
        libc::EACCES => "EACCES",
        libc::EBUSY => "EBUSY",
        libc::EEXIST => "EEXIST",
        libc::EXDEV => "EXDEV",
        libc::ENODEV => "ENODEV",
        libc::ENOTDIR => "ENOTDIR",
        libc::EISDIR => "EISDIR",
        libc::EINVAL => "EINVAL",
        libc::ENFILE => "ENFILE",
        libc::EMFILE => "EMFILE",
        libc::ETXTBSY => "ETXTBSY",
        libc::EFBIG => "EFBIG",
        libc::ENOSPC => "ENOSPC",
        libc::EROFS => "EROFS",
        libc::EMLINK => "EMLINK",
        libc::ENAMETOOLONG => "ENAMETOOLONG",
        libc::ENOTEMPTY => "ENOTEMPTY",
        libc::ELOOP => "ELOOP",
        libc::ENOTSUP => "ENOTSUP",
        libc::ENOTCONN => "ENOTCONN",
        libc::ETIMEDOUT => "ETIMEDOUT",
        libc::EDQUOT => "EDQUOT",
        libc::ESTALE => "ESTALE",
        _ => "undefined",
    }
}
