use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::files::Fs;
use attn_rt::golang::text::os_error;

use super::processes::{Process, Sample, UserNames};
use super::{Capacity, CpuTicks, MemoryLevel, Pressure, ProcessPaths, Vitals};
use crate::darwin::{Arguments, Kinfo, chars, kinfo, kinfo_all, number, text};

const PROC_UID_ONLY: u32 = 4;
const PROC_PIDFDVNODEPATHINFO: c_int = 2;
const PATH_BYTES: usize = libc::PROC_PIDPATHINFO_MAXSIZE as usize;

unsafe extern "C" {
    fn mach_port_deallocate(task: libc::mach_port_t, name: libc::mach_port_t) -> c_int;
    fn host_page_size(host: libc::mach_port_t, size: *mut libc::vm_size_t) -> c_int;
}

/// The port of this machine's kernel, given back when it is dropped.
struct Host(libc::mach_port_t);

#[expect(
    deprecated,
    reason = "mach host, task, and timebase symbols are deprecated in libc"
)]
impl Host {
    fn new() -> Host {
        Host(unsafe { libc::mach_host_self() })
    }
}

#[expect(
    deprecated,
    reason = "mach host, task, and timebase symbols are deprecated in libc"
)]
impl Drop for Host {
    fn drop(&mut self) {
        unsafe { mach_port_deallocate(libc::mach_task_self(), self.0) };
    }
}

#[expect(
    deprecated,
    reason = "mach host, task, and timebase symbols are deprecated in libc"
)]
pub fn cpu(_: &Fs) -> Result<CpuTicks, String> {
    let host = Host::new();
    let (mut cpus, mut info, mut count) = (0, ptr::null_mut(), 0);
    let answered = unsafe {
        libc::host_processor_info(
            host.0,
            libc::PROCESSOR_CPU_LOAD_INFO,
            &raw mut cpus,
            &raw mut info,
            &raw mut count,
        )
    };
    if answered != libc::KERN_SUCCESS {
        return Err("host_statistics HOST_CPU_LOAD_INFO failed".into());
    }
    let loads: libc::processor_cpu_load_info_t = info.cast();
    let (mut busy, mut idle) = (0, 0);
    for load in unsafe { std::slice::from_raw_parts(loads, cpus as usize) } {
        let ticks = |state: c_int| u64::from(load.cpu_ticks[state as usize]);
        busy += ticks(libc::CPU_STATE_USER)
            + ticks(libc::CPU_STATE_SYSTEM)
            + ticks(libc::CPU_STATE_NICE);
        idle += ticks(libc::CPU_STATE_IDLE);
    }
    let bytes = count as usize * size_of::<libc::integer_t>();
    unsafe { libc::vm_deallocate(libc::mach_task_self(), info as usize, bytes) };
    Ok(CpuTicks {
        busy,
        total: busy + idle,
    })
}

fn memory_available() -> Result<u64, String> {
    let host = Host::new();
    let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    let mut page = 0;
    let answered = unsafe {
        let answered = libc::host_statistics64(
            host.0,
            libc::HOST_VM_INFO64,
            (&raw mut vm).cast(),
            &raw mut count,
        );
        host_page_size(host.0, &raw mut page);
        answered
    };
    if answered != libc::KERN_SUCCESS || page == 0 {
        return Err("host_statistics64 HOST_VM_INFO64 failed".into());
    }
    Ok((u64::from(vm.free_count) + u64::from(vm.inactive_count)) * page as u64)
}

pub fn vitals(_: &Fs) -> Result<Vitals, String> {
    let cores = number::<u32>(c"hw.logicalcpu")?;
    let memory = number::<u64>(c"hw.memsize")?;
    let memory_available = memory_available()?;
    let mut load1 = 0.0;
    if unsafe { libc::getloadavg(&raw mut load1, 1) } != 1 {
        return Err("getloadavg failed".into());
    }
    let level = number::<u32>(c"kern.memorystatus_vm_pressure_level")?;
    Ok(Vitals {
        capacity: Capacity {
            cores: i64::from(cores),
            memory,
            ..Capacity::default()
        },
        memory_available,
        load1,
        pressure: Pressure {
            memory_level: Some(memory_level(level)),
            ..Pressure::default()
        },
        ..Vitals::default()
    })
}

/// The kernel's levels: 1 normal, 2 warn, 4 critical (sys/kern_memorystatus.h).
fn memory_level(level: u32) -> MemoryLevel {
    match level {
        4.. => MemoryLevel::Critical,
        2.. => MemoryLevel::Warn,
        _ => MemoryLevel::Normal,
    }
}

/// Every process of the kernel's list. macOS tells CPU time, resident memory, the long name and the command line only of
/// the daemon's own user's processes; another user's process shows its short name with no CPU or memory. A process that
/// ended and waits for its parent to collect it still has its CPU time, and one that is gone since the list was read is
/// left out.
pub fn processes(_: &Fs, users: &mut UserNames) -> Result<Vec<Sample>, String> {
    let procs = kinfo_all().ok_or("sysctl kern.proc.all failed")?;
    let mut arguments = Arguments::new().ok_or("sysctl kern.argmax failed")?;
    let (numer, denom) = timebase();
    let mut out = Vec::with_capacity(procs.len());
    for proc in procs.iter().filter(|proc| proc.pid() > 0) {
        let pid = proc.pid();
        let name = proc.name();
        let mut process = Process {
            pid,
            parent: proc.parent(),
            started: started(proc),
            command: name.clone(),
            name,
            user: users.of(proc.uid()),
            cpu_cores: 0.0,
            ended_cores: 0.0,
            memory: 0,
            unreadable: true,
        };
        let (mut cpu, mut ended) = (Duration::ZERO, Duration::ZERO);
        match ticks(pid) {
            Ok((own, children)) => {
                cpu = Duration::from_nanos(own * numer / denom);
                ended = Duration::from_nanos(children * numer / denom);
                process.unreadable = false;
            }
            Err(Some(libc::ESRCH)) => continue,
            Err(_) => {
                out.push(Sample {
                    process,
                    cpu,
                    ended,
                });
                continue;
            }
        }
        if let Some(all) = pid_info::<libc::proc_taskallinfo>(pid, libc::PROC_PIDTASKALLINFO) {
            process.memory = all.ptinfo.pti_resident_size;
            let long = text(&all.pbsd.pbi_name.map(|c| c as u8));
            if !long.is_empty() {
                process.name = long.clone();
                process.command = long;
            }
            let command = arguments.of(pid).unwrap_or_default().join(" ");
            if !command.is_empty() {
                process.command = command;
            }
        }
        out.push(Sample {
            process,
            cpu,
            ended,
        });
    }
    Ok(out)
}

fn ticks(pid: i32) -> Result<(u64, u64), Option<i32>> {
    let mut usage: libc::rusage_info_v1 = unsafe { std::mem::zeroed() };
    let into = (&raw mut usage).cast::<libc::rusage_info_t>();
    match unsafe { libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V1, into) } {
        0 => Ok((
            usage.ri_user_time + usage.ri_system_time,
            usage.ri_child_user_time + usage.ri_child_system_time,
        )),
        _ => Err(std::io::Error::last_os_error().raw_os_error()),
    }
}

/// Nanoseconds are ticks times the first over the second.
#[expect(
    deprecated,
    reason = "mach host, task, and timebase symbols are deprecated in libc"
)]
fn timebase() -> (u64, u64) {
    let mut base = libc::mach_timebase_info { numer: 0, denom: 0 };
    unsafe { libc::mach_timebase_info(&raw mut base) };
    (u64::from(base.numer), u64::from(base.denom))
}

fn pid_info<T>(pid: i32, flavor: c_int) -> Option<T> {
    let mut info: T = unsafe { std::mem::zeroed() };
    let size = size_of::<T>() as c_int;
    let into = (&raw mut info).cast::<c_void>();
    (unsafe { libc::proc_pidinfo(pid, flavor, 0, into, size) } == size).then_some(info)
}

pub fn started_at(_: &Fs, pid: i32) -> Result<SystemTime, String> {
    match kinfo(pid) {
        Ok(proc) if proc.pid() == pid => Ok(started(&proc)),
        _ => Err("sysctl kern.proc.pid found no process".into()),
    }
}

fn started(proc: &Kinfo) -> SystemTime {
    let (seconds, micros) = proc.started();
    let since = Duration::from_secs(seconds.unsigned_abs());
    UNIX_EPOCH + since + Duration::from_micros(u64::from(micros.unsigned_abs()))
}

pub fn process_command(_: &Fs, pid: i32) -> Result<Vec<String>, String> {
    let mut arguments = Arguments::new().ok_or("sysctl kern.argmax failed")?;
    arguments.of(pid).map_err(|err| os_error(&err))
}

fn own_pids() -> Option<Vec<libc::pid_t>> {
    let own = unsafe { libc::getuid() };
    let list = |into: *mut c_void, size: c_int| unsafe {
        libc::proc_listpids(PROC_UID_ONLY, own, into, size)
    };
    for _ in 0..8 {
        let size = usize::try_from(list(ptr::null_mut(), 0)).ok()?;
        if size == 0 {
            return None;
        }
        let mut pids = vec![0; (size + size / 8) / size_of::<libc::pid_t>()];
        let room = pids.len() * size_of::<libc::pid_t>();
        let got = usize::try_from(list(pids.as_mut_ptr().cast(), room as c_int)).ok()?;
        if got == 0 {
            return None;
        }
        if got < room {
            pids.truncate(got / size_of::<libc::pid_t>());
            return Some(pids);
        }
    }
    None
}

fn open_files(pid: i32) -> Vec<libc::proc_fdinfo> {
    let list = |into: *mut c_void, size: c_int| unsafe {
        libc::proc_pidinfo(pid, libc::PROC_PIDLISTFDS, 0, into, size)
    };
    let one = size_of::<libc::proc_fdinfo>();
    let size = list(ptr::null_mut(), 0);
    if size <= 0 {
        return Vec::new();
    }
    let mut fds: Vec<libc::proc_fdinfo> = Vec::with_capacity(size as usize / one + 16);
    let room = fds.capacity() * one;
    let got = list(fds.as_mut_ptr().cast(), room as c_int);
    unsafe { fds.set_len(usize::try_from(got).unwrap_or_default() / one) };
    fds
}

/// struct vnode_fdinfowithpath of sys/proc_info.h, which libc does not declare.
#[repr(C)]
struct FileInfo {
    flags: u32,
    status: u32,
    offset: i64,
    kind: i32,
    guard: u32,
    vnode: libc::vnode_info_path,
}

fn path_of(vnode: &libc::vnode_info_path) -> String {
    text(
        &vnode
            .vip_path
            .as_flattened()
            .iter()
            .map(|c| *c as u8)
            .collect::<Vec<_>>(),
    )
}

fn open_path(pid: i32, fd: &libc::proc_fdinfo) -> Option<String> {
    if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
        return None;
    }
    let mut info: FileInfo = unsafe { std::mem::zeroed() };
    let size = size_of::<FileInfo>() as c_int;
    let into = (&raw mut info).cast();
    let got = unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDVNODEPATHINFO, into, size) };
    (got == size).then(|| path_of(&info.vnode))
}

pub fn process_paths(_: &Fs) -> Result<Vec<ProcessPaths>, String> {
    let mut name: [c_char; PATH_BYTES] = [0; PATH_BYTES];
    let mut out = Vec::new();
    for pid in own_pids().ok_or("proc_listpids failed")? {
        if pid <= 0 {
            continue;
        }
        let mut entry = ProcessPaths {
            pid,
            ..ProcessPaths::default()
        };
        let into = name.as_mut_ptr().cast();
        if unsafe { libc::proc_name(pid, into, PATH_BYTES as c_uint) } > 0 {
            entry.name = chars(name.as_ptr());
        }
        let folders = pid_info::<libc::proc_vnodepathinfo>(pid, libc::PROC_PIDVNODEPATHINFO);
        entry.paths.extend(folders.map(|at| path_of(&at.pvi_cdir)));
        let open = open_files(pid);
        entry
            .paths
            .extend(open.iter().filter_map(|fd| open_path(pid, fd)));
        out.push(entry);
    }
    Ok(out)
}
