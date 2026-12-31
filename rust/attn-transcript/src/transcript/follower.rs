use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};

use attn_rt::files::Fs;

use super::events::{
    Fingerprint, Position, decode_event_cursor, decode_event_record, previous_normalized_event,
    starts_a_line,
};
use super::lines::{next_line, open, trim};
use super::{Error, Event, Format, TokenUsage, UsageExtractor};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FollowRecord {
    pub raw: Vec<u8>,
    pub events: Vec<Event>,
    pub usage: Option<TokenUsage>,
}

/// What a read added. Go also lists the events and the usage of all records, which these walk.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FollowBatch {
    pub records: Vec<FollowRecord>,
}

impl FollowBatch {
    pub fn events(&self) -> impl Iterator<Item = &Event> {
        self.records.iter().flat_map(|record| &record.events)
    }

    pub fn usage(&self) -> impl Iterator<Item = &TokenUsage> {
        self.records
            .iter()
            .filter_map(|record| record.usage.as_ref())
    }
}

/// Reads a transcript as it grows, one complete line at a time.
#[derive(Debug)]
pub struct Follower {
    path: String,
    format: Format,
    offset: u64,
    fingerprint: Option<Fingerprint>,
    previous_event: Option<Event>,
    usage: UsageExtractor,
    context_read: bool,
}

impl Follower {
    pub fn new(fs: &Fs, path: &str, format: Format, start_offset: u64) -> Result<Follower, Error> {
        let file = open(fs, path)?;
        Follower::at(&file, path, format, start_offset)
    }

    fn at(file: &File, path: &str, format: Format, offset: u64) -> Result<Follower, Error> {
        Ok(Follower {
            path: path.into(),
            format,
            offset: offset.min(file.metadata()?.len()),
            fingerprint: Fingerprint::of(file)?,
            previous_event: None,
            usage: UsageExtractor::new(format),
            context_read: false,
        })
    }

    pub fn after_cursor(
        fs: &Fs,
        path: &str,
        format: Format,
        cursor: &str,
    ) -> Result<Follower, Error> {
        if cursor.trim().is_empty() {
            return Follower::new(fs, path, format, 0);
        }
        let (named, offset) = match decode_event_cursor(cursor) {
            Some((named, Position { offset, event: 0 })) => (named, offset),
            _ => return Err(Error::InvalidCursor),
        };
        let file = open(fs, path)?;
        if offset > file.metadata()?.len() {
            return Err(Error::CursorPastEnd);
        }
        if Fingerprint::of(&file)? != Some(named) {
            return Err(Error::CursorMismatch);
        }
        if !starts_a_line(&file, offset) {
            return Err(Error::InvalidCursor);
        }
        Follower::at(&file, path, format, offset)
    }

    /// Empty before the first line is complete.
    pub fn cursor(&self) -> String {
        let fingerprint = self.fingerprint.as_ref();
        fingerprint.map_or_else(String::new, |fingerprint| {
            fingerprint.cursor(self.offset, 0)
        })
    }

    pub fn read(&mut self, fs: &Fs) -> Result<FollowBatch, Error> {
        let mut file = &open(fs, &self.path)?;
        if file.metadata()?.len() < self.offset {
            return Err(Error::CursorPastEnd);
        }
        let mut batch = FollowBatch::default();
        let Some(fingerprint) = Fingerprint::of(file)? else {
            return Ok(batch);
        };
        if *self.fingerprint.get_or_insert_with(|| fingerprint.clone()) != fingerprint {
            return Err(Error::CursorMismatch);
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file);
        loop {
            let record = next_line(&mut reader)?;
            if !record.ends_with(b"\n") {
                return Ok(batch);
            }
            if !self.context_read {
                self.read_context_before(file)?;
            }
            let raw = trim(&record);
            let mut events = decode_event_record(self.format, raw, &mut self.previous_event);
            for (at, event) in events.iter_mut().enumerate() {
                event.cursor = fingerprint.cursor(self.offset, at + 1);
            }
            let usage = self.usage.observe(raw, &fingerprint.cursor(self.offset, 0));
            self.offset += record.len() as u64;
            batch.records.push(FollowRecord {
                raw: raw.to_vec(),
                events,
                usage,
            });
        }
    }

    fn read_context_before(&mut self, file: &File) -> std::io::Result<()> {
        let previous = previous_normalized_event(file, self.format, self.offset, false)?;
        self.usage.seed_codex_usage_before(file, self.offset)?;
        self.previous_event = previous;
        self.context_read = true;
        Ok(())
    }
}
