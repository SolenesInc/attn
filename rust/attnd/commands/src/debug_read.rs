use std::io::ErrorKind;
use std::time::{Duration, SystemTime};

use attn_rt::golang::regexp;
use attn_rt::golang::text::PathError;
use attn_rt::{gojson, golang};
use serde_json::Value;

use crate::analytics::exit;
use attnd_base::commands::disk;
use attnd_base::commands::output::write_stdout;
use attnd_base::errprintln;

pub fn filter_kind(lines: &mut Vec<Vec<u8>>, kind: &str) {
    lines.retain(|line| {
        let is_wanted = |event: Value| event["kind"] == kind;
        gojson::with_value(&golang::tolerant_json(line), is_wanted) == Some(true)
    });
}

/// The lines of a log, as the bytes they are. A file that cannot be read ends the command.
pub fn read_lines(path: &str) -> Vec<Vec<u8>> {
    let read = disk(|fs| {
        let mut file = fs
            .open(std::fs::OpenOptions::new().read(true), path)
            .map_err(|err| match err.kind() {
                ErrorKind::NotFound => format!("no such file: {path}"),
                _ => PathError::new("open", path, err).to_string(),
            })?;
        let mut content = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut content)
            .map_err(|err| PathError::new("read", path, err).to_string())?;
        Ok(content)
    });
    match read {
        Ok(content) => lines_of(&content),
        Err::<_, String>(err) => {
            errprintln!("{err}");
            exit(1);
        }
    }
}

fn lines_of(content: &[u8]) -> Vec<Vec<u8>> {
    let lines = content.split_inclusive(|byte| *byte == b'\n');
    lines
        .map(|line| {
            let line = line.strip_suffix(b"\n").unwrap_or(line);
            let end = line.iter().rposition(|byte| *byte != b'\r');
            line[..end.map_or(0, |last| last + 1)].to_vec()
        })
        .collect()
}

pub fn print_lines(lines: &[Vec<u8>]) {
    let mut text = lines.join(&b'\n');
    if !lines.is_empty() {
        text.push(b'\n');
    }
    write_stdout(&text);
}

/// The last lines, or all of them when `count` is not above 0.
pub fn tail_lines(lines: &[Vec<u8>], count: i64) -> &[Vec<u8>] {
    let count = usize::try_from(count).unwrap_or(0);
    match count {
        0 => lines,
        _ => &lines[lines.len().saturating_sub(count)..],
    }
}

pub fn grep_lines(command: &str, lines: &mut Vec<Vec<u8>>, pattern: &str) {
    if pattern.is_empty() {
        return;
    }
    let pattern = regexp::compile(pattern).unwrap_or_else(|err| {
        errprintln!("{command}: invalid --grep pattern: {err}");
        exit(2);
    });
    lines.retain(|line| pattern.is_match(golang::tolerant_text(line).as_bytes()));
}

/// The time before which `--since` leaves everything out. None when the flag is not given.
pub fn cutoff(command: &str, since: &str, now: SystemTime) -> Option<SystemTime> {
    if since.is_empty() {
        return None;
    }
    let nanos = golang::parse_duration_nanos(since).unwrap_or_else(|err| {
        errprintln!(
            "{command}: invalid --since duration {}: {err}",
            golang::quote(since)
        );
        exit(2);
    });
    let length = Duration::from_nanos(nanos.unsigned_abs());
    Some(match nanos < 0 {
        true => now + length,
        false => now - length,
    })
}

/// Keeps the lines that a time at or after `cutoff` begins, and those without a time of their own that follow one.
pub fn filter_since(lines: &mut Vec<Vec<u8>>, cutoff: SystemTime) {
    let mut recent = false;
    lines.retain(|line| {
        if let Some(at) = timestamp(line) {
            recent = at >= cutoff;
        }
        recent
    });
}

/// The time of a line such as "[2026-01-02 03:04:05] ...", in the machine's zone.
fn timestamp(line: &[u8]) -> Option<SystemTime> {
    let written = line.strip_prefix(b"[")?.get(..19)?;
    if line.get(20) != Some(&b']') {
        return None;
    }
    golang::parse_local_date_time(std::str::from_utf8(written).ok()?)
}
