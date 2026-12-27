//! What earlier waits on a pull request have reported, one file for each pull request.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Read, Write};
use std::time::{Duration, SystemTime};

use attn_git::prreadiness;
use attn_git::prreadiness::go_time;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::filepath::Walk;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::{files, gojson, golang};
use serde::{Deserialize, Serialize};

const MAX_AGE: Duration = Duration::from_hours(30 * 24);

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursor {
    pub mode: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reviewer: String,
    pub readiness: prreadiness::Cursor,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub outage_active: bool,
    #[serde(with = "go_time")]
    pub updated_at: Option<SystemTime>,
}

/// The cursor of a pull request that no wait has looked at yet is the empty one.
pub fn load(fs: &Fs, path: &str) -> Result<Cursor, String> {
    let mut file = match fs.open(OpenOptions::new().read(true), path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Cursor::default()),
        Err(err) => return Err(PathError::new("open", path, err).to_string()),
    };
    let mut written = Vec::new();
    file.read_to_end(&mut written)
        .map_err(|err| PathError::new("read", path, err).to_string())?;
    gojson::parse(&written).map_err(|err| {
        let why = attn_schema::json_syntax_error(&written).unwrap_or_else(|| err.to_string());
        format!("parse cursor {path}: {why}")
    })
}

/// Also removes the cursors below `dir` that no wait has written for 30 days.
pub fn save(
    fs: &Fs,
    dir: &str,
    path: &str,
    cursor: &Cursor,
    now: SystemTime,
) -> Result<(), String> {
    let cursor = Cursor {
        updated_at: Some(now),
        ..cursor.clone()
    };
    let folder = filepath::dir(path);
    filepath::mkdir_all(fs, &folder, 0o755).map_err(|err| err.to_string())?;
    let text = golang::json_indent(&cursor).map_err(|err| err.to_string())? + "\n";
    let (mut file, draft) = fs.create_temp(&folder, ".cursor-").map_err(|err| {
        let draft = filepath::join(&[&folder, ".cursor-*"]);
        PathError::new("open", &draft, err).to_string()
    })?;
    let draft = draft.to_string_lossy();
    let failed = |op, err| PathError::new(op, &draft, err).to_string();
    let written = file.write_all(text.as_bytes());
    let closed = files::close(file);
    let saved = written
        .map_err(|err| failed("write", err))
        .and_then(|()| closed.map_err(|err| failed("close", err)))
        .and_then(|()| {
            fs.rename(&*draft, path)
                .map_err(|err| format!("rename {draft} {path}: {}", os_error(&err)))
        });
    if saved.is_err() {
        let _ = fs.remove_file(&*draft);
        return saved;
    }
    prune(fs, dir, now);
    Ok(())
}

fn prune(fs: &Fs, dir: &str, now: SystemTime) {
    let Some(cutoff) = now.checked_sub(MAX_AGE) else {
        return;
    };
    let _ = filepath::walk_dir(fs, dir, &mut |path, kind| {
        if kind.is_ok_and(|kind| !kind.is_dir()) && path.ends_with(".json") {
            let changed = fs.symlink_metadata(path).and_then(|info| info.modified());
            if changed.is_ok_and(|changed| changed < cutoff) {
                let _ = fs.remove_file(path);
            }
        }
        Ok::<_, ()>(Walk::On)
    });
}
