use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Result, Seek, SeekFrom};
use std::os::unix::fs::FileExt;

use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;

const CHUNK: u64 = 4096;
const REVERSE_READ_CHUNK: usize = 64 << 10;

pub fn open(fs: &Fs, path: &str) -> std::result::Result<File, PathError> {
    fs.open(OpenOptions::new().read(true), path)
        .map_err(|err| PathError::new("open", path, err))
}

/// Go's bytes.TrimSpace.
pub fn trim(raw: &[u8]) -> &[u8] {
    let mut chunks = raw.utf8_chunks();
    let Some(first) = chunks.next() else {
        return raw;
    };
    let before = first.valid().len() - first.valid().trim_start().len();
    let last = chunks.last().unwrap_or(first);
    let after = match last.invalid() {
        [] => last.valid().len() - last.valid().trim_end().len(),
        _ => 0,
    };
    raw.get(before..raw.len() - after).unwrap_or_default()
}

/// The next line with its newline, or what a cut file ends with, or nothing at the end.
pub fn next_line(reader: &mut impl BufRead) -> Result<Vec<u8>> {
    let mut line = Vec::new();
    reader.read_until(b'\n', &mut line)?;
    Ok(line)
}

pub fn first_line(mut file: &File) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(0))?;
    next_line(&mut BufReader::new(file))
}

pub fn first_line_within(file: &File, limit: u64) -> Result<Vec<u8>> {
    next_line(&mut BufReader::new(file.take(limit)))
}

pub fn each_line(file: &File, mut visit: impl FnMut(&[u8])) -> Result<()> {
    let mut reader = BufReader::new(file);
    loop {
        let line = next_line(&mut reader)?;
        if line.is_empty() {
            return Ok(());
        }
        let line = trim(&line);
        if !line.is_empty() {
            visit(line);
        }
    }
}

/// Visits the lines from the last to the first, until a visit answers true. Each read is at least as long as the piece of
/// a line it adds to, so a line of any length is copied a few times at most.
pub fn each_line_reverse(file: &File, mut visit: impl FnMut(&[u8]) -> bool) -> Result<()> {
    let mut position = file.metadata()?.len();
    let mut tail = Vec::new();
    loop {
        if position > 0 {
            let more = (REVERSE_READ_CHUNK.max(tail.len()) as u64).min(position);
            position -= more;
            let mut read = vec![0; more as usize];
            let there = read_up_to(file, &mut read, position)?;
            if there < read.len() {
                read.truncate(there);
                tail.clear();
            }
            read.append(&mut tail);
            tail = read;
        }
        while let Some(newline) = last_newline(&tail) {
            let line = trim(&tail[newline + 1..]);
            if !line.is_empty() && visit(line) {
                return Ok(());
            }
            tail.truncate(newline);
        }
        if position == 0 {
            let line = trim(&tail);
            if !line.is_empty() {
                visit(line);
            }
            return Ok(());
        }
    }
}

/// Fills `into` from `position` on, as far as the file goes, and answers how many bytes it holds.
fn read_up_to(file: &File, into: &mut [u8], position: u64) -> Result<usize> {
    let mut filled = 0;
    while filled < into.len() {
        match file.read_at(&mut into[filled..], position + filled as u64) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(err) if err.kind() == ErrorKind::Interrupted => {}
            Err(err) => return Err(err),
        }
    }
    Ok(filled)
}

pub fn last_newline(bytes: &[u8]) -> Option<usize> {
    bytes.iter().rposition(|byte| *byte == b'\n')
}

pub fn read_range(file: &File, from: u64, to: u64) -> Result<Vec<u8>> {
    let mut read = vec![0; (to - from) as usize];
    file.read_exact_at(&mut read, from)?;
    Ok(read)
}

/// Where the line that holds the byte before `end` starts.
pub fn line_start(file: &File, end: u64) -> Result<u64> {
    let mut search_end = end;
    while search_end > 0 {
        let search_start = search_end.saturating_sub(CHUNK);
        if let Some(newline) = last_newline(&read_range(file, search_start, search_end)?) {
            return Ok(search_start + newline as u64 + 1);
        }
        search_end = search_start;
    }
    Ok(0)
}

/// The line that ends before `before`, and where it starts.
pub fn previous_complete_line(file: &File, before: u64) -> Result<Option<(Vec<u8>, u64)>> {
    let mut end = before;
    if read_range(file, end - 1, end)? == b"\n" {
        end -= 1;
    }
    if end == 0 {
        return Ok(None);
    }
    let start = line_start(file, end)?;
    Ok(Some((read_range(file, start, end)?, start)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_cut_short_while_it_is_read_backwards_gives_only_what_it_still_holds() {
        let path = tempfile::NamedTempFile::new().unwrap();
        let line = format!("{}\n", "x".repeat(999));
        let whole = line.repeat(3 * REVERSE_READ_CHUNK / line.len());
        path.as_file().write_all_at(whole.as_bytes(), 0).unwrap();
        let mut read = Vec::new();
        each_line_reverse(path.as_file(), |line| {
            path.as_file().set_len(1500).unwrap();
            read.push(line.to_vec());
            false
        })
        .unwrap();
        assert!(read.iter().flatten().all(|byte| *byte == b'x'));
        assert_eq!(read[read.len() - 2].len(), 500);
        assert_eq!(read[read.len() - 1].len(), 999);
    }
}
