use std::io::{ErrorKind, Write};

use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{self, filepath};
use serde::{Deserialize, Serialize};

const STOP_NOTE_FILE: &str = "daemon-stop.json";

/// Why a daemon is about to be stopped, for the next one to read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StopNote {
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub pid: i64,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub reason: String,
}

fn stop_note_path(pid_path: &str) -> String {
    filepath::join(&[&filepath::dir(pid_path), STOP_NOTE_FILE])
}

pub fn write_stop_note(fs: &Fs, pid_path: &str, pid: i32, reason: &str) -> Result<(), String> {
    let note = StopNote {
        pid: pid.into(),
        reason: reason.into(),
    };
    let encoded = golang::json(&note).map_err(|err| format!("encode stop note: {err}"))?;
    write_file_atomically(fs, &stop_note_path(pid_path), encoded.as_bytes())
}

pub fn read_stop_note(fs: &Fs, pid_path: &str) -> Result<Option<StopNote>, String> {
    let path = stop_note_path(pid_path);
    let raw = match fs.read(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            let err = PathError::new("open", &path, err);
            return Err(format!("read stop note: {err}"));
        }
    };
    serde_json::from_str(&golang::tolerant_json(&raw))
        .map(Some)
        .map_err(|err| format!("read stop note {path}: {err}"))
}

pub fn remove_stop_note(fs: &Fs, pid_path: &str) -> Result<(), String> {
    let path = stop_note_path(pid_path);
    match fs.remove_file(&path) {
        Err(err) if err.kind() != ErrorKind::NotFound => {
            let err = PathError::new("remove", &path, err);
            Err(format!("remove stop note: {err}"))
        }
        _ => Ok(()),
    }
}

/// A reader sees the old file or the new one, never half of one.
pub fn write_file_atomically(fs: &Fs, path: &str, data: &[u8]) -> Result<(), String> {
    let prefix = format!("{}.", filepath::base(path));
    let created = fs.create_temp(filepath::dir(path), &prefix);
    let (mut file, draft) = created.map_err(|err| {
        let err = PathError::new("open", &format!("{path}.*"), err);
        format!("write {path}: {err}")
    })?;
    let written = file.write_all(data);
    drop(file);
    let at = draft.display();
    let moved = match written {
        Err(err) => Err(format!("write {at}: {}", os_error(&err))),
        Ok(()) => fs
            .rename(&draft, path)
            .map_err(|err| format!("rename {at} {path}: {}", os_error(&err))),
    };
    if moved.is_err() {
        let _ = fs.remove_file(&draft);
    }
    moved.map_err(|err| format!("write {path}: {err}"))
}
