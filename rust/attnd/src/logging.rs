use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::mpsc;
use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang;
use tokio::sync::oneshot;

// Go's own numbers.
const MAX_LOG_BYTES: u64 = 20 << 20;
const RETAINED_LOG_BYTES: u64 = 5 << 20;

enum Entry {
    Line(String),
    Flush(oneshot::Sender<()>),
}

/// The daemon's log. A thread of its own writes it, so a slow disk holds up nobody who logs.
pub struct LogFile(mpsc::Sender<Entry>);

impl LogFile {
    #[allow(clippy::disallowed_methods)]
    pub fn open(fs: &Fs, path: &Path) -> std::io::Result<LogFile> {
        let file = fs.open(
            OpenOptions::new().create(true).read(true).append(true),
            path,
        )?;
        let (lines, entries) = mpsc::channel();
        std::thread::Builder::new()
            .name("daemon-log".into())
            .spawn(move || serve(file, &entries))?;
        Ok(LogFile(lines))
    }

    pub fn logf(&self, message: &str) {
        let _ = self.0.send(Entry::Line(format!(
            "[{}] INFO: {message}\n",
            golang::log_time(SystemTime::now())
        )));
    }

    pub async fn flush(&self) {
        let (written, flushed) = oneshot::channel();
        if self.0.send(Entry::Flush(written)).is_ok() {
            let _ = flushed.await;
        }
    }
}

fn serve(mut file: File, entries: &mpsc::Receiver<Entry>) {
    let mut size = file.metadata().map_or(0, |info| info.len());
    while let Ok(entry) = entries.recv() {
        match entry {
            Entry::Flush(written) => {
                let _ = written.send(());
            }
            Entry::Line(line) => {
                if file.write_all(line.as_bytes()).is_ok() {
                    size += line.len() as u64;
                }
                if size > MAX_LOG_BYTES {
                    size = keep_tail(&mut file, size).unwrap_or(size);
                }
            }
        }
    }
}

fn keep_tail(file: &mut File, size: u64) -> std::io::Result<u64> {
    let mut tail = Vec::new();
    file.seek(SeekFrom::Start(size.saturating_sub(RETAINED_LOG_BYTES)))?;
    file.read_to_end(&mut tail)?;
    if let Some(newline) = tail.iter().position(|byte| *byte == b'\n') {
        tail.drain(..=newline);
    }
    file.set_len(0)?;
    let marker = format!(
        "[{}] INFO: daemon.log truncated; retained={} previous={size}\n",
        golang::log_time(SystemTime::now()),
        tail.len()
    );
    file.write_all(marker.as_bytes())?;
    file.write_all(&tail)?;
    Ok((marker.len() + tail.len()) as u64)
}
