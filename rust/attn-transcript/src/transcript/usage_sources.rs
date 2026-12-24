use std::collections::{BTreeMap, BTreeSet};
use std::fs::Metadata;
use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::filepath::{Walk, base, clean, dir, ext, join, rel, walk_dir};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{parse_rfc3339, zero_time};

use super::lines::{first_line, open, trim};
use crate::gojson::{self, Raw, from_json};
use crate::sessioncost::PURPOSE_GUARDIAN;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UsageSource {
    pub id: String,
    pub path: String,
    pub root: bool,
    pub purpose: String,
}

pub trait UsageSourceResolver: Send {
    /// The transcript of the conversation, then those of the agents below it.
    fn discover(&mut self, fs: &Fs) -> Result<Vec<UsageSource>, PathError>;
}

fn stat(fs: &Fs, path: &str) -> Result<Metadata, PathError> {
    fs.metadata(path)
        .map_err(|err| PathError::new("stat", path, err))
}

/// None for what is not there.
fn unless_missing<T>(found: Result<T, PathError>) -> Result<Option<T>, PathError> {
    match found {
        Err(err) if err.err.kind() == ErrorKind::NotFound => Ok(None),
        found => found.map(Some),
    }
}

/// The transcripts right below a folder.
fn transcripts_in(fs: &Fs, folder: &str) -> Result<Vec<String>, PathError> {
    let entries = fs
        .read_dir(folder)
        .map_err(|err| PathError::new("open", folder, err));
    let entries = unless_missing(entries)?.unwrap_or_default().into_iter();
    let files = entries.filter(|entry| !entry.file_type().is_ok_and(|kind| kind.is_dir()));
    let names = files.map(|entry| entry.file_name().to_string_lossy().into_owned());
    let transcripts = names.filter(|name| ext(name) == ".jsonl");
    Ok(transcripts.map(|name| join(&[folder, &name])).collect())
}

pub struct ClaudeUsageSourceResolver {
    root_path: String,
}

impl ClaudeUsageSourceResolver {
    pub fn new(root_path: &str) -> ClaudeUsageSourceResolver {
        ClaudeUsageSourceResolver {
            root_path: clean(root_path),
        }
    }
}

impl UsageSourceResolver for ClaudeUsageSourceResolver {
    fn discover(&mut self, fs: &Fs) -> Result<Vec<UsageSource>, PathError> {
        let mut sources = vec![UsageSource {
            id: self.root_path.clone(),
            path: self.root_path.clone(),
            root: true,
            purpose: String::new(),
        }];
        let Some(folder) = self.root_path.strip_suffix(".jsonl") else {
            return Ok(sources);
        };
        for path in transcripts_in(fs, &join(&[folder, "subagents"]))? {
            let info = fs.symlink_metadata(&path);
            if info.is_ok_and(|info| info.is_file()) {
                sources.push(UsageSource {
                    id: path.clone(),
                    path,
                    ..UsageSource::default()
                });
            }
        }
        Ok(sources)
    }
}

/// Where a rollout is now: Codex moves the file when the conversation is archived.
pub fn resolve_codex_rollout_path(fs: &Fs, path: &str) -> String {
    let path = codex_usage_source_identity(&clean(path));
    let missing = matches!(unless_missing(stat(fs, &path)), Ok(None));
    match codex_sessions_root(&path) {
        Some(sessions) if missing => join(&[&dir(&sessions), "archived_sessions", base(&path)]),
        _ => path,
    }
}

#[derive(Clone, Debug, Default)]
struct Candidate {
    size: u64,
    complete: bool,
    id: String,
    parent_id: String,
    purpose: &'static str,
}

impl Candidate {
    fn belongs_below_another(&self) -> bool {
        self.complete && !self.id.is_empty() && !self.parent_id.is_empty()
    }
}

/// What tells that a folder changed: the folder itself, when it was written, and its size.
type FolderState = (u64, u64, i64, i64, u64);

#[derive(Default)]
struct Archive {
    folder: Option<FolderState>,
    kept: BTreeMap<String, Candidate>,
    lineage: BTreeSet<String>,
}

pub struct CodexUsageSourceResolver {
    root_path: String,
    cache: BTreeMap<String, Candidate>,
    archive: Option<Archive>,
}

impl CodexUsageSourceResolver {
    pub fn new(root_path: &str) -> CodexUsageSourceResolver {
        CodexUsageSourceResolver {
            root_path: codex_usage_source_identity(&clean(root_path)),
            cache: BTreeMap::new(),
            archive: None,
        }
    }

    fn candidate(&mut self, fs: &Fs, path: &str) -> Result<Candidate, PathError> {
        let size = stat(fs, path)?.len();
        if let Some(known) = self.cache.get(path)
            && (known.complete || known.size == size)
        {
            return Ok(known.clone());
        }
        let candidate = read_candidate(fs, path, size)?;
        self.cache.insert(path.into(), candidate.clone());
        Ok(candidate)
    }
}

impl UsageSourceResolver for CodexUsageSourceResolver {
    fn discover(&mut self, fs: &Fs) -> Result<Vec<UsageSource>, PathError> {
        let root_path = resolve_codex_rollout_path(fs, &self.root_path);
        let root_meta = self.candidate(fs, &root_path)?;
        let root = UsageSource {
            id: self.root_path.clone(),
            path: root_path.clone(),
            root: true,
            purpose: String::new(),
        };
        let sessions = match codex_sessions_root(&self.root_path) {
            Some(sessions) if root_meta.complete && !root_meta.id.is_empty() => sessions,
            _ => return Ok(vec![root]),
        };

        let start_dir = rel(&sessions, &dir(&self.root_path)).unwrap_or_default();
        let started = date(&start_dir.replace('/', "-")).filter(|_| !start_dir.contains('-'));
        let start_dir = started.map_or("", |_| start_dir.as_str());
        let started = started.unwrap_or_else(zero_time);

        let mut candidates = BTreeMap::new();
        for path in rollouts_since(fs, &sessions, start_dir) {
            if path == root_path {
                continue;
            }
            if let Ok(candidate) = self.candidate(fs, &path)
                && candidate.belongs_below_another()
            {
                candidates.insert(path, candidate);
            }
        }

        let archive_dir = join(&[&dir(&sessions), "archived_sessions"]);
        let folder = unless_missing(stat(fs, &archive_dir))?;
        let folder = folder.map(|info| {
            let changed = (info.mtime(), info.mtime_nsec());
            (info.dev(), info.ino(), changed.0, changed.1, info.len())
        });
        let mut archive = self.archive.take();
        if let Some(archive) = &mut archive {
            let mut refresh = archive.folder != folder;
            let mut with_archived = candidates.clone();
            for (path, candidate) in &archive.kept {
                let mut candidate = candidate.clone();
                if !candidate.complete
                    && let Ok(next) = self.candidate(fs, path)
                {
                    refresh |= next.complete;
                    candidate = next;
                }
                with_archived.insert(path.clone(), candidate);
            }
            let (sources, lineage) = codex_usage_lineage(&root_meta.id, &root, &with_archived);
            refresh |= !lineage.is_subset(&archive.lineage);
            if !refresh {
                self.archive = Some(std::mem::take(archive));
                return Ok(sources);
            }
        }

        let read = read_archive(fs, &archive_dir, &root_path, started);
        let archived = match read {
            Ok(archived) => archived,
            Err(err) => {
                self.archive = archive;
                return Err(err);
            }
        };
        candidates.extend(archived.clone());
        let (sources, lineage) = codex_usage_lineage(&root_meta.id, &root, &candidates);
        let belongs = |path: &str| sources.iter().any(|source| source.path == path);
        let mut kept = archived;
        kept.retain(|path, candidate| belongs(path) || !candidate.complete);
        self.cache
            .retain(|path, _| dir(path) != archive_dir || *path == root_path);
        self.cache.extend(kept.clone());
        self.archive = Some(Archive {
            folder,
            kept,
            lineage,
        });
        Ok(sources)
    }
}

fn read_archive(
    fs: &Fs,
    folder: &str,
    root_path: &str,
    started: SystemTime,
) -> Result<BTreeMap<String, Candidate>, PathError> {
    let mut archived = BTreeMap::new();
    for path in transcripts_in(fs, folder)? {
        let before = codex_rollout_date(&path).is_some_and(|date| date < started);
        if before || path == root_path {
            continue;
        }
        let candidate = stat(fs, &path).and_then(|info| read_candidate(fs, &path, info.len()));
        if let Some(candidate) = unless_missing(candidate)? {
            archived.insert(path, candidate);
        }
    }
    Ok(archived)
}

/// The rollouts in the folders of this day and later. Every one when no day is given.
fn rollouts_since(fs: &Fs, sessions: &str, start_dir: &str) -> Vec<String> {
    let mut paths = Vec::new();
    let mut visit = |path: &str, kind: Result<std::fs::FileType, _>| {
        match kind {
            Ok(kind) if kind.is_dir() => {
                let folder = rel(sessions, path).unwrap_or_default();
                let holds_start = start_dir.starts_with(&format!("{folder}/"));
                if folder != "." && folder[..] < *start_dir && !holds_start {
                    return Ok(Walk::PastDir);
                }
            }
            Ok(_) if ext(path) == ".jsonl" => paths.push(path.to_string()),
            _ => {}
        }
        Ok::<_, std::convert::Infallible>(Walk::On)
    };
    let Ok(()) = walk_dir(fs, sessions, &mut visit);
    paths
}

/// The root, then each agent after the one that started it, and the ids of all of them.
fn codex_usage_lineage(
    root_id: &str,
    root: &UsageSource,
    candidates: &BTreeMap<String, Candidate>,
) -> (Vec<UsageSource>, BTreeSet<String>) {
    let mut lineage = BTreeSet::from([root_id.to_string()]);
    let mut sources = vec![root.clone()];
    let mut remaining: Vec<_> = candidates
        .iter()
        .filter(|(_, candidate)| candidate.belongs_below_another())
        .collect();
    loop {
        let before = remaining.len();
        remaining.retain(|(path, candidate)| {
            if !lineage.contains(&candidate.parent_id) {
                return true;
            }
            lineage.insert(candidate.id.clone());
            sources.push(UsageSource {
                id: candidate.id.clone(),
                path: path.to_string(),
                root: false,
                purpose: candidate.purpose.into(),
            });
            false
        });
        if remaining.len() == before {
            return (sources, lineage);
        }
    }
}

from_json! {
    struct SessionMeta {
        #[serde(rename = "type")]
        kind: String,
        payload: MetaPayload,
    }

    struct MetaPayload {
        id: String,
        parent_thread_id: String,
        |
        source,
    }

    struct SpawnSource {
        subagent: SpawnedAgent,
    }

    struct SpawnedAgent {
        thread_spawn: ThreadSpawn,
    }

    struct ThreadSpawn {
        parent_thread_id: String,
    }

    struct OtherSource {
        subagent: OtherAgent,
    }

    struct OtherAgent {
        other: String,
    }
}

fn read_candidate(fs: &Fs, path: &str, size: u64) -> Result<Candidate, PathError> {
    let line = first_line(&open(fs, path)?).map_err(|err| PathError::new("read", path, err))?;
    let mut candidate = Candidate {
        size,
        complete: line.ends_with(b"\n"),
        ..Candidate::default()
    };
    if !candidate.complete {
        return Ok(candidate);
    }
    let meta: SessionMeta = gojson::read(trim(&line)).unwrap_or_default();
    if meta.kind != "session_meta" {
        return Ok(candidate);
    }
    candidate.id = meta.payload.id.trim().into();
    candidate.parent_id = codex_thread_spawn_parent(&meta.payload.source);
    if candidate.parent_id.is_empty() && is_codex_guardian(&meta.payload.source) {
        candidate.parent_id = meta.payload.parent_thread_id.trim().into();
        candidate.purpose = PURPOSE_GUARDIAN;
    }
    Ok(candidate)
}

fn codex_thread_spawn_parent(source: &Raw) -> String {
    let source: SpawnSource = source.read().unwrap_or_default();
    source.subagent.thread_spawn.parent_thread_id.trim().into()
}

fn is_codex_guardian(source: &Raw) -> bool {
    let source: OtherSource = source.read().unwrap_or_default();
    source.subagent.other == "guardian"
}

/// The sessions folder of the Codex home that holds this rollout, archived or not.
fn codex_sessions_root(path: &str) -> Option<String> {
    let mut folder = dir(path);
    loop {
        let above = dir(&folder);
        if above == folder {
            return None;
        }
        match base(&folder) {
            "sessions" => return Some(folder),
            "archived_sessions" => return Some(join(&[&above, "sessions"])),
            _ => folder = above,
        }
    }
}

/// The path a rollout was written at, which stays its name once it is archived.
fn codex_usage_source_identity(path: &str) -> String {
    let folder = dir(path);
    if base(&folder) != "archived_sessions" || codex_rollout_date(path).is_none() {
        return path.into();
    }
    let day = rollout_stamp(path).replace('-', "/");
    join(&[&dir(&folder), "sessions", &day, base(path)])
}

fn rollout_stamp(path: &str) -> &str {
    let name = base(path);
    let name = name.strip_prefix("rollout-").unwrap_or(name);
    name.split_once('T').map_or(name, |(stamp, _)| stamp)
}

fn codex_rollout_date(path: &str) -> Option<SystemTime> {
    date(rollout_stamp(path))
}

/// Go's time.DateOnly.
fn date(text: &str) -> Option<SystemTime> {
    parse_rfc3339(&format!("{text}T00:00:00Z"))
}
