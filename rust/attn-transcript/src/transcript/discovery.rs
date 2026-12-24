use std::convert::Infallible;
use std::fs::FileType;

use attn_foundation::toolhome;
use attn_rt::files::Fs;
use attn_rt::golang::filepath::{Walk, base, join, walk_dir};

use super::lines::{first_line, open};
use crate::gojson::{self, from_json};

from_json! {
    struct SessionMeta {
        #[serde(rename = "type")]
        kind: String,
        payload: MetaPayload,
    }

    struct MetaPayload {
        id: String,
    }
}

/// Empty when there is none.
pub fn find_codex_transcript_for_resume(fs: &Fs, codex_home: &str, resume_id: &str) -> String {
    let found = find_codex_transcript_in(fs, codex_home, "sessions", resume_id);
    if !found.is_empty() {
        return found;
    }
    find_archived_codex_transcript(fs, codex_home, resume_id)
}

pub fn find_archived_codex_transcript(fs: &Fs, codex_home: &str, resume_id: &str) -> String {
    find_codex_transcript_in(fs, codex_home, "archived_sessions", resume_id)
}

fn find_codex_transcript_in(fs: &Fs, codex_home: &str, folder: &str, resume_id: &str) -> String {
    let resume_id = resume_id.trim();
    let mut found = String::new();
    if resume_id.is_empty() || codex_home.is_empty() {
        return found;
    }
    let ending = format!("{resume_id}.jsonl");
    let mut visit = |path: &str, kind: Result<FileType, _>| {
        let named = matches!(kind, Ok(kind) if !kind.is_dir()) && base(path).ends_with(&ending);
        if named && opens_conversation(fs, path, resume_id) {
            found = path.to_string();
            return Ok(Walk::Stop);
        }
        Ok::<_, Infallible>(Walk::On)
    };
    let Ok(()) = walk_dir(fs, &join(&[codex_home, folder]), &mut visit);
    found
}

fn opens_conversation(fs: &Fs, path: &str, id: &str) -> bool {
    let line = open(fs, path).ok().and_then(|file| first_line(&file).ok());
    let meta = line.and_then(|line| gojson::read::<SessionMeta>(&line));
    meta.is_some_and(|meta| meta.kind == "session_meta" && meta.payload.id.trim() == id)
}

/// Empty when there is none.
pub fn find_claude_transcript(fs: &Fs, session_id: &str) -> String {
    if session_id.trim().is_empty() {
        return String::new();
    }
    let Ok(home) = toolhome::dir() else {
        return String::new();
    };
    let projects = join(&[&home, ".claude", "projects"]);
    let mut found = String::new();
    let mut visit = |path: &str, kind: Result<FileType, _>| {
        if path == projects || !matches!(kind, Ok(kind) if kind.is_dir()) {
            return Ok::<_, Infallible>(Walk::On);
        }
        let transcript = join(&[path, &format!("{session_id}.jsonl")]);
        if fs.metadata(&transcript).is_err() {
            return Ok(Walk::PastDir);
        }
        found = transcript;
        Ok(Walk::Stop)
    };
    let Ok(()) = walk_dir(fs, &projects, &mut visit);
    found
}
