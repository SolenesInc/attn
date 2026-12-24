use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Read, Seek, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::sync::Arc;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;

const LOCK_FILE: &str = ".runner.lock";

type Log = Arc<dyn Fn(String) + Send + Sync>;

/// Shows that one runner at a time owns a folder's queue. Dropping it releases it.
pub struct DirLock {
    file: File,
    path: String,
    log: Log,
}

impl DirLock {
    pub fn acquire(fs: &Fs, dir: &str, log: Log) -> Result<DirLock, String> {
        filepath::mkdir_all(fs, dir, 0o755).map_err(|err| err.to_string())?;
        let path = filepath::join(&[dir, LOCK_FILE]);
        let mut how = OpenOptions::new();
        how.create(true).truncate(false).read(true).write(true);
        how.mode(0o644).custom_flags(libc::O_NOFOLLOW);
        let failed = |what: &str, err: &Error| {
            let err = os_error(err);
            format!("{what} runner lock {path}: {err}")
        };
        let mut file = fs.open(&how, &path).map_err(|err| failed("open", &err))?;
        if let Err(err) = flock(&file, libc::LOCK_EX | libc::LOCK_NB) {
            if err.kind() != ErrorKind::WouldBlock {
                return Err(failed("acquire", &err));
            }
            let holder = match holder_pid(&mut file) {
                Some(pid) => format!("held by pid {pid}"),
                None => "holder pid unknown".into(),
            };
            return Err(format!(
                "acquire runner lock {path}: jobs: another runner already owns this store ({holder})"
            ));
        }
        let mut lock = DirLock {
            file,
            path: path.clone(),
            log,
        };
        let file = &mut lock.file;
        file.set_len(0).map_err(|err| failed("truncate", &err))?;
        file.rewind().map_err(|err| failed("seek", &err))?;
        file.write_all(std::process::id().to_string().as_bytes())
            .map_err(|err| failed("write", &err))?;
        file.sync_all().map_err(|err| failed("sync", &err))?;
        Ok(lock)
    }

    pub fn path(&self) -> &str {
        &self.path
    }
}

impl Drop for DirLock {
    fn drop(&mut self) {
        if let Err(err) = flock(&self.file, libc::LOCK_UN) {
            let (path, err) = (&self.path, os_error(&err));
            (self.log)(format!("jobs: unlock runner lock {path}: {err}"));
        }
    }
}

fn flock(file: &File, how: libc::c_int) -> std::io::Result<()> {
    if unsafe { libc::flock(file.as_raw_fd(), how) } == 0 {
        Ok(())
    } else {
        Err(Error::last_os_error())
    }
}

fn holder_pid(file: &mut File) -> Option<u32> {
    let mut text = String::new();
    file.rewind().ok()?;
    file.take(64).read_to_string(&mut text).ok()?;
    text.trim().parse().ok().filter(|pid| *pid > 0)
}
