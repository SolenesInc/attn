use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{filepath, quote, rfc3339, tolerant_text};
use parking_lot::Mutex;

use super::layout::{DIR_JOURNAL, clean_path, is_note_ext, scaffold_dirs, scaffold_files};
use super::{Document, Entry, MAX_FILE_SIZE, SelfWrite, hash, links, tree};
use crate::attndoc::{self, ParseOutcome};
use crate::disk::{self, Mode, is_missing};

pub struct Store {
    root: String,
    writes: Mutex<()>,
}

impl Store {
    pub fn new(root: &str) -> Store {
        let root = match root {
            "" => String::new(),
            root => filepath::clean(root),
        };
        Store {
            root,
            writes: Mutex::new(()),
        }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    /// The files it made, also when a later one failed.
    pub fn ensure_scaffold(&self, fs: &Fs) -> (Vec<SelfWrite>, Result<(), String>) {
        let _writes = self.writes.lock();
        let mut created = Vec::new();
        let done = self.make_scaffold(fs, &mut created);
        (created, done)
    }

    fn make_scaffold(&self, fs: &Fs, created: &mut Vec<SelfWrite>) -> Result<(), String> {
        match disk::stat(fs, &self.root) {
            Err(err) if !is_missing(&err) => return Err(err.to_string()),
            _ => {}
        }
        filepath::mkdir_all(fs, &self.root, 0o755)
            .map_err(|err| format!("create notebook root: {err}"))?;
        for dir in scaffold_dirs() {
            let abs = filepath::join(&[&self.root, &dir]);
            ensure_within_resolved_root(fs, &self.root, &abs)?;
            filepath::mkdir_all(fs, &abs, 0o755).map_err(|err| err.to_string())?;
        }
        for (rel, content) in scaffold_files() {
            let abs = filepath::join(&[&self.root, &rel]);
            ensure_within_resolved_root(fs, &self.root, &abs)?;
            match disk::stat(fs, &abs) {
                Ok(_) => continue,
                Err(err) if is_missing(&err) => {}
                Err(err) => return Err(err.to_string()),
            }
            write_note(fs, &abs, content.as_bytes())?;
            created.push(SelfWrite {
                rel,
                hash: hash(content.as_bytes()),
            });
        }
        Ok(())
    }

    /// The journal it wrote, and what that holds now.
    pub fn append_journal(&self, fs: &Fs, date: &str, entry: &str) -> Result<SelfWrite, String> {
        let rel = journal_path(date)?;
        let abs = self.abs(fs, &rel)?;
        let _writes = self.writes.lock();
        let existing = match disk::read(fs, &abs) {
            Ok(existing) => Some(existing),
            Err(err) if is_missing(&err) => None,
            Err(err) => return Err(err.to_string()),
        };
        let journal = appended_journal(existing.as_deref(), date, entry)?;
        write_note(fs, &abs, &journal)?;
        Ok(SelfWrite {
            rel,
            hash: hash(&journal),
        })
    }

    fn notes(&self, fs: &Fs) -> Result<Vec<Entry>, String> {
        let root = filepath::eval_symlinks(fs, &self.root).unwrap_or_else(|_| self.root.clone());
        let mut entries = Vec::new();
        let walked = tree::walk(fs, &root, &mut |seen| {
            if !seen.is_dir
                && let Some(entry) = self.note(fs, &root, seen.path)
            {
                entries.push(entry);
            }
        });
        walked.map_err(|err| err.to_string())?;
        entries.sort_by(|a: &Entry, b| a.path.cmp(&b.path));
        Ok(entries)
    }

    pub(super) fn note(&self, fs: &Fs, root: &str, path: &str) -> Option<Entry> {
        let name = filepath::base(path);
        if name.starts_with('.') || !is_note_ext(name) {
            return None;
        }
        let rel = filepath::rel(root, path).ok()?;
        let info = fs.symlink_metadata(path).ok()?;
        ensure_within_resolved_root(fs, &self.root, path).ok()?;
        let entry = Entry {
            path: rel,
            updated: info.modified().map(rfc3339).unwrap_or_default(),
            size: info.len(),
            ..Entry::default()
        };
        if attndoc::is_attndoc_path(name) {
            let raw = (info.len() <= MAX_FILE_SIZE).then(|| disk::read(fs, path).ok());
            let title = raw
                .flatten()
                .and_then(|raw| match attndoc::parse_file(&raw) {
                    ParseOutcome::Parsed { doc, .. } => Some(attndoc::title(&doc)),
                    ParseOutcome::RawFallback { .. } => None,
                });
            return Some(Entry {
                kind: "attndoc".to_owned(),
                title: title.unwrap_or_default(),
                ..entry
            });
        }
        let raw = disk::read_up_to(fs, path, FRONTMATTER_SCAN_LIMIT).ok()?;
        let doc = Document::parse_permissive(&raw);
        let updated = match doc.updated() {
            "" => entry.updated,
            updated => updated.to_owned(),
        };
        Some(Entry {
            kind: doc.kind().to_owned(),
            title: doc.title(),
            summary: doc.summary().to_owned(),
            updated,
            ..entry
        })
    }

    /// The notes that link to the target.
    pub fn backlinks(&self, fs: &Fs, target: &str) -> Result<Vec<Entry>, String> {
        let wanted = clean_path(target)?;
        let mut entries = self.notes(fs)?;
        entries.retain(|entry| {
            entry.path != wanted
                && entry.size <= MAX_FILE_SIZE
                && self.links_to(fs, &entry.path, &wanted).unwrap_or(false)
        });
        Ok(entries)
    }

    fn links_to(&self, fs: &Fs, note: &str, wanted: &str) -> Option<bool> {
        let content = disk::read(fs, &self.abs(fs, note).ok()?).ok()?;
        let links = if attndoc::is_attndoc_path(note) {
            match attndoc::parse_file(&content) {
                ParseOutcome::Parsed { doc, .. } => attndoc::doc_links(&doc),
                ParseOutcome::RawFallback { .. } => return None,
            }
        } else {
            let body = Document::parse_permissive(&content).body;
            links(&tolerant_text(&body))
        };
        Some(links.iter().any(|link| {
            let path = link.split_once('#').map_or(link.as_str(), |(path, _)| path);
            clean_path(path).is_ok_and(|path| path == wanted)
        }))
    }

    fn abs(&self, fs: &Fs, path: &str) -> Result<String, String> {
        let rel = clean_path(path)?;
        let abs = filepath::join(&[&self.root, &rel]);
        if abs != self.root && !is_below(&abs, &self.root) {
            return Err(format!(
                "notebook: {} escapes the notebook root",
                quote(path)
            ));
        }
        ensure_within_resolved_root(fs, &self.root, &abs)?;
        Ok(abs)
    }
}

const FRONTMATTER_SCAN_LIMIT: u64 = 64 << 10;

fn write_note(fs: &Fs, path: &str, content: &[u8]) -> Result<(), String> {
    filepath::mkdir_all(fs, &filepath::dir(path), 0o755).map_err(|err| err.to_string())?;
    disk::write_whole(fs, path, content, Mode::New(0o644))
}

pub fn journal_path(date: &str) -> Result<String, String> {
    let is_date = date.len() == 10
        && date.bytes().enumerate().all(|(at, b)| match at {
            4 | 7 => b == b'-',
            _ => b.is_ascii_digit(),
        });
    if !is_date {
        return Err(format!(
            "notebook: invalid journal date {} (want YYYY-MM-DD)",
            quote(date)
        ));
    }
    Ok(format!("{DIR_JOURNAL}/{date}.md"))
}

pub fn appended_journal(
    existing: Option<&[u8]>,
    date: &str,
    entry: &str,
) -> Result<Vec<u8>, String> {
    if entry.trim().is_empty() {
        return Err("notebook: empty journal entry".to_owned());
    }
    let mut journal =
        existing.map_or_else(|| Document::new_journal(date), Document::parse_permissive);
    let ends = journal.body.iter().rposition(|&b| b != b'\n');
    journal.body.truncate(ends.map_or(0, |at| at + 1));
    journal
        .body
        .extend(format!("\n\n{}\n", entry.trim_end_matches('\n')).bytes());
    let written = journal.bytes();
    if written.len() as u64 > MAX_FILE_SIZE {
        return Err(format!(
            "notebook: {DIR_JOURNAL}/{date}.md exceeds {MAX_FILE_SIZE} bytes"
        ));
    }
    Ok(written)
}

fn is_below(path: &str, root: &str) -> bool {
    path.strip_prefix(root)
        .is_some_and(|rest| rest.starts_with('/'))
}

/// Refuses a path that a symbolic link leads out of the root. What does not exist yet is judged by the folder above it.
pub fn ensure_within_resolved_root(fs: &Fs, root: &str, abs: &str) -> Result<(), String> {
    let existing = |path: &str| -> Result<Option<String>, PathError> {
        match filepath::eval_symlinks(fs, path) {
            Ok(resolved) => Ok(Some(resolved)),
            Err(err) if is_missing(&err) => Ok(None),
            Err(err) => Err(err),
        }
    };
    let Some(real_root) = existing(root).map_err(|err| err.to_string())? else {
        return Ok(());
    };
    let mut probe = abs.to_owned();
    loop {
        if let Some(resolved) = existing(&probe).map_err(|err| err.to_string())? {
            if resolved == real_root || is_below(&resolved, &real_root) {
                return Ok(());
            }
            return Err(format!(
                "notebook: {} resolves outside the notebook root via a symlink",
                quote(abs)
            ));
        }
        let parent = filepath::dir(&probe);
        if parent == probe {
            return Ok(());
        }
        probe = parent;
    }
}
