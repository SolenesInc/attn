use std::collections::HashMap;
use std::io;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, os_error};
use inotify::{EventMask, EventOwned, Inotify, WatchDescriptor, WatchMask, Watches};
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;

use super::TreeEvent;
use crate::notebook::tree;

pub type Opened = Inotify;

// What Go's fsnotify reads at once.
const BUFFER: usize = 64 << 10;

pub struct Feed {
    inotify: AsyncFd<Inotify>,
    buffer: Vec<u8>,
}

pub struct Folder {
    watches: Watches,
    root: String,
    /// Without the symbolic links in the root.
    canonical: String,
    is_tree: bool,
    /// The path of each folder.
    held: HashMap<WatchDescriptor, String>,
}

pub fn open_tree(fs: &Fs, root: &str) -> Result<(Opened, Folder), String> {
    let canonical = filepath::eval_symlinks(fs, root).map_err(|err| err.to_string())?;
    let (opened, mut folder) = open(root, canonical.clone(), true)?;
    folder
        .add_tree(fs, &canonical)
        .map_err(|err| err.to_string())?;
    Ok((opened, folder))
}

pub fn open_file(_fs: &Fs, path: &str) -> Result<(Opened, Folder), String> {
    let root = filepath::dir(path);
    let (opened, mut folder) = open(&root, root.clone(), false)?;
    folder.add(&root).map_err(|err| os_error(&err))?;
    Ok((opened, folder))
}

fn open(root: &str, canonical: String, is_tree: bool) -> Result<(Opened, Folder), String> {
    let inotify = Inotify::init()
        .map_err(|err| format!("couldn't initialize inotify: {}", os_error(&err)))?;
    let folder = Folder {
        watches: inotify.watches(),
        root: root.to_owned(),
        canonical,
        is_tree,
        held: HashMap::new(),
    };
    Ok((inotify, folder))
}

impl Feed {
    pub fn new(opened: Opened) -> io::Result<Feed> {
        Ok(Feed {
            inotify: unsafe { AsyncFd::register_with_interest(opened, Interest::READABLE) }?,
            buffer: vec![0; BUFFER],
        })
    }

    /// Cancel safe: events are taken only by the call that returns them.
    pub async fn next(&mut self) -> Option<Vec<EventOwned>> {
        let buffer = &mut self.buffer;
        let read = self.inotify.async_io_mut(Interest::READABLE, |inotify| {
            let events = inotify.read_events(buffer)?;
            Ok(events.map(|event| event.to_owned()).collect())
        });
        read.await.ok()
    }
}

impl Folder {
    /// The changes that the events tell of, and whether they end the watch.
    pub fn changes(&mut self, fs: &Fs, events: Vec<EventOwned>) -> (Vec<TreeEvent>, bool) {
        let mut changes = Vec::new();
        for event in events {
            if event.mask.contains(EventMask::Q_OVERFLOW) {
                if self.watch_afresh(fs).is_err() {
                    return (changes, true);
                }
                changes.push(TreeEvent {
                    path: self.root.clone(),
                    is_dir: true,
                    rescan: true,
                });
                continue;
            }
            let Some(path) = self.path_of(&event) else {
                continue;
            };
            let Ok(rel) = filepath::rel(&self.canonical, &path) else {
                continue;
            };
            let leaves = EventMask::MOVED_FROM
                | EventMask::MOVE_SELF
                | EventMask::DELETE
                | EventMask::DELETE_SELF;
            if self.is_tree && rel == "." && event.mask.intersects(leaves) {
                return (changes, true);
            }
            let comes = EventMask::CREATE | EventMask::MOVED_TO | EventMask::ATTRIB;
            let mut is_dir = false;
            if self.is_tree && event.mask.intersects(comes) {
                is_dir = fs.metadata(&path).is_ok_and(|info| info.is_dir());
                if is_dir && filepath::base(&path).starts_with('.') {
                    continue;
                }
            }
            if is_dir {
                let _ = self.add_tree(fs, &path);
            }
            changes.push(TreeEvent {
                path: filepath::join(&[&self.root, &rel]),
                is_dir,
                rescan: false,
            });
        }
        (changes, false)
    }

    /// Watches the folders that are there now, after the system dropped the events that told of them.
    fn watch_afresh(&mut self, fs: &Fs) -> io::Result<()> {
        self.held.clear();
        let canonical = self.canonical.clone();
        self.add(&canonical)?;
        if self.is_tree {
            let _ = self.add_tree(fs, &canonical);
        }
        Ok(())
    }

    /// Where the event happened, unless another event tells of it or nothing changed. It lets go of a folder that left.
    fn path_of(&mut self, event: &EventOwned) -> Option<String> {
        let path = self.held.get(&event.wd)?.clone();
        if event
            .mask
            .intersects(EventMask::IGNORED | EventMask::UNMOUNT)
        {
            self.held.remove(&event.wd);
            return None;
        }
        if event.mask.contains(EventMask::DELETE_SELF) {
            self.held.remove(&event.wd);
            return (path == self.canonical).then_some(path);
        }
        if event.mask.contains(EventMask::MOVE_SELF) {
            if path == self.canonical {
                return Some(path);
            }
            if !self.is_at(&event.wd, &path) {
                self.let_go_below(&path);
            }
            return None;
        }
        Some(match &event.name {
            Some(name) => format!("{path}/{}", name.to_string_lossy()),
            None => path,
        })
    }

    /// Whether the folder that moved is at the path that a later look already found it at.
    fn is_at(&mut self, watch: &WatchDescriptor, path: &str) -> bool {
        self.add(path).is_ok_and(|there| there == *watch)
    }

    fn let_go_below(&mut self, path: &str) {
        let watches = &mut self.watches;
        self.held.retain(|watch, held| {
            let below = held.strip_prefix(path);
            let leaves = below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
            if leaves {
                let _ = watches.remove(watch.clone());
            }
            !leaves
        });
    }

    fn add_tree(&mut self, fs: &Fs, top: &str) -> Result<(), PathError> {
        tree::walk(fs, top, &mut |seen| {
            if seen.is_dir {
                let _ = self.add(seen.path);
            }
        })
    }

    fn add(&mut self, path: &str) -> io::Result<WatchDescriptor> {
        let all = WatchMask::CREATE
            | WatchMask::MODIFY
            | WatchMask::DELETE
            | WatchMask::DELETE_SELF
            | WatchMask::MOVED_TO
            | WatchMask::MOVED_FROM
            | WatchMask::MOVE_SELF
            | WatchMask::ATTRIB;
        let watch = self.watches.add(path, all)?;
        self.held.insert(watch.clone(), path.to_owned());
        Ok(watch)
    }
}
