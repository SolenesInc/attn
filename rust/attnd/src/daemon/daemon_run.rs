//! Which run of the daemon this is, and how the one before it ended.

use std::io::ErrorKind;
use std::time::SystemTime;

use attn_foundation::config;
use attn_machine::daemonctl::{StopNote, read_stop_note, remove_stop_note, write_file_atomically};
use attn_machine::diag;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, filepath};
use attn_rt::random;
use serde::{Deserialize, Deserializer, Serialize};

use super::{Daemon, Features, Step};

const RUN_FILE: &str = "daemon-run.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DaemonRun {
    #[serde(rename = "run", deserialize_with = "golang::zero_if_null")]
    pub id: String,
    #[serde(deserialize_with = "golang::zero_if_null")]
    pub pid: i64,
    #[serde(deserialize_with = "written_time")]
    pub started_at: String,
}

fn written_time<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    let written = Option::<String>::deserialize(from)?;
    match written {
        None => Ok(String::new()),
        Some(time) if golang::parse_rfc3339(&time).is_some() => Ok(time),
        Some(time) => Err(serde::de::Error::custom(format!(
            "parsing time {} as RFC 3339",
            golang::quote(&time)
        ))),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PreviousEnd {
    #[serde(rename = "previous_end")]
    pub end: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stop_reason: String,
    #[serde(rename = "previous_run", skip_serializing_if = "String::is_empty")]
    pub run: String,
}

pub fn register(f: &mut Features) {
    f.step(Step::BeginRun, |d, _| async move {
        d.begin_run().await;
        Ok(())
    });
}

/// The run of this daemon, and how the one before it ended. Set once the daemon starts.
#[expect(dead_code, reason = "the analytics that send it are not converted")]
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub this: DaemonRun,
    pub previous: PreviousEnd,
}

impl Daemon {
    async fn begin_run(&self) {
        let (now, pid_path) = (self.clock.wall(), config::pid_path());
        let begun = files::outside(move |fs| begin_run(fs, &pid_path, now)).await;
        let (run, problems) = begun;
        if !problems.is_empty() {
            self.logf(&format!("daemon run: {}", problems.join("\n")));
        }
        let _ = self.run.set(run);
    }
}

fn begin_run(fs: &Fs, pid_path: &str, now: SystemTime) -> (Run, Vec<String>) {
    let this = DaemonRun {
        id: random::hex(16),
        pid: std::process::id().into(),
        started_at: golang::rfc3339_nano(now),
    };
    let path = filepath::join(&[&filepath::dir(pid_path), RUN_FILE]);
    let mut problems = Vec::new();
    let before = kept(read_run_file(fs, &path), &mut problems).flatten();
    let note = kept(read_stop_note(fs, pid_path), &mut problems).flatten();
    let boot = kept(diag::boot_time(fs), &mut problems);
    let previous = previous_end(before, note, boot);
    let wrote = golang::json(&this)
        .map_err(|err| format!("encode run file: {err}"))
        .and_then(|encoded| write_file_atomically(fs, &path, encoded.as_bytes()));
    kept(wrote, &mut problems);
    kept(remove_stop_note(fs, pid_path), &mut problems);
    (Run { this, previous }, problems)
}

fn kept<T>(tried: Result<T, String>, problems: &mut Vec<String>) -> Option<T> {
    tried.map_err(|err| problems.push(err)).ok()
}

fn previous_end(
    before: Option<DaemonRun>,
    note: Option<StopNote>,
    boot: Option<SystemTime>,
) -> PreviousEnd {
    let Some(before) = before else {
        return PreviousEnd {
            end: "unknown",
            ..PreviousEnd::default()
        };
    };
    let started = golang::parse_rfc3339(&before.started_at).unwrap_or_else(golang::zero_time);
    let (end, stop_reason) = match (note, boot) {
        (Some(note), _) if note.pid == before.pid => ("stopped", note.reason),
        (_, None) => ("unknown", String::new()),
        (_, Some(boot)) if boot > started => ("machine_restarted", String::new()),
        _ => ("exited_unexpectedly", String::new()),
    };
    PreviousEnd {
        end,
        stop_reason,
        run: before.id,
    }
}

fn read_run_file(fs: &Fs, path: &str) -> Result<Option<DaemonRun>, String> {
    let raw = match fs.read(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => {
            let err = PathError::new("open", path, err);
            return Err(format!("read run file: {err}"));
        }
    };
    serde_json::from_str::<Option<DaemonRun>>(&golang::tolerant_json(&raw))
        .map(|run| Some(run.unwrap_or_default()))
        .map_err(|err| format!("read run file {path}: {err}"))
}
