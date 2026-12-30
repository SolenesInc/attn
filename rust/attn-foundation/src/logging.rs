//! The daemon's log file.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::sync::mpsc;
use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::log_time;
use attn_rt::golang::text::{PathError, os_error};
use tokio::sync::oneshot;

use crate::config::{self, LogLevel};

// Go's own numbers.
const MAX_LOG_BYTES: u64 = 20 << 20;
const RETAINED_LOG_BYTES: u64 = 5 << 20;

enum Entry {
    Line(String),
    Flush(oneshot::Sender<()>),
}

/// A thread of its own writes the file, in the order of the calls, so a slow disk holds up nobody who logs.
pub struct Logger {
    entries: mpsc::Sender<Entry>,
    debug: bool,
}

impl Logger {
    #[expect(
        clippy::disallowed_methods,
        reason = "Logger::open runs on a filesystem worker thread"
    )]
    pub fn open(fs: &Fs, path: &str) -> Result<Logger, String> {
        filepath::mkdir_all(fs, &filepath::dir(path), 0o700).map_err(|err| err.to_string())?;
        let mut how = OpenOptions::new();
        how.create(true).read(true).append(true).mode(0o644);
        let mut file = fs
            .open(&how, path)
            .map_err(|err| PathError::new("open", path, err).to_string())?;
        let kept = keep_tail(&mut file);
        let (entries, waiting) = mpsc::channel();
        std::thread::Builder::new()
            .name("daemon-log".into())
            .spawn(move || serve(file, &waiting))
            .map_err(|err| err.to_string())?;
        let debug = config::debug_level() >= LogLevel::Debug;
        let logger = Logger { entries, debug };
        if let Err(err) = kept {
            let why = os_error(&err);
            logger.error(&format!("daemon.log truncation failed: {why}"));
        }
        Ok(logger)
    }

    fn log(&self, level: &str, message: &str) {
        #[expect(
            clippy::disallowed_methods,
            reason = "the log tells the time of the machine"
        )]
        let mut line = format!("[{}] {level}: {message}", log_time(SystemTime::now()));
        if !line.ends_with('\n') {
            line.push('\n');
        }
        let _ = self.entries.send(Entry::Line(line));
    }

    pub fn info(&self, message: &str) {
        self.log("INFO", message);
    }

    pub fn error(&self, message: &str) {
        self.log("ERROR", message);
    }

    pub fn debug(&self, message: &str) {
        if self.debug {
            self.log("DEBUG", message);
        }
    }

    pub fn debug_enabled(&self) -> bool {
        self.debug
    }

    /// Returns once every line logged before it is in the file. A stop awaits it, because the lines that wait in memory
    /// end with the process.
    pub async fn flush(&self) {
        let (written, flushed) = oneshot::channel();
        if self.entries.send(Entry::Flush(written)).is_ok() {
            let _ = flushed.await;
        }
    }
}

fn serve(mut file: File, entries: &mpsc::Receiver<Entry>) {
    while let Ok(entry) = entries.recv() {
        match entry {
            Entry::Line(line) => {
                let _ = file.write_all(line.as_bytes());
                let _ = keep_tail(&mut file);
            }
            Entry::Flush(written) => {
                let _ = written.send(());
            }
        }
    }
}

/// Cuts a file that grew past its limit to its last lines, under a line that says so.
#[expect(
    clippy::disallowed_methods,
    reason = "the log tells the time of the machine"
)]
fn keep_tail(file: &mut File) -> std::io::Result<()> {
    let size = file.metadata()?.len();
    if size <= MAX_LOG_BYTES {
        return Ok(());
    }
    let mut tail = Vec::new();
    file.seek(SeekFrom::Start(size - RETAINED_LOG_BYTES))?;
    file.take(RETAINED_LOG_BYTES).read_to_end(&mut tail)?;
    if let Some(at) = tail.iter().position(|b| *b == b'\n')
        && at + 1 < tail.len()
    {
        tail.drain(..=at);
    }
    let marker = format!(
        "[{}] INFO: daemon.log truncated; retained={} previous={size}\n",
        log_time(SystemTime::now()),
        tail.len()
    );
    file.set_len(0)?;
    file.write_all(marker.as_bytes())?;
    file.write_all(&tail)
}
