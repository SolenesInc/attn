//! What macOS answers about processes and itself, for the modules that ask it.

use std::ffi::{CStr, c_char, c_int, c_uint, c_void};
use std::io::{Error, Result};
use std::ptr;

const KINFO_BYTES: usize = 648;
const ZOMBIE: u8 = 5;

/// struct kinfo_proc of sys/sysctl.h, which libc does not declare. The offsets are those of a 64-bit process.
#[derive(Clone)]
#[repr(C, align(8))]
pub struct Kinfo([u8; KINFO_BYTES]);

impl Kinfo {
    fn at<const N: usize>(&self, offset: usize) -> [u8; N] {
        let mut field = [0; N];
        field.copy_from_slice(&self.0[offset..offset + N]);
        field
    }

    /// Seconds since 1970, and the microseconds past them.
    pub fn started(&self) -> (i64, i32) {
        let (seconds, micros) = (self.at(0), self.at(8));
        (i64::from_ne_bytes(seconds), i32::from_ne_bytes(micros))
    }

    pub fn is_zombie(&self) -> bool {
        self.0[36] == ZOMBIE
    }

    pub fn pid(&self) -> i32 {
        i32::from_ne_bytes(self.at(40))
    }

    pub fn name(&self) -> String {
        text(&self.0[243..260])
    }

    pub fn uid(&self) -> u32 {
        u32::from_ne_bytes(self.at(420))
    }

    pub fn parent(&self) -> i32 {
        i32::from_ne_bytes(self.at(560))
    }
}

/// The bytes before the first zero.
pub fn text(raw: &[u8]) -> String {
    let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
    attn_rt::golang::tolerant_text(&raw[..end]).into_owned()
}

pub fn chars(raw: *const c_char) -> String {
    let raw = unsafe { CStr::from_ptr(raw) };
    attn_rt::golang::tolerant_text(raw.to_bytes()).into_owned()
}

fn sysctl(mib: &mut [c_int], into: *mut c_void, size: &mut usize) -> Result<()> {
    let count = mib.len() as c_uint;
    let done = unsafe { libc::sysctl(mib.as_mut_ptr(), count, into, size, ptr::null_mut(), 0) };
    if done == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

pub fn kinfo(pid: i32) -> Result<Kinfo> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    let mut proc = Kinfo([0; KINFO_BYTES]);
    let mut size = KINFO_BYTES;
    sysctl(&mut mib, (&raw mut proc).cast(), &mut size)?;
    if size != KINFO_BYTES {
        return Err(Error::from_raw_os_error(libc::EIO));
    }
    Ok(proc)
}

/// Every process, as ps lists them. The list can grow between the question of its size and the read, so a buffer that
/// came out too small is asked for again.
pub fn kinfo_all() -> Option<Vec<Kinfo>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0];
    for _ in 0..8 {
        let mut size = 0;
        sysctl(&mut mib, ptr::null_mut(), &mut size).ok()?;
        size += size / 8;
        let mut procs = vec![Kinfo([0; KINFO_BYTES]); size / KINFO_BYTES];
        size = procs.len() * KINFO_BYTES;
        match sysctl(&mut mib, procs.as_mut_ptr().cast(), &mut size) {
            Ok(()) => {
                procs.truncate(size / KINFO_BYTES);
                return Some(procs);
            }
            Err(err) if err.raw_os_error() == Some(libc::ENOMEM) => {}
            Err(_) => return None,
        }
    }
    None
}

fn args_max() -> Option<usize> {
    let mut max: c_int = 0;
    let mut size = size_of::<c_int>();
    let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
    sysctl(&mut mib, (&raw mut max).cast(), &mut size).ok()?;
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
        sysctl(&mut mib, self.0.as_mut_ptr().cast(), &mut size)?;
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
            args.push(text(&rest[..end]));
            rest = &rest[(end + 1).min(rest.len())..];
        }
        Ok(args)
    }
}

/// A number that the system keeps under a name, such as `hw.memsize`.
pub fn number<T: Default>(name: &CStr) -> std::result::Result<T, String> {
    let mut value = T::default();
    let mut size = size_of::<T>();
    let into = (&raw mut value).cast();
    let done = unsafe { libc::sysctlbyname(name.as_ptr(), into, &mut size, ptr::null_mut(), 0) };
    let failed = |err: &Error| {
        let why = attn_rt::golang::text::os_error(err);
        format!("sysctl {}: {why}", name.to_string_lossy())
    };
    if done != 0 {
        return Err(failed(&Error::last_os_error()));
    }
    if size != size_of::<T>() {
        return Err(failed(&Error::from_raw_os_error(libc::EIO)));
    }
    Ok(value)
}
