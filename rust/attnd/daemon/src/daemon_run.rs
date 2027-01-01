//! Which run of the daemon this is, and how the one before it ended.

use std::io::ErrorKind;
use std::time::SystemTime;

use attn_foundation::config;
use attn_machine::agent_limits::{end_as_before, leave_agent};
use attn_machine::daemonctl::{StopNote, read_stop_note, remove_stop_note, write_file_atomically};
use attn_machine::diag;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::PathError;
use attn_rt::{files, golang, random};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::daemon_run::{DaemonRun, PreviousEnd, Run};
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const RUN_FILE: &str = "daemon-run.json";

pub fn register(f: &mut Features) {
    f.step(Step::BeginRun, |d, _| async move {
        d.begin_run().await;
        Ok(())
    });
}

#[methods]
impl Daemon {
    async fn begin_run(&self) {
        if let Err(why) = leave_agent(&config::instance()).await {
            self.logf(&format!(
                "agent limits: the daemon counts against the agent that started it: {why}"
            ));
        }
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
    let path = filepath::join(&[&filepath::dir(pid_path), RUN_FILE]);
    let mut problems = Vec::new();
    let before = kept(read_run_file(fs, &path), &mut problems).flatten();
    let note = kept(read_stop_note(fs, pid_path), &mut problems).flatten();
    let boot = kept(diag::boot_time(fs), &mut problems);
    let this = DaemonRun {
        id: random::hex(16),
        pid: std::process::id().into(),
        started_at: golang::rfc3339_nano(now),
        end_order: end_as_before(fs, before.as_ref().and_then(|run| run.end_order)),
    };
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
