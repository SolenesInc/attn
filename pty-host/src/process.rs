use std::collections::HashSet;
use std::io;

pub fn signal_session(sid: i32, signal: i32) -> Result<(), String> {
    let mut processes =
        session_processes(sid).map_err(|error| format!("read session {sid}: {error}"))?;
    if let Some(leader) = processes.iter().position(|pid| *pid == sid) {
        let pid = processes.remove(leader);
        processes.push(pid);
    }
    signal_all(&processes, signal)
}

pub fn signal_all(pids: &[i32], signal: i32) -> Result<(), String> {
    let mut result = Ok(());
    for pid in pids {
        if unsafe { libc::kill(*pid, signal) } != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ESRCH) {
                result = Err(format!("signal process {pid}: {error}"));
            }
        }
    }
    result
}

pub fn tree(root: i32) -> Result<Vec<i32>, String> {
    let table = processes().map_err(|error| format!("read processes: {error}"))?;
    let mut found = vec![root];
    let mut seen: HashSet<i32> = found.iter().copied().collect();
    let mut next = 0;
    while next < found.len() {
        let parent = found[next];
        next += 1;
        for process in &table {
            if process.ppid == parent && seen.insert(process.pid) {
                found.push(process.pid);
            }
        }
    }
    for process in &table {
        if process.sid == root && seen.insert(process.pid) {
            found.push(process.pid);
        }
    }
    Ok(found)
}

pub fn session_processes(sid: i32) -> io::Result<Vec<i32>> {
    Ok(processes()?
        .into_iter()
        .filter(|process| process.sid == sid)
        .map(|process| process.pid)
        .collect())
}

struct Process {
    pid: i32,
    ppid: i32,
    sid: i32,
}

#[cfg(target_os = "linux")]
fn processes() -> io::Result<Vec<Process>> {
    let mut processes = Vec::new();
    for entry in std::fs::read_dir("/proc")?.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        let Ok(raw) = std::fs::read_to_string(entry.path().join("stat")) else {
            continue;
        };
        let Some((_, rest)) = raw.rsplit_once(')') else {
            continue;
        };
        let mut fields = rest.split_whitespace().skip(1);
        let parent = fields.next().and_then(|field| field.parse().ok());
        let session = fields.nth(1).and_then(|field| field.parse().ok());
        if let (Some(ppid), Some(sid)) = (parent, session) {
            processes.push(Process { pid, ppid, sid });
        }
    }
    Ok(processes)
}

#[cfg(target_os = "macos")]
fn processes() -> io::Result<Vec<Process>> {
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Err(io::Error::last_os_error());
    }
    let mut count = usize::try_from(count).map_err(io::Error::other)?;
    let pids = loop {
        let mut pids = vec![0_i32; count * 2];
        let bytes =
            i32::try_from(std::mem::size_of_val(pids.as_slice())).map_err(io::Error::other)?;
        let listed = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if listed < 0 {
            return Err(io::Error::last_os_error());
        }
        count = usize::try_from(listed).map_err(io::Error::other)?;
        if count < pids.len() {
            pids.truncate(count);
            break pids;
        }
    };
    Ok(pids
        .into_iter()
        .filter(|pid| *pid > 0)
        .filter_map(|pid| {
            let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
            let size = i32::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
            let read = unsafe {
                libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size)
            };
            if read != size {
                return None;
            }
            let ppid = i32::try_from(info.pbi_ppid).ok()?;
            Some(Process {
                pid,
                ppid,
                sid: unsafe { libc::getsid(pid) },
            })
        })
        .collect())
}
