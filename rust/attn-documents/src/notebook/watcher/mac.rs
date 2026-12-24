use std::ffi::{CStr, c_char, c_void};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::ptr::null;
use std::sync::Arc;

use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::os_error;
use tokio::io::Interest;
use tokio::io::unix::AsyncFd;
use tokio::sync::mpsc;

use super::TreeEvent;

pub enum Opened {
    Tree(Stream),
    File(Arc<OwnedFd>),
}

pub enum Feed {
    Tree(Stream),
    File(AsyncFd<Arc<OwnedFd>>),
}

pub enum Told {
    Tree(Vec<Event>),
    File(Vec<Change>),
}

pub enum Folder {
    Tree { root: String, canonical: String },
    File(WatchedFile),
}

pub fn open_tree(fs: &Fs, root: &str) -> Result<(Opened, Folder), String> {
    let abs = filepath::abs(root).map_err(|err| os_error(&err))?;
    let canonical = filepath::eval_symlinks(fs, &abs).map_err(|err| err.to_string())?;
    let stream = Stream::start(&canonical)?;
    let root = root.to_owned();
    Ok((Opened::Tree(stream), Folder::Tree { root, canonical }))
}

pub fn open_file(fs: &Fs, path: &str) -> Result<(Opened, Folder), String> {
    let (queue, file) = WatchedFile::open(fs, path).map_err(|err| os_error(&err))?;
    Ok((Opened::File(queue), Folder::File(file)))
}

impl Feed {
    pub fn new(opened: Opened) -> io::Result<Feed> {
        Ok(match opened {
            Opened::Tree(stream) => Feed::Tree(stream),
            Opened::File(queue) => {
                Feed::File(unsafe { AsyncFd::register_with_interest(queue, Interest::READABLE) }?)
            }
        })
    }

    /// Cancel safe: events are taken only by the call that returns them.
    pub async fn next(&mut self) -> Option<Told> {
        match self {
            Feed::Tree(stream) => stream.events.recv().await.map(Told::Tree),
            Feed::File(queue) => {
                let read = queue.async_io(Interest::READABLE, |queue| taken(queue));
                read.await.ok().map(Told::File)
            }
        }
    }
}

impl Folder {
    /// The changes that the events tell of, and whether they end the watch.
    pub fn changes(&mut self, fs: &Fs, told: Told) -> (Vec<TreeEvent>, bool) {
        match (self, told) {
            (Folder::Tree { root, canonical }, Told::Tree(events)) => {
                tree_changes(root, canonical, events)
            }
            (Folder::File(file), Told::File(events)) => file.changes(fs, events),
            _ => (Vec::new(), false),
        }
    }
}

fn tree_changes(root: &str, canonical: &str, events: Vec<Event>) -> (Vec<TreeEvent>, bool) {
    let mut changes = Vec::new();
    for Event { path, flags } in events {
        let is = |any: u32| flags & any != 0;
        if is(ROOT_CHANGED) {
            return (changes, true);
        }
        if is(HISTORY_DONE) {
            continue;
        }
        let Ok(rel) = filepath::rel(canonical, &path) else {
            continue;
        };
        let (is_dir, rescan) = (is(ITEM_IS_DIR), is(MUST_SCAN_SUBDIRS | DROPPED));
        if is_dir && !rescan && !is(ITEM_CREATED | ITEM_RENAMED | ITEM_REMOVED) {
            continue;
        }
        changes.push(TreeEvent {
            path: filepath::join(&[root, &rel]),
            is_dir,
            rescan,
        });
    }
    (changes, false)
}

pub struct Event {
    path: String,
    flags: u32,
}

const NO_DEFER: u32 = 0x2;
const WATCH_ROOT: u32 = 0x4;
const FILE_EVENTS: u32 = 0x10;

const MUST_SCAN_SUBDIRS: u32 = 0x1;
const DROPPED: u32 = 0x2 | 0x4;
const HISTORY_DONE: u32 = 0x10;
const ROOT_CHANGED: u32 = 0x20;
const ITEM_CREATED: u32 = 0x100;
const ITEM_REMOVED: u32 = 0x200;
const ITEM_RENAMED: u32 = 0x800;
const ITEM_IS_DIR: u32 = 0x20000;

const SINCE_NOW: u64 = u64::MAX;
const UTF8: u32 = 0x0800_0100;

// As in Go. The debounce waits longer.
const LATENCY_SECONDS: f64 = 0.05;

type Callback =
    extern "C" fn(*const c_void, *mut c_void, usize, *const *const c_char, *const u32, *const u64);

#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    describe: *const c_void,
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventStreamCreate(
        allocator: *const c_void,
        callback: Callback,
        context: *const Context,
        paths: *const c_void,
        since: u64,
        latency: f64,
        flags: u32,
    ) -> *mut c_void;
    fn FSEventStreamSetDispatchQueue(stream: *mut c_void, queue: *mut c_void);
    fn FSEventStreamStart(stream: *mut c_void) -> u8;
    fn FSEventStreamStop(stream: *mut c_void);
    fn FSEventStreamInvalidate(stream: *mut c_void);
    fn FSEventStreamRelease(stream: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeArrayCallBacks: c_void;
    fn CFStringCreateWithBytes(
        allocator: *const c_void,
        bytes: *const u8,
        length: isize,
        encoding: u32,
        is_external: u8,
    ) -> *const c_void;
    fn CFArrayCreate(
        allocator: *const c_void,
        values: *const *const c_void,
        count: isize,
        callbacks: *const c_void,
    ) -> *const c_void;
    fn CFRelease(value: *const c_void);
}

unsafe extern "C" {
    fn dispatch_queue_create(label: *const c_char, attributes: *const c_void) -> *mut c_void;
    fn dispatch_sync_f(queue: *mut c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_release(object: *mut c_void);
}

/// The events of a folder and all below it, told on a queue of the system. Dropping it waits for that queue.
pub struct Stream {
    events: mpsc::Receiver<Vec<Event>>,
    stream: *mut c_void,
    queue: *mut c_void,
    tell: *mut mpsc::Sender<Vec<Event>>,
}

unsafe impl Send for Stream {}
unsafe impl Sync for Stream {}

impl Stream {
    fn start(path: &str) -> Result<Stream, String> {
        let (tell, events) = mpsc::channel(1);
        let tell = Box::into_raw(Box::new(tell));
        let context = Context {
            version: 0,
            info: tell.cast(),
            retain: null(),
            release: null(),
            describe: null(),
        };
        let flags = FILE_EVENTS | NO_DEFER | WATCH_ROOT;
        let (stream, queue, is_started) = unsafe {
            let length = path.len().cast_signed();
            let path = CFStringCreateWithBytes(null(), path.as_ptr(), length, UTF8, 0);
            let paths = CFArrayCreate(null(), &raw const path, 1, &raw const kCFTypeArrayCallBacks);
            let stream = FSEventStreamCreate(
                null(),
                told,
                &raw const context,
                paths,
                SINCE_NOW,
                LATENCY_SECONDS,
                flags,
            );
            CFRelease(paths);
            CFRelease(path);
            let queue = dispatch_queue_create(null(), null());
            FSEventStreamSetDispatchQueue(stream, queue);
            (stream, queue, FSEventStreamStart(stream) != 0)
        };
        let started = Stream {
            events,
            stream,
            queue,
            tell,
        };
        if !is_started {
            return Err("failed to start eventstream".to_owned());
        }
        Ok(started)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        extern "C" fn nothing(_: *mut c_void) {}
        self.events.close();
        unsafe {
            FSEventStreamStop(self.stream);
            FSEventStreamInvalidate(self.stream);
            FSEventStreamRelease(self.stream);
            dispatch_sync_f(self.queue, std::ptr::null_mut(), nothing);
            dispatch_release(self.queue);
            drop(Box::from_raw(self.tell));
        }
    }
}

extern "C" fn told(
    _stream: *const c_void,
    tell: *mut c_void,
    count: usize,
    paths: *const *const c_char,
    flags: *const u32,
    _ids: *const u64,
) {
    let tell = unsafe { &*tell.cast::<mpsc::Sender<Vec<Event>>>() };
    let events = (0..count).map(|at| unsafe {
        Event {
            path: CStr::from_ptr(*paths.add(at))
                .to_string_lossy()
                .into_owned(),
            flags: *flags.add(at),
        }
    });
    let _ = tell.blocking_send(events.collect());
}

const FOLDER_CHANGES: u32 =
    libc::NOTE_WRITE | libc::NOTE_RENAME | libc::NOTE_DELETE | libc::NOTE_REVOKE;
const FILE_CHANGES: u32 = FOLDER_CHANGES | libc::NOTE_EXTEND | libc::NOTE_ATTRIB;
const LEAVES: u32 = libc::NOTE_DELETE | libc::NOTE_RENAME | libc::NOTE_REVOKE;

/// What the kernel queue tells about an open file or folder.
pub struct Change {
    descriptor: usize,
    flags: u32,
}

/// One file, watched by the system's kernel queue through itself and the folder that holds it.
pub struct WatchedFile {
    path: String,
    queue: Arc<OwnedFd>,
    folder: OwnedFd,
    file: Option<OwnedFd>,
    last: Option<Signature>,
}

#[derive(PartialEq)]
struct Signature {
    place: (u64, u64),
    size: u64,
    mode: u32,
    modified: (i64, i64),
}

fn signature(fs: &Fs, path: &str) -> Option<Signature> {
    let info = fs.symlink_metadata(path).ok()?;
    Some(Signature {
        place: (info.dev(), info.ino()),
        size: info.size(),
        mode: info.mode(),
        modified: (info.mtime(), info.mtime_nsec()),
    })
}

fn open_for_events(fs: &Fs, path: &str) -> io::Result<OwnedFd> {
    let mut how = std::fs::OpenOptions::new();
    how.read(true).custom_flags(libc::O_EVTONLY);
    fs.open(&how, path).map(OwnedFd::from)
}

fn watch(queue: &OwnedFd, watched: &OwnedFd, changes: u32) -> io::Result<()> {
    let change = libc::kevent {
        ident: watched.as_raw_fd().unsigned_abs() as usize,
        filter: libc::EVFILT_VNODE,
        flags: libc::EV_ADD | libc::EV_ENABLE | libc::EV_CLEAR,
        fflags: changes,
        data: 0,
        udata: std::ptr::null_mut(),
    };
    let done = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            &raw const change,
            1,
            std::ptr::null_mut(),
            0,
            null(),
        )
    };
    if done < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn taken(queue: &OwnedFd) -> io::Result<Vec<Change>> {
    const MOST: usize = 4;
    let now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut events: [libc::kevent; MOST] = unsafe { std::mem::zeroed() };
    let count = unsafe {
        libc::kevent(
            queue.as_raw_fd(),
            null(),
            0,
            events.as_mut_ptr(),
            MOST as i32,
            &raw const now,
        )
    };
    match usize::try_from(count) {
        Ok(0) => Err(io::ErrorKind::WouldBlock.into()),
        Ok(count) => {
            let seen = events[..count].iter().map(|event| Change {
                descriptor: event.ident,
                flags: event.fflags,
            });
            Ok(seen.collect())
        }
        Err(_) => match io::Error::last_os_error() {
            err if err.kind() == io::ErrorKind::Interrupted => taken(queue),
            err => Err(err),
        },
    }
}

impl WatchedFile {
    fn open(fs: &Fs, path: &str) -> io::Result<(Arc<OwnedFd>, WatchedFile)> {
        let queue = unsafe { libc::kqueue() };
        if queue < 0 {
            return Err(io::Error::last_os_error());
        }
        let queue = Arc::new(unsafe { OwnedFd::from_raw_fd(queue) });
        if unsafe { libc::fcntl(queue.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let folder = open_for_events(fs, &filepath::dir(path))?;
        let last = signature(fs, path);
        watch(&queue, &folder, FOLDER_CHANGES)?;
        let mut file = WatchedFile {
            path: path.to_owned(),
            queue: queue.clone(),
            folder,
            file: None,
            last,
        };
        file.reopen(fs);
        Ok((queue, file))
    }

    fn reopen(&mut self, fs: &Fs) {
        self.file = None;
        let opened = open_for_events(fs, &self.path).ok();
        self.file = opened.filter(|file| watch(&self.queue, file, FILE_CHANGES).is_ok());
    }

    fn changes(&mut self, fs: &Fs, events: Vec<Change>) -> (Vec<TreeEvent>, bool) {
        let (mut has_changed, mut reopens) = (false, false);
        let is = |event: &Change, watched: &OwnedFd| {
            event.descriptor == watched.as_raw_fd().unsigned_abs() as usize
        };
        for event in events {
            if is(&event, &self.folder) {
                if event.flags & LEAVES != 0 {
                    return (Vec::new(), true);
                }
                let now = signature(fs, &self.path);
                if now != self.last {
                    let place = |seen: &Option<Signature>| seen.as_ref().map(|seen| seen.place);
                    let is_same = now.is_some() && place(&now) == place(&self.last);
                    reopens |= !is_same || self.file.is_none();
                    self.last = now;
                    has_changed = true;
                }
            } else if self.file.as_ref().is_some_and(|file| is(&event, file)) {
                has_changed = true;
                reopens |= event.flags & LEAVES != 0;
                self.last = signature(fs, &self.path);
            }
        }
        if reopens {
            self.reopen(fs);
        }
        let change = has_changed.then(|| TreeEvent {
            path: self.path.clone(),
            is_dir: false,
            rescan: false,
        });
        (change.into_iter().collect(), false)
    }
}
