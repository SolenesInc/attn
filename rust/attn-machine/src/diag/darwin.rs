use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::{CancelCtx, golang};
use serde::Deserialize;
use serde_json::value::RawValue;

use super::{Process, WebContentSplit};
use crate::darwin::{Arguments, chars, number};
use crate::run::combined_output;

// kern.maxproc is 8000 on the Mac this was measured on, with 1021 running.
const MAX_PROCESSES: usize = 16384;

const NAME_BYTES: usize = libc::PROC_PIDPATHINFO_MAXSIZE as usize;

/// When the machine started.
pub fn boot_time(_: &Fs) -> Result<SystemTime, String> {
    let [seconds, micros] =
        number::<[i64; 2]>(c"kern.boottime").map_err(|err| format!("read boot time: {err}"))?;
    let micros = u64::try_from(micros & 0xffff_ffff).unwrap_or_default();
    Ok(UNIX_EPOCH + Duration::from_secs(seconds.unsigned_abs()) + Duration::from_micros(micros))
}

pub fn read_process(_: &Fs, pid: i32) -> Option<Process> {
    let mut info: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
    let into = (&raw mut info).cast();
    if unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V4, into) } != 0 {
        return None;
    }
    Some(Process {
        pid,
        name: process_name(pid),
        footprint_bytes: info.ri_phys_footprint,
        resident_bytes: info.ri_resident_size,
    })
}

fn process_name(pid: i32) -> String {
    let mut name: [c_char; NAME_BYTES] = [0; NAME_BYTES];
    let into = name.as_mut_ptr().cast();
    if unsafe { libc::proc_name(pid, into, NAME_BYTES as c_uint) } <= 0 {
        return String::new();
    }
    chars(name.as_ptr())
}

fn listed(list: impl FnOnce(*mut libc::c_void, c_int) -> c_int) -> Vec<i32> {
    let mut pids = vec![0; MAX_PROCESSES];
    let bytes = (MAX_PROCESSES * size_of::<i32>()) as c_int;
    let count = list(pids.as_mut_ptr().cast(), bytes);
    pids.truncate(usize::try_from(count).unwrap_or_default());
    pids
}

type Responsible = unsafe extern "C" fn(libc::pid_t) -> libc::pid_t;

/// The processes that macOS holds the app responsible for, wherever they were started. The call that tells is not in
/// Apple's headers, so a system without it shows none.
pub fn processes_of(fs: &Fs, app: i32) -> Vec<Process> {
    let name = c"responsibility_get_pid_responsible_for_pid";
    let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if found.is_null() {
        return Vec::new();
    }
    let responsible: Responsible = unsafe { std::mem::transmute(found) };
    let all = listed(|into, bytes| unsafe { libc::proc_listallpids(into, bytes) });
    let of_app = |pid: &i32| *pid != app && unsafe { responsible(*pid) } == app;
    let of_app = all.into_iter().filter(of_app);
    of_app.filter_map(|pid| read_process(fs, pid)).collect()
}

pub fn child_arguments(app: i32) -> Vec<(i32, Vec<String>)> {
    let Some(mut arguments) = Arguments::new() else {
        return Vec::new();
    };
    let children = listed(|into, bytes| unsafe { libc::proc_listchildpids(app, into, bytes) });
    let children = children.into_iter();
    children
        .filter_map(|pid| Some((pid, arguments.of(pid).ok()?)))
        .collect()
}

#[derive(Deserialize)]
struct Report {
    #[serde(default)]
    processes: Vec<Measured>,
    #[serde(default)]
    errors: Option<Box<RawValue>>,
}

#[derive(Deserialize)]
struct Measured {
    #[serde(default)]
    categories: HashMap<String, Category>,
}

#[derive(Deserialize)]
struct Category {
    #[serde(default)]
    dirty: u64,
    #[serde(default)]
    swapped: u64,
}

pub async fn web_content_split(
    ctx: &CancelCtx,
    pids: &[i32],
) -> Result<Option<WebContentSplit>, String> {
    let report = read_footprint(ctx, pids).await?;
    if report.processes.len() != pids.len() {
        return Err(format!(
            "footprint measured {} of the {} WebContent processes [{}], errors {}",
            report.processes.len(),
            pids.len(),
            joined(pids),
            report.errors.as_ref().map_or("", |errors| errors.get())
        ));
    }
    let sum = |name: &str| {
        let of_name = report
            .processes
            .iter()
            .filter_map(|p| p.categories.get(name));
        of_name
            .map(|category| category.dirty + category.swapped)
            .sum()
    };
    Ok(Some(WebContentSplit {
        webkit_malloc_bytes: sum("WebKit malloc"),
        owned_graphics_bytes: sum("Owned physical footprint (unmapped) (graphics)"),
        gigacage_bytes: sum("JS VM Gigacage"),
    }))
}

fn joined(pids: &[i32]) -> String {
    let pids: Vec<String> = pids.iter().map(i32::to_string).collect();
    pids.join(" ")
}

struct Folder(String);

impl Drop for Folder {
    fn drop(&mut self) {
        #[expect(
            clippy::disallowed_methods,
            reason = "Drop removes the temporary footprint folder synchronously"
        )]
        let _ = files::here(|fs| fs.remove_dir_all(&self.0));
    }
}

async fn read_footprint(ctx: &CancelCtx, pids: &[i32]) -> Result<Report, String> {
    let dir = files::run(|fs| {
        let parent = files::temp_dir();
        match fs.create_temp_dir(&parent, "attn-footprint-") {
            Ok(dir) => Ok(Folder(dir.to_string_lossy().into_owned())),
            Err(err) => Err(PathError::new("mkdir", &parent.to_string_lossy(), err).to_string()),
        }
    })
    .await?;
    let output = format!("{}/footprint.json", dir.0);
    let pids: Vec<String> = pids.iter().map(i32::to_string).collect();
    let mut args = vec!["-j", &output];
    args.extend(pids.iter().flat_map(|pid| ["-p", pid]));
    let ran = combined_output(ctx, "/usr/bin/footprint", &args).await;
    if let Err(err) = ran.ended {
        files::run(move |_| drop(dir)).await;
        let args = args.join(" ");
        return Err(format!("footprint [{args}]: {err}: {}", ran.output));
    }
    files::run(move |fs| {
        let written = fs.read(&output);
        drop(dir);
        let written = written.map_err(|err| PathError::new("open", &output, err).to_string())?;
        serde_json::from_str(&golang::tolerant_json(&written))
            .map_err(|err| format!("reading footprint's report: {err}"))
    })
    .await
}
