use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::sync::Arc;
use std::time::SystemTime;

use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, clean, dir, is_abs, join};
use bstr::ByteSlice;
use tokio::sync::Mutex;

use crate::disk;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checkout {
    pub path: String,
    pub main_repo: String,
    pub origin: String,
    pub other_remotes: Vec<String>,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScanRoot {
    pub path: String,
    pub depth: usize,
}

type Roots = HashMap<ScanRoot, RootIndex>;

/// The checkouts below some folders, kept between scans so that a scan reads only what changed.
#[derive(Default)]
pub struct CloneIndex(Arc<Mutex<Roots>>);

impl CloneIndex {
    /// One scan at a time, as in Go. A scan that waits for another holds no thread, and one that has started ends even when
    /// nobody waits for it.
    pub async fn scan(&self, roots: Vec<ScanRoot>) -> Vec<Checkout> {
        let mut index = self.0.clone().lock_owned().await;
        files::outside(move |fs| scan(fs, &mut index, roots)).await
    }
}

fn scan(fs: &Fs, index: &mut Roots, roots: Vec<ScanRoot>) -> Vec<Checkout> {
    let mut kept = Roots::new();
    let mut by_path = BTreeMap::new();
    for root in roots {
        let root = ScanRoot {
            path: clean(&root.path),
            ..root
        };
        let root_index = kept.entry(root).or_insert_with_key(|root| {
            if let Some(mut known) = index.remove(root) {
                known.revalidate(fs);
                return known;
            }
            let mut fresh = RootIndex {
                depth: root.depth,
                ..RootIndex::default()
            };
            fresh.walk(fs, &root.path, 0);
            fresh
        });
        for (path, state) in &root_index.checkouts {
            by_path.insert(path.clone(), state.checkout.clone());
        }
    }
    *index = kept;
    by_path.into_values().collect()
}

const SKIPPED_FOLDERS: [&str; 5] = ["node_modules", "target", "vendor", "dist", "build"];

#[derive(Default)]
struct RootIndex {
    depth: usize,
    folders: BTreeMap<String, FolderState>,
    checkouts: BTreeMap<String, CheckoutState>,
}

struct FolderState {
    depth: usize,
    modified: Option<SystemTime>,
}

struct CheckoutState {
    checkout: Checkout,
    config: Option<SystemTime>,
    head: Option<SystemTime>,
}

fn below(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder)
        .is_some_and(|rest| rest.starts_with('/'))
}

impl RootIndex {
    fn walk(&mut self, fs: &Fs, folder: &str, depth: usize) {
        let state = FolderState {
            depth,
            modified: modified_at(fs, folder),
        };
        self.folders.insert(folder.into(), state);
        let Ok(entries) = disk::read_dir(fs, folder) else {
            return;
        };
        if entries.iter().any(|entry| entry.file_name() == ".git") {
            self.load(fs, folder);
            return;
        }
        if depth == self.depth {
            return;
        }
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().is_ok_and(|kind| kind.is_dir())
                && !name.starts_with('.')
                && !SKIPPED_FOLDERS.contains(&&name[..])
            {
                self.walk(fs, &join(&[folder, &name]), depth + 1);
            }
        }
    }

    fn revalidate(&mut self, fs: &Fs) {
        let moved: Vec<(String, usize)> = self
            .folders
            .iter()
            .filter(|(path, state)| modified_at(fs, path) != state.modified)
            .map(|(path, state)| (path.clone(), state.depth))
            .collect();
        let mut rewalked: Vec<String> = Vec::new();
        for (path, depth) in moved {
            if rewalked.iter().any(|parent| below(&path, parent)) {
                continue;
            }
            self.folders
                .retain(|folder, _| *folder != path && !below(folder, &path));
            self.checkouts
                .retain(|checkout, _| *checkout != path && !below(checkout, &path));
            self.walk(fs, &path, depth);
            rewalked.push(path);
        }
        let known: Vec<String> = self.checkouts.keys().cloned().collect();
        for path in known {
            let Some(files) = git_files_of(fs, &path) else {
                self.checkouts.remove(&path);
                continue;
            };
            let state = &self.checkouts[&path];
            if modified_at(fs, &files.config) != state.config
                || modified_at(fs, &files.head) != state.head
            {
                self.load(fs, &path);
            }
        }
    }

    fn load(&mut self, fs: &Fs, folder: &str) {
        let Some(files) = git_files_of(fs, folder) else {
            return;
        };
        let (origin, other_remotes) = read_remote_urls(fs, &files.config);
        let state = CheckoutState {
            checkout: Checkout {
                path: folder.into(),
                main_repo: files.main_repo,
                origin,
                other_remotes,
                branch: read_head_branch(fs, &files.head),
            },
            config: modified_at(fs, &files.config),
            head: modified_at(fs, &files.head),
        };
        self.checkouts.insert(folder.into(), state);
    }
}

struct GitFiles {
    config: String,
    head: String,
    main_repo: String,
}

fn git_files_of(fs: &Fs, folder: &str) -> Option<GitFiles> {
    let dot_git = join(&[folder, ".git"]);
    if disk::lstat(fs, &dot_git).ok()?.is_dir() {
        return Some(GitFiles {
            config: join(&[&dot_git, "config"]),
            head: join(&[&dot_git, "HEAD"]),
            main_repo: String::new(),
        });
    }
    let pointer = disk::read_text(fs, &dot_git).ok()?;
    let pointer = pointer.trim();
    let git_dir = pointer.strip_prefix("gitdir:").unwrap_or(pointer).trim();
    let git_dir = match is_abs(git_dir) {
        true => git_dir.to_string(),
        false => join(&[folder, git_dir]),
    };
    let mut files = GitFiles {
        config: join(&[&git_dir, "config"]),
        head: join(&[&git_dir, "HEAD"]),
        main_repo: String::new(),
    };
    let holder = dir(&git_dir);
    if base(&holder) == "worktrees" {
        let common = dir(&holder);
        files.config = join(&[&common, "config"]);
        files.main_repo = dir(&common);
    }
    Some(files)
}

fn modified_at(fs: &Fs, path: &str) -> Option<SystemTime> {
    disk::stat(fs, path).ok()?.modified().ok()
}

pub fn read_origin_url(fs: &Fs, folder: &str) -> String {
    git_files_of(fs, folder).map_or_else(String::new, |files| read_remote_urls(fs, &files.config).0)
}

/// Go's bufio.Scanner, which stops at a line that is longer.
const LONGEST_LINE: usize = 64 * 1024;

fn read_remote_urls(fs: &Fs, config: &str) -> (String, Vec<String>) {
    let (mut origin, mut others) = (String::new(), Vec::new());
    let Ok(file) = disk::open(fs, config) else {
        return (origin, others);
    };
    let (mut remote, mut seen) = (String::new(), false);
    for line in BufReader::new(file).split(b'\n') {
        let Some(line) = line.ok().filter(|line| line.len() < LONGEST_LINE) else {
            break;
        };
        let line = line.trim().to_str_lossy();
        if line.starts_with('[') {
            let name = line.strip_prefix("[remote \"");
            let name = name.and_then(|name| name.strip_suffix("\"]"));
            (remote, seen) = (name.unwrap_or_default().into(), false);
            continue;
        }
        let Some((key, url)) = line.split_once('=') else {
            continue;
        };
        if remote.is_empty() || seen || key.trim() != "url" {
            continue;
        }
        seen = true;
        if remote == "origin" {
            origin = url.trim().into();
        } else {
            others.push(url.trim().into());
        }
    }
    (origin, others)
}

fn read_head_branch(fs: &Fs, head: &str) -> String {
    let content = disk::read_text(fs, head).unwrap_or_default();
    let branch = content.trim().strip_prefix("ref: refs/heads/");
    branch.unwrap_or_default().into()
}
