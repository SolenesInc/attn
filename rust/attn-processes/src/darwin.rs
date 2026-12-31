use std::ffi::{CStr, c_int, c_uint, c_void};
use std::io::{Error, Result};
use std::ptr;

// kern.maxproc is 8000 on the Mac this was measured on, with 1021 running.
const MAX_PROCESSES: usize = 16384;
const PROC_PIDFDVNODEPATHINFO: c_int = 2;

/// # Safety
///
/// `into` is null, or takes `size` bytes.
pub unsafe fn sysctl(mib: &mut [c_int], into: *mut c_void, size: &mut usize) -> Result<()> {
    let count = mib.len() as c_uint;
    let done = unsafe { libc::sysctl(mib.as_mut_ptr(), count, into, size, ptr::null_mut(), 0) };
    if done == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

pub fn listed(list: impl FnOnce(*mut c_void, c_int) -> c_int) -> Vec<i32> {
    let mut pids = vec![0; MAX_PROCESSES];
    let bytes = (MAX_PROCESSES * size_of::<i32>()) as c_int;
    let count = list(pids.as_mut_ptr().cast(), bytes);
    pids.truncate(usize::try_from(count).unwrap_or_default());
    pids
}

fn args_max() -> Option<usize> {
    let mut max: c_int = 0;
    let mut size = size_of::<c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    unsafe { sysctl(&mut mib, (&raw mut max).cast(), &mut size) }.ok()?;
    usize::try_from(max).ok().filter(|max| *max > 0)
}

/// Reads the arguments of one process after another into one buffer.
pub struct Arguments(Vec<u8>);

impl Arguments {
    pub fn new() -> Option<Arguments> {
        args_max().map(|max| Arguments(vec![0; max]))
    }

    /// KERN_PROCARGS2: argc as an int, the executable's path, padding zeros, then argc arguments.
    pub fn of(&mut self, pid: i32) -> Result<Vec<String>> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size = self.0.len();
        unsafe { sysctl(&mut mib, self.0.as_mut_ptr().cast(), &mut size) }?;
        let raw = &self.0[..size.min(self.0.len())];
        let Some((argc, rest)) = raw.split_first_chunk() else {
            return Err(Error::other("short kern.procargs2"));
        };
        let argc = usize::try_from(i32::from_ne_bytes(*argc)).unwrap_or_default();
        let Some(end) = rest.iter().position(|b| *b == 0) else {
            return Err(Error::other("kern.procargs2 has no executable path"));
        };
        let padding = rest[end..].iter().take_while(|b| **b == 0).count();
        let mut rest = &rest[end + padding..];
        let mut args = Vec::new();
        while args.len() < argc && !rest.is_empty() {
            let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
            args.push(String::from_utf8_lossy(&rest[..end]).into_owned());
            rest = &rest[(end + 1).min(rest.len())..];
        }
        Ok(args)
    }
}

pub fn children(app: i32) -> Vec<i32> {
    listed(|into, bytes| unsafe { libc::proc_listchildpids(app, into, bytes) })
}

pub fn child_arguments(app: i32) -> Vec<(i32, Vec<String>)> {
    let Some(mut arguments) = Arguments::new() else {
        return Vec::new();
    };
    children(app)
        .into_iter()
        .filter_map(|pid| Some((pid, arguments.of(pid).ok()?)))
        .collect()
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

pub fn vnode_path(vnode: &libc::vnode_info_path) -> String {
    let path = vnode.vip_path.as_flattened();
    let path = path.iter().map(|c| *c as u8).collect::<Vec<_>>();
    CStr::from_bytes_until_nul(&path)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn open_descriptors(pid: i32) -> Vec<libc::proc_fdinfo> {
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

fn open_path(pid: i32, fd: &libc::proc_fdinfo) -> Option<String> {
    if fd.proc_fdtype != libc::PROX_FDTYPE_VNODE as u32 {
        return None;
    }
    let mut info: FileInfo = unsafe { std::mem::zeroed() };
    let size = size_of::<FileInfo>() as c_int;
    let into = (&raw mut info).cast();
    let got = unsafe { libc::proc_pidfdinfo(pid, fd.proc_fd, PROC_PIDFDVNODEPATHINFO, into, size) };
    (got == size).then(|| vnode_path(&info.vnode))
}

/// The paths of the files a process holds open.
pub fn open_files(pid: i32) -> impl Iterator<Item = String> {
    let open = open_descriptors(pid);
    open.into_iter().filter_map(move |fd| open_path(pid, &fd))
}
