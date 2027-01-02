use std::os::unix::fs::MetadataExt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::files::Fs;
use attn_rt::golang;
use attn_rt::golang::text::{PathError, os_error};

use super::processes::{Process, Sample, UserNames};
use super::{Capacity, CpuTicks, Pressure, ProcessPaths, Vitals};

// The unit of the tick counts in /proc/<pid>/stat: the kernel fixes 100 a second for user space.
const TICK: Duration = Duration::from_millis(10);

// Marks a kernel thread in /proc/<pid>/stat's flags (include/linux/sched.h).
const KERNEL_THREAD: u64 = 0x0020_0000;

fn read_text(fs: &Fs, path: &str) -> Result<String, String> {
    fs.read(path)
        .map(|raw| String::from_utf8_lossy(&raw).into_owned())
        .map_err(|err| PathError::new("open", path, err).to_string())
}

pub fn cpu(fs: &Fs) -> Result<CpuTicks, String> {
    let stat = read_text(fs, "/proc/stat")?;
    let line = stat.split('\n').next().unwrap_or_default();
    let fields: Vec<&str> = line.split_whitespace().collect();
    if fields.len() < 9 || fields[0] != "cpu" {
        return Err(format!(
            "/proc/stat starts with {}, not the cpu line",
            golang::quote(line)
        ));
    }
    let mut ticks = [0u64; 8];
    for (i, ticks) in ticks.iter_mut().enumerate() {
        *ticks = fields[i + 1]
            .parse()
            .map_err(|err| format!("/proc/stat cpu field {}: {err}", i + 1))?;
    }
    let [user, nice, system, idle, iowait, irq, softirq, steal] = ticks;
    let busy = user + nice + system + irq + softirq + steal;
    Ok(CpuTicks {
        busy,
        total: busy + idle + iowait,
    })
}

pub fn vitals(fs: &Fs) -> Result<Vitals, String> {
    let cores = count_cores(fs)?;
    let (memory, memory_available) = within_container(fs, memory(fs)?);
    Ok(Vitals {
        capacity: Capacity {
            cores,
            memory,
            ..Capacity::default()
        },
        memory_available,
        load1: load1(fs)?,
        pressure: Pressure {
            cpu: some_avg10(fs, "cpu"),
            memory: some_avg10(fs, "memory"),
            io: some_avg10(fs, "io"),
            memory_level: None,
        },
        ..Vitals::default()
    })
}

fn count_cores(fs: &Fs) -> Result<i64, String> {
    let stat = read_text(fs, "/proc/stat")?;
    let of_a_core = |line: &&str| {
        let number = line.strip_prefix("cpu");
        number.is_some_and(|number| number.starts_with(|c: char| c.is_ascii_digit()))
    };
    match stat.lines().filter(of_a_core).count() {
        0 => Err("/proc/stat lists no cpu".into()),
        cores => Ok(cores as i64),
    }
}

/// The total and what is available, in bytes.
fn memory(fs: &Fs) -> Result<(u64, u64), String> {
    let (mut total, mut available) = (0, 0);
    for line in read_text(fs, "/proc/meminfo")?.lines() {
        let Some((name, rest)) = line.split_once(':') else {
            continue;
        };
        let into = match name {
            "MemTotal" => &mut total,
            "MemAvailable" => &mut available,
            _ => continue,
        };
        if let Some(kilobytes) = rest.split_whitespace().next() {
            let kilobytes: u64 = kilobytes
                .parse()
                .map_err(|err| format!("/proc/meminfo {name}: {err}"))?;
            *into = kilobytes * 1024;
        }
    }
    if total == 0 {
        return Err("/proc/meminfo has no MemTotal".into());
    }
    Ok((total, available))
}

/// What the limit of this container leaves of the machine, when attn runs in one.
fn within_container(fs: &Fs, (total, available): (u64, u64)) -> (u64, u64) {
    let number = |file: &str| {
        let text = read_text(fs, &format!("/sys/fs/cgroup/{file}")).ok()?;
        text.trim().parse::<u64>().ok()
    };
    match number("memory.max").filter(|limit| *limit < total) {
        Some(limit) => {
            let used = number("memory.current").unwrap_or_default();
            let left = limit.saturating_sub(used.saturating_sub(files_to_drop(fs)));
            (limit, available.min(left))
        }
        None => (total, available),
    }
}

/// Files that the kernel keeps in memory only while nothing else needs it.
fn files_to_drop(fs: &Fs) -> u64 {
    let stat = read_text(fs, "/sys/fs/cgroup/memory.stat").unwrap_or_default();
    let found = stat
        .lines()
        .find_map(|line| line.strip_prefix("inactive_file "));
    found
        .and_then(|bytes| bytes.parse().ok())
        .unwrap_or_default()
}

fn load1(fs: &Fs) -> Result<f64, String> {
    let averages = read_text(fs, "/proc/loadavg")?;
    let first = averages.split(' ').next().unwrap_or_default();
    first
        .parse()
        .map_err(|err| format!("/proc/loadavg {}: {err}", golang::quote(first)))
}

/// None on a kernel that does not measure it.
fn some_avg10(fs: &Fs, resource: &str) -> Option<f64> {
    let stalls = read_text(fs, &format!("/proc/pressure/{resource}")).ok()?;
    let some = stalls.lines().find_map(|line| {
        let mut fields = line.split_whitespace();
        (fields.next() == Some("some")).then(|| fields.next())?
    })?;
    some.strip_prefix("avg10=")?.parse().ok()
}

struct ProcStat {
    name: String,
    has_ended: bool,
    parent: i32,
    flags: u64,
    cpu: Duration,
    ended: Duration,
    started: Duration,
    resident_pages: u64,
}

fn ticks(count: u64) -> Duration {
    Duration::from_nanos((TICK.as_nanos() as u64).saturating_mul(count))
}

fn stat(fs: &Fs, pid: i32) -> Result<ProcStat, String> {
    let raw = fs
        .read(format!("/proc/{pid}/stat"))
        .map_err(|err| os_error(&err))?;
    let open = raw.iter().position(|b| *b == b'(');
    let end = raw.iter().rposition(|b| *b == b')');
    let (Some(open), Some(end)) = (open, end) else {
        return Err(format!("/proc/{pid}/stat has no name"));
    };
    if end < open {
        return Err(format!("/proc/{pid}/stat has no name"));
    }
    let fields = String::from_utf8_lossy(&raw[end + 1..]);
    let fields: Vec<&str> = fields.split_whitespace().collect();
    if fields.len() < 22 {
        return Err(format!(
            "/proc/{pid}/stat has {} fields after the name",
            fields.len()
        ));
    }
    let number = |at: usize| fields[at].parse::<u64>().unwrap_or_default();
    Ok(ProcStat {
        name: golang::tolerant_text(&raw[open + 1..end]).into_owned(),
        has_ended: fields[0] == "Z",
        parent: fields[1].parse().unwrap_or_default(),
        flags: number(6),
        cpu: ticks(number(11) + number(12)),
        ended: ticks(number(13) + number(14)),
        started: ticks(number(19)),
        resident_pages: number(21),
    })
}

fn page_size() -> u64 {
    unsafe { libc::sysconf(libc::_SC_PAGESIZE) as u64 }
}

fn boot_time(fs: &Fs) -> Result<SystemTime, String> {
    let stat = read_text(fs, "/proc/stat")?;
    let Some(seconds) = stat.lines().find_map(|line| line.strip_prefix("btime ")) else {
        return Err("/proc/stat has no btime".into());
    };
    let seconds = seconds.trim().parse();
    let seconds = seconds.map_err(|err| format!("/proc/stat btime: {err}"))?;
    Ok(UNIX_EPOCH + Duration::from_secs(seconds))
}

pub fn started_at(fs: &Fs, pid: i32) -> Result<SystemTime, String> {
    Ok(boot_time(fs)? + stat(fs, pid)?.started)
}

/// The processes that /proc lists.
fn pids(fs: &Fs) -> Result<Vec<i32>, String> {
    let listed = fs
        .list("/proc")
        .map_err(|err| PathError::new("open", "/proc", err).to_string())?;
    let pid = |path: &std::path::PathBuf| path.file_name()?.to_str()?.parse().ok();
    Ok(listed.iter().filter_map(pid).collect())
}

pub fn processes(fs: &Fs, users: &mut UserNames) -> Result<Vec<Sample>, String> {
    let boot = boot_time(fs)?;
    let page = page_size();
    let mut out = Vec::new();
    for pid in pids(fs)? {
        let Ok(stat) = stat(fs, pid) else {
            continue;
        };
        if stat.flags & KERNEL_THREAD != 0 {
            continue;
        }
        let Ok(owner) = fs.metadata(format!("/proc/{pid}")) else {
            continue;
        };
        let command = match fs.read(format!("/proc/{pid}/cmdline")) {
            Ok(raw) if !raw.is_empty() => {
                let end = raw.iter().rposition(|b| *b != 0).map_or(0, |last| last + 1);
                golang::tolerant_text(&raw[..end]).replace('\0', " ")
            }
            _ => stat.name.clone(),
        };
        out.push(Sample {
            process: Process {
                pid,
                parent: stat.parent,
                started: boot + stat.started,
                name: stat.name,
                command,
                user: users.of(owner.uid()),
                cpu_cores: 0.0,
                ended_cores: 0.0,
                memory: stat.resident_pages * page,
                unreadable: false,
            },
            cpu: stat.cpu,
            ended: stat.ended,
        });
    }
    Ok(out)
}

/// Each running process, with its parent.
pub fn parents(fs: &Fs) -> Result<Vec<(i32, i32)>, String> {
    let parent = |pid| {
        stat(fs, pid)
            .ok()
            .filter(|stat| !stat.has_ended)
            .map(|stat| (pid, stat.parent))
    };
    Ok(pids(fs)?.into_iter().filter_map(parent).collect())
}

/// The memory of the process that no other one has too, such as a library.
pub fn unshared_memory(fs: &Fs, process: &Process) -> u64 {
    let pages = read_text(fs, &format!("/proc/{}/statm", process.pid)).unwrap_or_default();
    let mut pages = pages
        .split(' ')
        .skip(1)
        .map(|pages| pages.parse::<u64>().unwrap_or_default());
    let (resident, shared) = (
        pages.next().unwrap_or_default(),
        pages.next().unwrap_or_default(),
    );
    resident.saturating_sub(shared) * page_size()
}

pub fn is_running(fs: &Fs, pid: i32) -> bool {
    stat(fs, pid).is_ok_and(|stat| !stat.has_ended)
}

pub fn process_command(fs: &Fs, pid: i32) -> Result<Vec<String>, String> {
    let path = format!("/proc/{pid}/cmdline");
    let raw = fs
        .read(&path)
        .map_err(|err| PathError::new("open", &path, err).to_string())?;
    let raw = raw.strip_suffix(b"\0").unwrap_or(&raw);
    let words = raw.split(|b| *b == 0);
    Ok(words
        .map(|word| golang::tolerant_text(word).into_owned())
        .collect())
}

pub fn process_paths(fs: &Fs) -> Result<Vec<ProcessPaths>, String> {
    let uid = unsafe { libc::getuid() };
    let link = |path: &std::path::Path| {
        let target = fs.read_link(path).ok()?;
        Some(target.to_string_lossy().into_owned())
    };
    let mut out = Vec::new();
    for pid in pids(fs)? {
        let dir = std::path::PathBuf::from(format!("/proc/{pid}"));
        if !fs.metadata(&dir).is_ok_and(|owner| owner.uid() == uid) {
            continue;
        }
        let name = fs.read(dir.join("comm")).unwrap_or_default();
        let mut paths: Vec<String> = link(&dir.join("cwd")).into_iter().collect();
        let open = fs.list(dir.join("fd")).unwrap_or_default();
        let targets = open.iter().filter_map(|fd| link(fd));
        paths.extend(targets.filter(|target| target.starts_with('/')));
        out.push(ProcessPaths {
            pid,
            name: String::from_utf8_lossy(&name).trim().into(),
            paths,
        });
    }
    Ok(out)
}
