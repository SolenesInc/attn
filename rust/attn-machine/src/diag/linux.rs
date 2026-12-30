use std::collections::{HashMap, VecDeque};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;
use attn_rt::{CancelCtx, golang};

use super::{Process, WebContentSplit};

/// When the machine started.
pub fn boot_time(fs: &Fs) -> Result<SystemTime, String> {
    let stat = fs.read("/proc/stat").map_err(|err| {
        let err = PathError::new("open", "/proc/stat", err);
        format!("read boot time: {err}")
    })?;
    let stat = String::from_utf8_lossy(&stat);
    let Some(value) = stat.lines().find_map(|line| line.strip_prefix("btime ")) else {
        return Err("read boot time: /proc/stat has no btime line".into());
    };
    let seconds = value.trim().parse().map_err(|err| {
        let value = golang::quote(value);
        format!("read boot time: /proc/stat btime {value}: {err}")
    })?;
    Ok(UNIX_EPOCH + Duration::from_secs(seconds))
}

pub fn read_process(fs: &Fs, pid: i32) -> Option<Process> {
    let pages = fs.read_to_string(format!("/proc/{pid}/statm")).ok()?;
    let resident: u64 = pages.split_whitespace().nth(1)?.parse().ok()?;
    let name = fs.read(format!("/proc/{pid}/comm")).ok()?;
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.unsigned_abs();
    Some(Process {
        pid,
        name: golang::tolerant_text(&name).trim().into(),
        footprint_bytes: 0,
        resident_bytes: resident * page,
    })
}

/// The processes that the app started, and those that they started.
pub fn processes_of(fs: &Fs, app: i32) -> Vec<Process> {
    let mut children: HashMap<i32, Vec<i32>> = HashMap::new();
    for path in fs.list("/proc").unwrap_or_default() {
        let pid = path
            .file_name()
            .and_then(|name| name.to_str()?.parse().ok());
        if let Some((pid, parent)) = pid.and_then(|pid| Some((pid, parent_of(fs, pid)?))) {
            children.entry(parent).or_default().push(pid);
        }
    }
    let mut queue: VecDeque<i32> = children.remove(&app).unwrap_or_default().into();
    let mut found = Vec::new();
    while let Some(pid) = queue.pop_front() {
        queue.extend(children.remove(&pid).unwrap_or_default());
        found.extend(read_process(fs, pid));
    }
    found
}

fn parent_of(fs: &Fs, pid: i32) -> Option<i32> {
    let stat = fs.read(format!("/proc/{pid}/stat")).ok()?;
    let name_ends = stat.iter().rposition(|b| *b == b')')?;
    let after = std::str::from_utf8(&stat[name_ends + 1..]).ok()?;
    after.split_whitespace().nth(1)?.parse().ok()
}

pub fn child_arguments(_: i32) -> Vec<(i32, Vec<String>)> {
    Vec::new()
}

#[expect(
    clippy::unused_async,
    reason = "matches the async signature of the macOS implementation"
)]
pub async fn web_content_split(
    _: &CancelCtx,
    _: &[i32],
) -> Result<Option<WebContentSplit>, String> {
    Ok(None)
}
