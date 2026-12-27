use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, ErrorKind, Seek, SeekFrom};
use std::os::unix::fs::FileExt;

use attn_harness::Error;
use attn_rt::files::Fs;
use attn_rt::golang::{quote, tolerant_text};

/// Past the longest exit line, "x <13-digit ms> <code>": 28 bytes with a 10-digit code.
const EXIT_LINE_MAX: u64 = 64;

const READ_AT_ONCE: usize = 64 << 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JournalEvent {
    Started { pid: i64 },
    FromAgent { text: Vec<u8>, unterminated: bool },
    ToAgent { seq: i64, text: Vec<u8> },
    Exited { code: i64 },
}

/// A line of an agent's journal, written that many milliseconds after the epoch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JournalLine {
    pub at: i64,
    pub event: JournalEvent,
    /// Where the line ends in the journal.
    pub end: i64,
}

impl JournalLine {
    /// The end of an agent whose host is gone, which wrote none.
    pub(super) fn host_gone(offset: i64) -> JournalLine {
        JournalLine {
            at: 0,
            event: JournalEvent::Exited { code: 0 },
            end: offset,
        }
    }
}

pub fn parse_journal_line(raw: &[u8]) -> Result<JournalLine, String> {
    parse(raw).ok_or_else(|| {
        let start: String = tolerant_text(raw).chars().take(120).collect();
        format!("chat: bad journal line {}", quote(&start))
    })
}

fn parse(raw: &[u8]) -> Option<JournalLine> {
    let [kind, b' ', rest @ ..] = raw else {
        return None;
    };
    let (at, rest) = field(rest)?;
    let event = match kind {
        b'<' | b'u' => JournalEvent::FromAgent {
            text: rest.into(),
            unterminated: *kind == b'u',
        },
        b'>' => {
            let (seq, text) = field(rest)?;
            JournalEvent::ToAgent {
                seq: number(seq)?,
                text: text.into(),
            }
        }
        b's' => JournalEvent::Started { pid: number(rest)? },
        b'x' => JournalEvent::Exited {
            code: number(rest)?,
        },
        _ => return None,
    };
    let at = number(at)?;
    Some(JournalLine { at, event, end: 0 })
}

fn number(digits: &[u8]) -> Option<i64> {
    std::str::from_utf8(digits).ok()?.parse().ok()
}

fn field(line: &[u8]) -> Option<(&[u8], &[u8])> {
    match line.iter().position(|byte| *byte == b' ') {
        Some(space) => Some((&line[..space], &line[space + 1..])),
        None => (!line.is_empty()).then_some((line, &[])),
    }
}

/// The whole lines after that place, at most that many. None when there is no journal.
pub fn read_journal(
    fs: &Fs,
    path: &str,
    from: i64,
    max: usize,
) -> Result<Option<Vec<JournalLine>>, Error> {
    let mut file = match fs.open(OpenOptions::new().read(true), path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        opened => opened?,
    };
    file.seek(SeekFrom::Start(u64::try_from(from)?))?;
    let mut journal = BufReader::with_capacity(READ_AT_ONCE, file);
    let mut lines = Vec::new();
    let mut end = from;
    while lines.len() < max {
        let mut raw = Vec::new();
        journal.read_until(b'\n', &mut raw)?;
        let Some(whole) = raw.strip_suffix(b"\n") else {
            break;
        };
        end += raw.len() as i64;
        let line = parse_journal_line(whole)?;
        lines.push(JournalLine { end, ..line });
    }
    Ok(Some(lines))
}

/// Whether the journal ends with the exit of its agent, whatever the lines before that hold. One that is gone does too.
pub(super) fn has_ended(fs: &Fs, path: &str) -> io::Result<bool> {
    let journal = match fs.open(OpenOptions::new().read(true), path) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(true),
        opened => opened?,
    };
    let length = journal.metadata()?.len();
    is_exit_before(&journal, length)
}

/// Whether the line that ends at that place says that the agent exited.
pub fn exited_at(fs: &Fs, path: &str, offset: i64) -> bool {
    let Ok(offset) = u64::try_from(offset) else {
        return false;
    };
    let journal = fs.open(OpenOptions::new().read(true), path);
    journal.is_ok_and(|journal| is_exit_before(&journal, offset).unwrap_or_default())
}

fn is_exit_before(journal: &File, offset: u64) -> io::Result<bool> {
    let length = offset.min(EXIT_LINE_MAX);
    let mut tail = vec![0; length as usize];
    journal.read_exact_at(&mut tail, offset - length)?;
    let tail = tail.strip_suffix(b"\n").unwrap_or(&tail);
    let last = tail.rsplit(|byte| *byte == b'\n').next().and_then(parse);
    Ok(last.is_some_and(|line| matches!(line.event, JournalEvent::Exited { .. })))
}
