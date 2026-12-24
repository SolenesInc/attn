use std::time::{Duration, SystemTime};

use attn_rt::files::Fs;
use attn_rt::gojson;
use attn_rt::golang::{self, duration_string, filepath, round, tolerant_text};
use serde::Serialize;

use crate::disk;

/// Tells who finds no daemon that it is only restarting.
pub fn restart_marker_path(data_dir: &str) -> String {
    filepath::join(&[data_dir, "update-restarting"])
}

pub fn write_restart_marker(fs: &Fs, data_dir: &str, reason: &str) -> Result<(), String> {
    disk::write(fs, &restart_marker_path(data_dir), reason.as_bytes(), 0o600)
}

/// Why the daemon is away, or nothing when it is not restarting.
pub fn restart_marker_text(fs: &Fs, data_dir: &str, now: SystemTime) -> Option<String> {
    let path = restart_marker_path(data_dir);
    let reason = fs.read(&path).ok()?;
    let began = fs.metadata(&path).ok()?.modified().ok()?;
    let second = Duration::from_secs(1);
    let ago = match now.duration_since(began) {
        Ok(ago) => duration_string(round(ago, second)),
        Err(ahead) => match round(ahead.duration(), second) {
            Duration::ZERO => "0s".into(),
            ahead => format!("-{}", duration_string(ahead)),
        },
    };
    let reason = tolerant_text(&reason);
    let reason = reason.trim();
    Some(format!(
        "{reason} (restart began {ago} ago); try again in a moment"
    ))
}

gojson::from_json! {
    /// What the helper of an update left behind for the daemon that starts after it.
    #[derive(Clone, PartialEq, Serialize)]
    pub struct Failure {
        pub run: String,
        pub cause: String,
    }
}
gojson::to_json!(Failure);

fn failure_path(data_dir: &str) -> String {
    filepath::join(&[data_dir, "update-failure.json"])
}

pub fn write_failure(fs: &Fs, data_dir: &str, failure: &Failure) -> Result<(), String> {
    let data = golang::json(failure).map_err(|err| err.to_string())?;
    disk::write(fs, &failure_path(data_dir), data.as_bytes(), 0o600)
}

/// Why that run failed. What is there is removed, also when it is of another run.
pub fn take_failure(fs: &Fs, data_dir: &str, run: &str) -> Option<String> {
    let path = failure_path(data_dir);
    let data = fs.read(&path).ok()?;
    let _ = fs.remove_file(&path);
    let failure: Failure = gojson::parse(&data).ok()?;
    (failure.run == run).then_some(failure.cause)
}
