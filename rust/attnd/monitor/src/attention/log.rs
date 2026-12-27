//! The file of what the supervisor decided, a line for each entry. A restart reads back from it what still waits.

use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use attn_harness::attention::LogEntry;
use attn_rt::files::Fs;
use attn_rt::{files, golang};

// A verdict line holds the facts and at most 4,000 characters of the last message; 1 MiB is a tripwire
// past any real line.
const LINE_LIMIT: usize = 1 << 20;

// About 65 verdicts a day (F16 on s-4kr3bn). The shadow week measures the real size; past 256 MiB the log
// moves to attention-decisions.jsonl.1 and starts again.
const TRIPWIRE: u64 = 256 << 20;

pub(super) fn append(fs: &Fs, path: &Path, entry: &LogEntry) -> Result<(), String> {
    let mut line = golang::json(entry).map_err(|err| err.to_string())?;
    line.push('\n');
    let mut how = OpenOptions::new();
    how.create(true).append(true).mode(0o600);
    let mut file = fs.open(&how, path).map_err(|err| err.to_string())?;
    let written = file.write_all(line.as_bytes());
    let closed = files::close(file);
    written.and(closed).map_err(|err| err.to_string())
}

/// The entries that the file has, and what to tell the daemon's log. A line that is no entry is passed over.
pub(super) fn read(fs: &Fs, path: &Path) -> (Vec<LogEntry>, Vec<String>) {
    let mut told = Vec::new();
    let size = fs.metadata(path).map_or(0, |info| info.len());
    if size > TRIPWIRE {
        let moved = format!("{}.1", path.display());
        told.push(format!("attention: decision log reached {size} bytes, past its {TRIPWIRE} byte tripwire; moving it to {moved}"));
        if let Err(err) = fs.rename(path, &moved) {
            told.push(format!("attention: decision log: {err}"));
        }
    }
    let file = match fs.open(OpenOptions::new().read(true), path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return (Vec::new(), told),
        Err(err) => {
            told.push(format!("attention: decision log: {err}"));
            return (Vec::new(), told);
        }
    };
    let (mut entries, mut lines, mut line) = (Vec::new(), BufReader::new(file), Vec::new());
    loop {
        line.clear();
        match lines
            .by_ref()
            .take(LINE_LIMIT as u64)
            .read_until(b'\n', &mut line)
        {
            Ok(0) => break,
            Ok(read) if read == LINE_LIMIT && line.last() != Some(&b'\n') => {
                told.push("attention: decision log: bufio.Scanner: token too long".into());
                break;
            }
            Ok(_) => entries.extend(serde_json::from_str(&golang::tolerant_json(&line)).ok()),
            Err(err) => {
                told.push(format!("attention: decision log: {err}"));
                break;
            }
        }
    }
    (entries, told)
}
