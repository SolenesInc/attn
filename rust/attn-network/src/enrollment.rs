//! Which home this machine's daemon belongs to, kept in two files of its data folder.

use std::fmt::{Display, Formatter};
use std::fs::{File, OpenOptions};
use std::io::ErrorKind;
use std::os::unix::fs::OpenOptionsExt;
use std::time::UNIX_EPOCH;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{self, quote};
use attn_rt::{clock, random};
use serde::{Deserialize, Serialize};

use crate::disk;

use crate::json::{self, record};

pub const DAEMON_ID_FILE_NAME: &str = "daemon-id";
pub const RECORD_FILE_NAME: &str = "enrollment.json";

pub const ROLE_HOME: &str = "home";
pub const ROLE_OUTPOST: &str = "outpost";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    NoRecord,
    NoDaemonId,
    Failed(String),
}

impl Display for Error {
    fn fmt(&self, to: &mut Formatter<'_>) -> std::fmt::Result {
        to.write_str(match self {
            Error::NoRecord => "no enrollment record",
            Error::NoDaemonId => "no daemon id",
            Error::Failed(why) => why,
        })
    }
}

impl std::error::Error for Error {}

fn failed(why: impl Into<String>) -> Error {
    Error::Failed(why.into())
}

record! {
    Record {
        role: String = "role" skip_serializing_if,
        home_id: String = "home_id" skip_serializing_if,
        home_name: String = "home_name" skip_serializing_if,
        home_daemon_id: String = "home_daemon_id",
        machine_id: String = "machine_id" skip_serializing_if,
        home_machine_id: String = "home_machine_id" skip_serializing_if,
        dial: String = "dial" skip_serializing_if,
        own_home_id: String = "own_home_id" skip_serializing_if,
        recorded_at: String = "recorded_at" skip_serializing_if,
    }

    /// A status as a daemon sent it, which may be of a version that did not name the role.
    SentStatus {
        daemon_id: String = "daemon_id",
        role: String = "role",
        home_id: String = "home_id" skip_serializing_if,
        home_name: String = "home_name" skip_serializing_if,
        home_daemon_id: String = "home_daemon_id" skip_serializing_if,
        machine_id: String = "machine_id" skip_serializing_if,
        home_machine_id: String = "home_machine_id" skip_serializing_if,
        dial: String = "dial" skip_serializing_if,
    }

    Outcome {
        status: String = "status",
        daemon_id: String = "daemon_id",
        home_id: String = "home_id",
        previous_home: String = "previous_home_id" skip_serializing_if,
        message: String = "message",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "SentStatus", into = "SentStatus")]
pub struct Status {
    pub daemon_id: String,
    pub role: String,
    pub home_id: String,
    pub home_name: String,
    pub home_daemon_id: String,
    pub machine_id: String,
    pub home_machine_id: String,
    pub dial: String,
}

impl From<SentStatus> for Status {
    fn from(sent: SentStatus) -> Status {
        let mut status = Status {
            daemon_id: sent.daemon_id,
            role: sent.role,
            home_id: sent.home_id,
            home_name: sent.home_name,
            home_daemon_id: sent.home_daemon_id,
            machine_id: sent.machine_id,
            home_machine_id: sent.home_machine_id,
            dial: sent.dial,
        };
        if status.role.is_empty() && !status.home_daemon_id.is_empty() {
            status.role = ROLE_OUTPOST.into();
            if status.home_daemon_id == status.daemon_id {
                status.role = ROLE_HOME.into();
                status.home_daemon_id.clear();
            }
        } else if !status.home_id.is_empty() {
            status.home_daemon_id.clear();
        }
        status
    }
}

impl From<Status> for SentStatus {
    fn from(status: Status) -> SentStatus {
        SentStatus {
            daemon_id: status.daemon_id,
            role: status.role,
            home_id: status.home_id,
            home_name: status.home_name,
            home_daemon_id: status.home_daemon_id,
            machine_id: status.machine_id,
            home_machine_id: status.home_machine_id,
            dial: status.dial,
        }
    }
}

fn labelled(name: &str, id: &str) -> String {
    if name.is_empty() {
        return id.into();
    }
    format!("{name} ({id})")
}

impl Status {
    pub fn is_home(&self) -> bool {
        self.role == ROLE_HOME
    }

    pub fn is_outpost(&self) -> bool {
        self.role == ROLE_OUTPOST
    }

    fn home(&self) -> &str {
        first(&self.home_id, &self.home_daemon_id)
    }

    /// The home whose data this machine shows, or nothing for a home.
    pub fn copied_from(&self) -> &str {
        if self.is_outpost() { self.home() } else { "" }
    }

    pub fn awaits_home_id(&self) -> bool {
        self.is_outpost() && self.home_id.is_empty()
    }

    pub fn adopting(&self) -> bool {
        !self.home_id.is_empty() && !self.home_daemon_id.is_empty()
    }

    fn home_label(&self) -> String {
        labelled(&self.home_name, self.home())
    }

    pub fn check_home(&self, home: &Home) -> Result<(), Error> {
        let is_paired = !self.home_id.is_empty() && self.home_id == home.id;
        let is_adopted = self.awaits_home_id() && self.home_daemon_id == home.daemon_id;
        if !self.is_outpost() || is_paired || is_adopted {
            return Ok(());
        }
        Err(failed(format!(
            "outpost {} is paired to home {}; home {} refused; run attn enrollment leave on the outpost to release it",
            self.daemon_id,
            self.home_label(),
            labelled(&home.name, &home.id),
        )))
    }

    pub fn describe(&self) -> String {
        match &self.role[..] {
            ROLE_HOME => "home".into(),
            ROLE_OUTPOST => format!("enrolled to {}", self.home_label()),
            _ => "unknown".into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home {
    pub id: String,
    pub daemon_id: String,
    pub name: String,
    pub machine_id: String,
}

fn first<'a>(one: &'a str, other: &'a str) -> &'a str {
    if one.is_empty() { other } else { one }
}

pub fn ensure_daemon_id(fs: &Fs, data_root: &str) -> Result<String, Error> {
    if data_root.trim().is_empty() {
        return Err(failed("missing data root"));
    }
    let path = filepath::join(&[data_root, DAEMON_ID_FILE_NAME]);
    let _locked = lock_path(fs, &path)?;
    if let Ok(id) = read_daemon_id_file(fs, &path) {
        return Ok(id);
    }
    let id = new_id("d-");
    write_file_atomic(fs, &path, &format!("{id}\n"))
        .map_err(|err| failed(format!("persist daemon id: {err}")))?;
    Ok(id)
}

pub fn read_daemon_id(fs: &Fs, data_root: &str) -> Result<String, Error> {
    read_daemon_id_file(fs, &filepath::join(&[data_root, DAEMON_ID_FILE_NAME]))
}

/// This daemon's record, made now when it has none.
pub fn ensure(fs: &Fs, data_root: &str, daemon_id: &str) -> Result<Status, Error> {
    if !valid_daemon_id(daemon_id) {
        return Err(failed(format!("invalid daemon id {}", quote(daemon_id))));
    }
    let path = record_path(data_root);
    let _locked = lock_path(fs, &path)?;
    let mut record = match read_record(fs, &path, daemon_id) {
        Err(Error::NoRecord) => Record::default(),
        read => read?,
    };
    if record.role == ROLE_OUTPOST {
        return Ok(record.status(daemon_id));
    }
    if record.home_id.is_empty() {
        record = Record {
            role: ROLE_HOME.into(),
            home_id: new_id("h-"),
            ..Record::default()
        };
    } else if record.home_daemon_id == daemon_id {
        return Ok(record.status(daemon_id));
    }
    record.home_daemon_id = daemon_id.into();
    record.stamp_and_write(fs, &path)?;
    Ok(record.status(daemon_id))
}

impl Record {
    fn status(&self, daemon_id: &str) -> Status {
        Status {
            daemon_id: daemon_id.into(),
            role: self.role.clone(),
            home_id: self.home_id.clone(),
            home_name: self.home_name.clone(),
            home_daemon_id: self.home_daemon_id.clone(),
            machine_id: self.machine_id.clone(),
            home_machine_id: self.home_machine_id.clone(),
            dial: self.dial.clone(),
        }
    }

    fn stamp_and_write(&mut self, fs: &Fs, path: &str) -> Result<(), Error> {
        self.recorded_at = now_stamp();
        self.write(fs, path)
    }

    fn write(&self, fs: &Fs, path: &str) -> Result<(), Error> {
        let text = json::write_indented(self)
            .map_err(|err| failed(format!("encode enrollment record: {err}")))?;
        create_root(fs, path)?;
        write_file_atomic(fs, path, &(text + "\n"))
            .map_err(|err| failed(format!("persist enrollment record: {err}")))
    }
}

/// The status, with the daemon's id also where there is no record.
pub fn load(fs: &Fs, data_root: &str) -> (Status, Result<(), Error>) {
    let daemon_id = match read_daemon_id(fs, data_root) {
        Err(Error::NoDaemonId) => String::new(),
        Err(err) => return (Status::default(), Err(err)),
        Ok(id) => id,
    };
    match read_record(fs, &record_path(data_root), &daemon_id) {
        Ok(record) => (record.status(&daemon_id), Ok(())),
        Err(err) => {
            let status = Status {
                daemon_id,
                ..Status::default()
            };
            (status, Err(err))
        }
    }
}

/// Makes this machine an outpost of the home, unless it already is one of another.
pub fn record_home(
    fs: &Fs,
    data_root: &str,
    home: &Home,
    self_machine_id: &str,
    dial: &str,
) -> Result<Status, Error> {
    if !valid_home_id(&home.id) {
        let id = quote(&home.id);
        return Err(failed(format!(
            "home {} sent invalid home id {id}",
            home.daemon_id
        )));
    }
    if !valid_daemon_id(&home.daemon_id) {
        let id = quote(&home.daemon_id);
        return Err(failed(format!(
            "home {} sent invalid daemon id {id}",
            home.id
        )));
    }
    let daemon_id = read_daemon_id(fs, data_root)?;
    let path = record_path(data_root);
    let _locked = lock_path(fs, &path)?;
    let kept = match read_record(fs, &path, &daemon_id) {
        Err(Error::NoRecord) => None,
        read => Some(read?),
    };
    if let Some(record) = &kept {
        record.status(&daemon_id).check_home(home)?;
    }
    let record = kept.clone().unwrap_or_default();
    let mut next = Record {
        role: ROLE_OUTPOST.into(),
        home_id: home.id.clone(),
        home_name: home.name.clone(),
        home_daemon_id: home.daemon_id.clone(),
        machine_id: first(self_machine_id, &record.machine_id).into(),
        home_machine_id: first(&home.machine_id, &record.home_machine_id).into(),
        dial: dial.into(),
        own_home_id: if record.role == ROLE_HOME {
            record.home_id
        } else {
            record.own_home_id
        },
        recorded_at: record.recorded_at,
    };
    if kept.as_ref() != Some(&next) {
        next.stamp_and_write(fs, &path)?;
    }
    Ok(next.status(&daemon_id))
}

/// Makes an outpost of that home a home of its own again. For any other machine nothing changes.
pub fn leave(fs: &Fs, data_root: &str, home_id: &str) -> Result<Status, Error> {
    let daemon_id = read_daemon_id(fs, data_root)?;
    let path = record_path(data_root);
    let _locked = lock_path(fs, &path)?;
    let record = read_record(fs, &path, &daemon_id)?;
    if record.role != ROLE_OUTPOST || record.home_id != home_id {
        return Ok(record.status(&daemon_id));
    }
    let own = Some(record.own_home_id).filter(|id| valid_home_id(id));
    let mut record = Record {
        role: ROLE_HOME.into(),
        home_id: own.unwrap_or_else(|| new_id("h-")),
        home_daemon_id: daemon_id.clone(),
        machine_id: record.machine_id,
        ..Record::default()
    };
    record.stamp_and_write(fs, &path)?;
    Ok(record.status(&daemon_id))
}

pub fn record_machine_id(fs: &Fs, data_root: &str, machine_id: &str) -> Result<Status, Error> {
    let daemon_id = read_daemon_id(fs, data_root)?;
    let path = record_path(data_root);
    let _locked = lock_path(fs, &path)?;
    let mut record = read_record(fs, &path, &daemon_id)?;
    let is_new = record.machine_id != machine_id;
    let changed = match &record.role[..] {
        ROLE_HOME => is_new || record.home_daemon_id != daemon_id,
        ROLE_OUTPOST => is_new && !machine_id.is_empty() && valid_home_id(&record.home_id),
        _ => false,
    };
    if changed {
        if record.role == ROLE_HOME {
            record.home_daemon_id = daemon_id.clone();
        }
        record.machine_id = machine_id.into();
        record.stamp_and_write(fs, &path)?;
    }
    Ok(record.status(&daemon_id))
}

pub fn valid_daemon_id(id: &str) -> bool {
    valid_id(id, "d-")
}

pub fn valid_home_id(id: &str) -> bool {
    valid_id(id, "h-")
}

fn valid_id(id: &str, prefix: &str) -> bool {
    let digits = id.strip_prefix(prefix).unwrap_or_default().as_bytes();
    digits.len() == 32 && digits.iter().all(u8::is_ascii_hexdigit)
}

fn new_id(prefix: &str) -> String {
    format!("{prefix}{}", random::hex(16))
}

fn record_path(data_root: &str) -> String {
    filepath::join(&[data_root, RECORD_FILE_NAME])
}

fn read_daemon_id_file(fs: &Fs, path: &str) -> Result<String, Error> {
    let data = match disk::read(fs, path) {
        Err(err) if err.err.kind() == ErrorKind::NotFound => return Err(Error::NoDaemonId),
        Err(err) => return Err(failed(format!("read daemon id: {err}"))),
        Ok(data) => data,
    };
    let id = String::from_utf8_lossy(&data).trim().to_string();
    if valid_daemon_id(&id) {
        Ok(id)
    } else {
        Err(Error::NoDaemonId)
    }
}

fn read_record(fs: &Fs, path: &str, daemon_id: &str) -> Result<Record, Error> {
    let data = match disk::read(fs, path) {
        Err(err) if err.err.kind() == ErrorKind::NotFound => return Err(Error::NoRecord),
        Err(err) => return Err(failed(format!("read enrollment record: {err}"))),
        Ok(data) => data,
    };
    let mut record: Record = json::read_object(&data)
        .map_err(|err| failed(format!("parse enrollment record {path}: {err}")))?;
    let refused = |why: String| Err(failed(format!("enrollment record {path} {why}")));
    if !record.home_daemon_id.is_empty() && !valid_daemon_id(&record.home_daemon_id) {
        let id = quote(&record.home_daemon_id);
        return refused(format!("names an invalid home daemon id {id}"));
    }
    let may_be_empty = match &record.role[..] {
        "" => {
            if record.home_daemon_id.is_empty() || !record.home_id.is_empty() {
                return refused("has no role".into());
            }
            record.role = ROLE_OUTPOST.into();
            if record.home_daemon_id == daemon_id {
                record.role = ROLE_HOME.into();
                record.home_daemon_id.clear();
                record.home_name.clear();
            }
            return Ok(record);
        }
        ROLE_HOME => record.home_id.is_empty(),
        ROLE_OUTPOST => false,
        role => return refused(format!("has unknown role {}", quote(role))),
    };
    if !may_be_empty && !valid_home_id(&record.home_id) {
        let id = quote(&record.home_id);
        return refused(format!("names an invalid home id {id}"));
    }
    Ok(record)
}

pub fn write_record(fs: &Fs, data_root: &str, record: &Record) -> Result<(), Error> {
    let path = record_path(data_root);
    let _locked = lock_path(fs, &path)?;
    let mut record = record.clone();
    if record.recorded_at.is_empty() {
        return record.stamp_and_write(fs, &path);
    }
    record.write(fs, &path)
}

fn write_file_atomic(fs: &Fs, path: &str, data: &str) -> Result<(), String> {
    let now = clock::process().wall();
    let nanos = now
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let staged = format!("{path}.tmp.{}.{nanos}", std::process::id());
    disk::write(fs, &staged, data, 0o600).map_err(|err| err.to_string())?;
    fs.rename(&staged, path).map_err(|err| {
        let _ = fs.remove_file(&staged);
        format!("rename {staged} {path}: {}", os_error(&err))
    })
}

/// The lock of a file, released when it is dropped.
struct Locked(File);

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn create_root(fs: &Fs, path: &str) -> Result<(), Error> {
    filepath::mkdir_all(fs, &filepath::dir(path), 0o700)
        .map_err(|err| failed(format!("create data root: {err}")))
}

/// Waits for any other process that holds it, which holds it for a read and a write.
fn lock_path(fs: &Fs, path: &str) -> Result<Locked, Error> {
    create_root(fs, path)?;
    let (name, path) = (filepath::base(path), format!("{path}.lock"));
    let mut how = OpenOptions::new();
    how.read(true).write(true).create(true).mode(0o600);
    let file = fs.open(&how, &path).map_err(|err| {
        let err = PathError::new("open", &path, err);
        failed(format!("open {name} lock: {err}"))
    })?;
    loop {
        match file.lock() {
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(failed(format!("lock {name}: {}", os_error(&err)))),
            Ok(()) => return Ok(Locked(file)),
        }
    }
}

fn now_stamp() -> String {
    golang::rfc3339(clock::process().wall())
}
