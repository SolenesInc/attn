use std::fmt::{Display, Formatter};
use std::io::ErrorKind;

use attn_network::enrollment;
use attn_protocol::HomePath;
use attn_rt::clock;
use attn_rt::files::Fs;
use attn_rt::gojson::{from_json, is_default, parse, to_json};
use attn_rt::golang::filepath::join;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{json_indent, rfc3339_nano};
use serde::{Deserialize, Serialize};

use super::{DIR_NAME, dir};
use crate::disk;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    From,
    To,
    /// Of a version that this one does not know.
    #[serde(untagged)]
    Other(String),
}

impl Default for Side {
    fn default() -> Side {
        Side::Other(String::new())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Step {
    Staged,
    Committed,
    Applied,
    RolledBack,
    Aborted,
    /// The old home's step from asking the target to commit until it commits itself.
    Committing,
    /// Asks this machine to roll the move back at its next start.
    RollingBack,
    /// The old home's step once it has bridged to the new home: the new home has taken over, and the way back is another
    /// move.
    Done,
    /// Of a version that this one does not know.
    #[serde(untagged)]
    Other(String),
}

impl Default for Step {
    fn default() -> Step {
        Step::Other(String::new())
    }
}

impl Display for Step {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        to.write_str(match self {
            Step::Staged => "staged",
            Step::Committed => "committed",
            Step::Applied => "applied",
            Step::RolledBack => "rolled-back",
            Step::Aborted => "aborted",
            Step::Committing => "committing",
            Step::RollingBack => "rolling-back",
            Step::Done => "done",
            Step::Other(step) => step,
        })
    }
}

from_json! {
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub daemon_id: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct File {
    pub path: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha256: String,
    pub size: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub mode: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub link: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Remap {
    pub from: String,
    pub to: String,
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct StoppedRun {
    pub automation: String,
    pub definition_id: i64,
    pub run_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    pub profile_id: String,
    /// It ran a command, which attn ended.
    #[serde(skip_serializing_if = "is_default")]
    pub ran_command: bool,
}

#[derive(Clone, Serialize)]
pub struct Record {
    pub id: String,
    pub side: Side,
    pub home_id: String,
    pub from: Machine,
    pub to: Machine,
    pub step: Step,
    pub enrollment: enrollment::Record,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub roots: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<File>,
    /// The roots that this machine had of its own, or none until the move has looked.
    pub displaced: Option<Vec<String>>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub disabled_plugins: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub displaced_disabled_plugins: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notebook: Vec<Remap>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<HomePath>,
    #[serde(skip_serializing_if = "is_default")]
    pub target_returned: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stopped_runs: Vec<StoppedRun>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub closed_chiefs: Vec<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub settled: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub started_at: String,
    pub updated_at: String,
}
}
to_json!(Machine, File, Remap, StoppedRun, Record);

fn record_path(data_root: &str, id: &str) -> String {
    join(&[&dir(data_root, id), "move.json"])
}

/// Writes the record with the time of now. The record in hand keeps the times it has.
pub fn write(fs: &Fs, data_root: &str, record: &Record) -> Result<(), String> {
    let now = rfc3339_nano(clock::process().wall());
    let mut stamped = record.clone();
    if stamped.started_at.is_empty() {
        stamped.started_at.clone_from(&now);
    }
    stamped.updated_at = now;
    let written = json_indent(&stamped).map_err(|err| err.to_string())? + "\n";
    let path = record_path(data_root, &record.id);
    let unfinished = format!("{path}.tmp.{}", std::process::id());
    let written = disk::create_dir_all(fs, &dir(data_root, &record.id))
        .and_then(|()| disk::write(fs, &unfinished, written))
        .and_then(|()| disk::rename(fs, &unfinished, &path));
    written.map_err(|err| err.to_string())
}

enum ReadError {
    File(PathError),
    Unreadable(String),
}

impl ReadError {
    fn is_missing(&self) -> bool {
        matches!(self, ReadError::File(err) if err.err.kind() == ErrorKind::NotFound)
    }
}

impl From<ReadError> for String {
    fn from(err: ReadError) -> String {
        match err {
            ReadError::File(err) => err.to_string(),
            ReadError::Unreadable(why) => why,
        }
    }
}

fn read_record(fs: &Fs, data_root: &str, id: &str) -> Result<Record, ReadError> {
    let written = disk::read(fs, &record_path(data_root, id)).map_err(ReadError::File)?;
    parse::<Option<Record>>(&written)
        .map(Option::unwrap_or_default)
        .map_err(|err| ReadError::Unreadable(format!("read move {id}: {err}")))
}

pub fn read(fs: &Fs, data_root: &str, id: &str) -> Result<Record, String> {
    Ok(read_record(fs, data_root, id)?)
}

/// The move that this machine began last.
pub fn latest(fs: &Fs, data_root: &str) -> Result<Option<Record>, String> {
    let moves = join(&[data_root, DIR_NAME]);
    let entries = match fs.read_dir(&moves) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(PathError::new("open", &moves, err).to_string()),
        Ok(entries) => entries,
    };
    let mut latest: Option<Record> = None;
    for entry in entries {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let record = match read_record(fs, data_root, &entry.file_name().to_string_lossy()) {
            Err(err) if err.is_missing() => continue,
            read => read?,
        };
        let began = |record: &Record| (record.started_at.clone(), record.id.clone());
        if latest
            .as_ref()
            .is_none_or(|latest| began(&record) > began(latest))
        {
            latest = Some(record);
        }
    }
    Ok(latest)
}

/// Forgets a move that nothing of this machine has followed yet.
pub fn abort(fs: &Fs, data_root: &str, id: &str) -> Result<(), String> {
    let record = match read_record(fs, data_root, id) {
        Err(err) if err.is_missing() => return Ok(()),
        read => read?,
    };
    if !matches!(record.step, Step::Staged | Step::Committing | Step::Aborted) {
        let step = record.step;
        return Err(format!(
            "move {id} is {step}; only a staged or committing move aborts"
        ));
    }
    attn_git::disk::remove_all(fs, dir(data_root, id)).map_err(|err| err.to_string())
}
