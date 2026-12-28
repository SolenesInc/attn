use std::cmp::Reverse;
use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::url::path_unescape;

use super::layout::{below_root, is_note_ext};
use super::{Store, tree};
use crate::fsdoc;

pub const MOST_IN_A_FOLDER: usize = 1000;
pub const MOST_NOTES: usize = 50;

/// A Notebook for somebody who only reads it: nothing hidden, nothing that leads out of it.
pub struct Shelf {
    files: fsdoc::Store,
    notes: Store,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shelved {
    pub path: String,
    pub is_folder: bool,
    pub title: String,
    pub changed: Option<SystemTime>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub entries: Vec<Shelved>,
    /// Whether entries were left out.
    pub more: bool,
}

impl Shelf {
    pub fn new(files: fsdoc::Store) -> Shelf {
        let notes = Store::new(files.root());
        Shelf { files, notes }
    }

    pub fn folder(&self, fs: &Fs, folder: &str) -> Result<Found, String> {
        let missing = || format!("There is no folder {folder} in this Notebook now.");
        let hidden = |path: &str| !path.is_empty() && self.is_hidden(fs, path);
        if hidden(&below_root(folder)) {
            return Err(missing());
        }
        let listed = self.files.list(fs, folder).map_err(|_| missing())?;
        let entries = listed.into_iter().filter_map(|entry| {
            if !entry.is_dir {
                return self.shelved(fs, &entry.path);
            }
            Some(Shelved {
                path: entry.path,
                is_folder: true,
                title: String::new(),
                changed: None,
            })
        });
        let mut entries: Vec<Shelved> = entries.take(MOST_IN_A_FOLDER + 1).collect();
        let more = entries.len() > MOST_IN_A_FOLDER;
        entries.truncate(MOST_IN_A_FOLDER);
        Ok(Found { entries, more })
    }

    /// The notes that hold every one of the words, or without words all of them, the latest changed first.
    pub fn notes(&self, fs: &Fs, words: &str) -> Result<Found, String> {
        let words = to_lower(words);
        let words: Vec<&str> = words.split_whitespace().collect();
        let holds = |text: &str| {
            let text = to_lower(text);
            words.iter().all(|word| text.contains(word))
        };
        let mut found = Vec::new();
        for (path, changed) in self.note_files(fs)? {
            let title = match words.is_empty() {
                true => String::new(),
                false => self.title(fs, &path),
            };
            if holds(&format!("{path} {title}")) {
                let elsewhere = !holds(&format!("{} {title}", filepath::base(&path)));
                found.push((elsewhere, Reverse(changed), path));
            }
        }
        found.sort();
        let shown = found
            .into_iter()
            .filter_map(|(_, _, path)| self.shelved(fs, &path));
        let mut entries: Vec<Shelved> = shown.take(MOST_NOTES + 1).collect();
        let more = entries.len() > MOST_NOTES;
        entries.truncate(MOST_NOTES);
        Ok(Found { entries, more })
    }

    /// The path of a file that may be read.
    pub fn file(&self, fs: &Fs, path: &str) -> Result<String, String> {
        let path = below_root(path);
        match self.shows(fs, &path) {
            true => Ok(path),
            false => Err(format!(
                "There is no {path} in this Notebook now. It may have been moved, renamed or deleted."
            )),
        }
    }

    /// The path of the file that a link in a note leads to.
    pub fn linked(&self, fs: &Fs, note: &str, link: &str) -> Result<String, String> {
        let note = below_root(note);
        let link = link.trim();
        let cut = link.split(['#', '?']).next().unwrap_or_default();
        if cut.is_empty() {
            return self.file(fs, &note);
        }
        let from_note = |link: &str| match link.starts_with('/') {
            true => below_root(link),
            false => below_root(&format!("{}/{link}", filepath::dir(&note))),
        };
        let written = from_note(cut);
        if !self.shows(fs, &written)
            && let Ok(decoded) = path_unescape(cut)
        {
            let decoded = from_note(&String::from_utf8_lossy(&decoded));
            if self.shows(fs, &decoded) {
                return Ok(decoded);
            }
        }
        self.file(fs, &written)
    }

    fn note_files(&self, fs: &Fs) -> Result<Vec<(String, SystemTime)>, String> {
        let root = self.root(fs);
        let mut found = Vec::new();
        let walked = tree::walk(fs, &root, &mut |seen| {
            let name = filepath::base(seen.path);
            if seen.is_dir || name.starts_with('.') || !is_note_ext(name) {
                return;
            }
            let info = fs.symlink_metadata(seen.path);
            if let (Ok(path), Ok(info)) = (filepath::rel(&root, seen.path), info) {
                found.push((path, info.modified().unwrap_or(SystemTime::UNIX_EPOCH)));
            }
        });
        walked.map_err(|err| err.to_string())?;
        Ok(found)
    }

    fn shelved(&self, fs: &Fs, path: &str) -> Option<Shelved> {
        if self.is_hidden(fs, path) {
            return None;
        }
        let (_, info) = self.files.file(fs, path).ok()?;
        Some(Shelved {
            title: self.title(fs, path),
            path: path.to_owned(),
            is_folder: false,
            changed: info.modified().ok(),
        })
    }

    fn title(&self, fs: &Fs, path: &str) -> String {
        let root = self.root(fs);
        let note = self.notes.note(fs, &root, &filepath::join(&[&root, path]));
        note.map(|note| note.title).unwrap_or_default()
    }

    fn shows(&self, fs: &Fs, path: &str) -> bool {
        !path.is_empty() && !self.is_hidden(fs, path) && self.files.file(fs, path).is_ok()
    }

    /// Whether the path, or the place that its folders lead to, is hidden.
    fn is_hidden(&self, fs: &Fs, path: &str) -> bool {
        let is_dotted = |path: &str| path.split('/').any(|part| part.starts_with('.'));
        let root = self.root(fs);
        let resolved = filepath::eval_symlinks(fs, &filepath::join(&[&root, path]));
        let resolved = resolved.ok().and_then(|at| filepath::rel(&root, &at).ok());
        is_dotted(path) || resolved.is_none_or(|at| at != "." && is_dotted(&at))
    }

    fn root(&self, fs: &Fs) -> String {
        let root = self.files.root();
        filepath::eval_symlinks(fs, root).unwrap_or_else(|_| root.to_owned())
    }
}
