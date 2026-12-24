use std::sync::Arc;

use attn_rt::files::Fs;
use attn_rt::golang::{filepath, quote, rfc3339};
use parking_lot::Mutex;

use crate::disk::{self, Mode, is_missing};
use crate::notebook::{below_root, ensure_within_resolved_root, hash};

/// Past every source written by hand: of 98,244 text and code files in 2026-12's checkouts the largest such file is
/// 1.66 MB, and the 14 over 2 MiB are generated or bundled.
pub const MAX_FILE_SIZE: u64 = 2 << 20;

type Refuse = Arc<dyn Fn(&Fs, &str) -> Result<(), String> + Send + Sync>;

/// The files below a root. Its copies share the lock that makes a write one step.
#[derive(Clone)]
pub struct Store {
    root: String,
    dot_paths: bool,
    refuse: Option<Refuse>,
    writes: Arc<Mutex<()>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Written {
    Hash(String),
    /// Nothing was written, since the file is not what the writer read. The hash is empty when there is no file.
    Conflict {
        current_hash: String,
    },
}

impl Store {
    pub fn new(root: &str) -> Store {
        let root = match root {
            "" => String::new(),
            root => filepath::clean(root),
        };
        Store {
            root,
            dot_paths: false,
            refuse: None,
            writes: Arc::default(),
        }
    }

    pub fn with_dot_paths(&self) -> Store {
        Store {
            dot_paths: true,
            ..self.clone()
        }
    }

    pub fn refusing(
        &self,
        refuse: impl Fn(&Fs, &str) -> Result<(), String> + Send + Sync + 'static,
    ) -> Store {
        Store {
            refuse: Some(Arc::new(refuse)),
            ..self.clone()
        }
    }

    pub fn root(&self) -> &str {
        &self.root
    }

    pub fn list(&self, fs: &Fs, dir: &str) -> Result<Vec<Entry>, String> {
        let rel = clean_rel(dir, true, self.dot_paths)?;
        let abs = self.abs(fs, &rel)?;
        match disk::stat(fs, &abs) {
            Ok(info) if !info.is_dir() => {
                return Err(format!("fsdoc: {} is not a directory", quote(dir)));
            }
            Ok(_) => {}
            Err(err) if is_missing(&err) && rel.is_empty() => return Ok(Vec::new()),
            Err(err) if is_missing(&err) => return Err(format!("fsdoc: {dir} not found")),
            Err(err) => return Err(err.to_string()),
        }
        let children = disk::read_dir(fs, &abs).map_err(|err| err.to_string())?;
        let mut entries = Vec::new();
        for child in children {
            let name = child.file_name().to_string_lossy().into_owned();
            let child_abs = filepath::join(&[&abs, &name]);
            if name.starts_with('.')
                || self.refused(fs, &child_abs).is_err()
                || ensure_within_resolved_root(fs, &self.root, &child_abs).is_err()
            {
                continue;
            }
            let Ok(info) = fs.symlink_metadata(child.path()) else {
                continue;
            };
            let mut entry = Entry {
                path: name.clone(),
                name,
                is_dir: info.is_dir(),
                ..Entry::default()
            };
            if !rel.is_empty() {
                entry.path = format!("{rel}/{}", entry.name);
            }
            if !entry.is_dir {
                entry.size = info.len();
                entry.modified = info.modified().map(rfc3339).unwrap_or_default();
            }
            entries.push(entry);
        }
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        Ok(entries)
    }

    /// The content and its hash.
    pub fn read(&self, fs: &Fs, path: &str) -> Result<(Vec<u8>, String), String> {
        self.read_with_limit(fs, path, MAX_FILE_SIZE)
    }

    pub fn path(&self, fs: &Fs, path: &str) -> Result<String, String> {
        self.abs(fs, &clean_rel(path, false, self.dot_paths)?)
    }

    pub fn file(&self, fs: &Fs, path: &str) -> Result<(String, std::fs::Metadata), String> {
        let abs = self.path(fs, path)?;
        match disk::lstat(fs, &abs) {
            Ok(info) if !info.is_file() => {
                Err(format!("fsdoc: {} is not a regular file", quote(path)))
            }
            Ok(info) => Ok((abs, info)),
            Err(err) if is_missing(&err) => Err(format!("fsdoc: {path} not found")),
            Err(err) => Err(err.to_string()),
        }
    }

    pub fn read_with_limit(
        &self,
        fs: &Fs,
        path: &str,
        most: u64,
    ) -> Result<(Vec<u8>, String), String> {
        let (abs, info) = self.file(fs, path)?;
        if info.len() > most {
            return Err(format!(
                "fsdoc: {} exceeds {most} byte read cap",
                quote(path)
            ));
        }
        match disk::read(fs, &abs) {
            Ok(content) => {
                let hash = hash(&content);
                Ok((content, hash))
            }
            Err(err) if is_missing(&err) => Err(format!("fsdoc: {path} not found")),
            Err(err) => Err(err.to_string()),
        }
    }

    /// Writes when the file is still what `base_hash` says the writer read. An empty one says there was no file.
    pub fn write(
        &self,
        fs: &Fs,
        path: &str,
        content: &[u8],
        base_hash: &str,
    ) -> Result<Written, String> {
        let abs = self.path(fs, path)?;
        if content.len() as u64 > MAX_FILE_SIZE {
            return Err(format!(
                "fsdoc: content for {} exceeds {MAX_FILE_SIZE} bytes",
                quote(path)
            ));
        }
        let _writes = self.writes.lock();
        match disk::lstat(fs, &abs) {
            Ok(info) if !info.is_file() => {
                return Err(format!("fsdoc: {} is not a regular file", quote(path)));
            }
            Err(err) if !is_missing(&err) => return Err(err.to_string()),
            _ => {}
        }
        let current_hash = match disk::read(fs, &abs) {
            Ok(existing) => hash(&existing),
            Err(err) if is_missing(&err) => String::new(),
            Err(err) => return Err(err.to_string()),
        };
        if current_hash != base_hash {
            return Ok(Written::Conflict { current_hash });
        }
        write_atomic(fs, &abs, content)?;
        Ok(Written::Hash(hash(content)))
    }

    pub fn exists(&self, fs: &Fs, path: &str) -> Result<bool, String> {
        let rel = clean_rel(path, false, self.dot_paths)?;
        if self.refused(fs, &self.joined(&rel)).is_err() {
            return Ok(false);
        }
        match disk::stat(fs, &self.abs(fs, &rel)?) {
            Ok(_) => Ok(true),
            Err(err) if is_missing(&err) => Ok(false),
            Err(err) => Err(err.to_string()),
        }
    }

    fn joined(&self, rel: &str) -> String {
        filepath::join(&[&self.root, rel])
    }

    fn refused(&self, fs: &Fs, abs: &str) -> Result<(), String> {
        self.refuse
            .as_ref()
            .map_or(Ok(()), |refuse| refuse(fs, abs))
    }

    fn abs(&self, fs: &Fs, rel: &str) -> Result<String, String> {
        let abs = self.joined(rel);
        if abs != self.root && !abs.starts_with(&format!("{}/", self.root)) {
            return Err(format!("fsdoc: {} escapes the root", quote(rel)));
        }
        self.refused(fs, &abs)?;
        ensure_within_resolved_root(fs, &self.root, &abs)?;
        Ok(abs)
    }
}

pub fn clean_path(path: &str) -> Result<String, String> {
    clean_rel(path, false, false)
}

fn clean_rel(path: &str, allows_root: bool, dot_paths: bool) -> Result<String, String> {
    let rel = below_root(path.trim());
    if rel.is_empty() && !allows_root {
        return Err(format!("fsdoc: {} is the root, not a file", quote(path)));
    }
    if !dot_paths && rel.split('/').any(|part| part.starts_with('.')) {
        return Err(format!(
            "fsdoc: {} has a dotfile/dotdir segment",
            quote(path)
        ));
    }
    Ok(rel)
}

fn write_atomic(fs: &Fs, path: &str, content: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    filepath::mkdir_all(fs, &filepath::dir(path), 0o755).map_err(|err| err.to_string())?;
    let mode = fs
        .metadata(path)
        .map(|info| info.permissions().mode() & 0o777);
    disk::write_whole(fs, path, content, Mode::Exactly(mode.unwrap_or(0o644)))
}
