//! Keeps what a panic said in a file on this machine, before the app ends.
//!
//! A panic hook cannot tell a panic that ends the app from one that something catches, or that
//! ends only its own thread. So each panic is written as `crash-…`, and renamed `survived-…` once
//! the app's main loop has run again a while later, or the app quits in order.

use std::fmt::Write as _;
use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt;
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use attn_client::WallClock;

use crate::build;

const CRASH: &str = "crash-";
const SURVIVED: &str = "survived-";
const KEPT_CRASHES: usize = 10;
const KEPT_SURVIVED: usize = 5;
const UNSETTLED: usize = 10;
const UNSETTLED_AT_ONE_PLACE: usize = 2;
const MESSAGE_CHARS: usize = 4_000;

pub const STILL_RUNNING_AFTER: Duration = Duration::from_secs(10);

static LOG: OnceLock<Log> = OnceLock::new();
static CHROMIUM: AtomicBool = AtomicBool::new(false);
static LAST_ACTION: Mutex<&'static str> = Mutex::new("none");

struct Log {
    dir: PathBuf,
    wall: WallClock,
    written: AtomicUsize,
    unsettled: Mutex<Vec<Unsettled>>,
    settle_later: Sender<PathBuf>,
    to_settle: Mutex<Option<Receiver<PathBuf>>>,
}

struct Unsettled {
    place: (String, u32, u32),
    file: PathBuf,
}

pub fn install(dir: &Path) {
    let _ = fs::create_dir_all(dir);
    for (kind, kept) in [(CRASH, KEPT_CRASHES), (SURVIVED, KEPT_SURVIVED)] {
        keep_newest(dir, kind, kept);
    }
    let (settle_later, to_settle) = channel();
    let log = Log {
        dir: dir.to_owned(),
        wall: WallClock::system(),
        written: AtomicUsize::new(0),
        unsettled: Mutex::new(Vec::new()),
        settle_later,
        to_settle: Mutex::new(Some(to_settle)),
    };
    if LOG.set(log).is_err() {
        return;
    }
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        if let Some(log) = LOG.get() {
            log.record(panic);
        }
        before(panic);
    }));
}

/// Hands `on_main_loop` a mark for each panic, `after` it was written. Running the mark says the
/// app outlived the panic, so `on_main_loop` runs it only from a main loop that still turns.
pub fn watch(after: Duration, on_main_loop: impl Fn(Box<dyn FnOnce() + Send>) + Send + 'static) {
    let Some(log) = LOG.get() else { return };
    let Some(to_settle) = held(&log.to_settle).take() else {
        return;
    };
    let _ = std::thread::Builder::new()
        .name("crash-log".into())
        .spawn(move || {
            while let Ok(first) = to_settle.recv() {
                let files: Vec<PathBuf> =
                    std::iter::once(first).chain(to_settle.try_iter()).collect();
                std::thread::park_timeout(after);
                on_main_loop(Box::new(move || log.settle(&files)));
            }
        });
}

pub fn quits_in_order() {
    if let Some(log) = LOG.get() {
        let files: Vec<PathBuf> = held(&log.unsettled)
            .iter()
            .map(|panic| panic.file.clone())
            .collect();
        log.settle(&files);
    }
}

pub(crate) fn chromium_runs() {
    CHROMIUM.store(true, Ordering::Relaxed);
}

pub(crate) fn acts(id: &'static str) {
    *held(&LAST_ACTION) = id;
}

fn held<T>(lock: &Mutex<T>) -> MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Log {
    /// Runs inside the panic hook, where a second panic aborts the app and a lock the panicking
    /// thread already holds would hang it: nothing here panics, and no lock is waited for.
    fn record(&self, panic: &PanicHookInfo<'_>) {
        let Some(file) = self.file_for(panic) else {
            return;
        };
        let mut options = OpenOptions::new();
        let Ok(mut file) = options
            .create_new(true)
            .append(true)
            .mode(0o600)
            .open(&file)
        else {
            return;
        };
        let _ = file.write_all(self.facts(panic).as_bytes());
        let trace = std::backtrace::Backtrace::force_capture();
        let _ = file.write_all(format!("{trace}\n").as_bytes());
    }

    /// None once enough panics wait to be settled, so one caught on every frame cannot fill the
    /// disk, nor use up the files that a panic from another place needs.
    fn file_for(&self, panic: &PanicHookInfo<'_>) -> Option<PathBuf> {
        let place = panic
            .location()
            .map(|at| (at.file().to_owned(), at.line(), at.column()))
            .unwrap_or_default();
        let file = self.new_file();
        if let Ok(mut unsettled) = self.unsettled.try_lock() {
            let here = unsettled.iter().filter(|held| held.place == place).count();
            if unsettled.len() >= UNSETTLED || here >= UNSETTLED_AT_ONE_PLACE {
                return None;
            }
            unsettled.push(Unsettled {
                place,
                file: file.clone(),
            });
        }
        let _ = self.settle_later.send(file.clone());
        Some(file)
    }

    fn new_file(&self) -> PathBuf {
        let stamp = crate::calendar::file_stamp(self.wall.now_ms());
        let nth = self.written.fetch_add(1, Ordering::Relaxed);
        let run = std::process::id();
        self.dir.join(format!("{CRASH}{stamp}-{run}-{nth:03}.txt"))
    }

    fn facts(&self, panic: &PanicHookInfo<'_>) -> String {
        let said = panic.payload_as_str().unwrap_or("(no message)");
        let message: String = said.chars().take(MESSAGE_CHARS).collect();
        let thread = std::thread::current();
        let mut facts = String::new();
        let _ = writeln!(facts, "attn panicked");
        let _ = writeln!(
            facts,
            "time: {}",
            crate::calendar::file_stamp(self.wall.now_ms())
        );
        let _ = writeln!(facts, "version: {}", build::version());
        let _ = writeln!(facts, "commit: {}", build::commit());
        let _ = writeln!(facts, "thread: {}", thread.name().unwrap_or("unnamed"));
        let _ = writeln!(facts, "message: {message}");
        if let Some(at) = panic.location() {
            let _ = writeln!(facts, "at: {at}");
        }
        if let Ok(action) = LAST_ACTION.try_lock() {
            let _ = writeln!(facts, "last action: {action}");
        }
        let chromium = match CHROMIUM.load(Ordering::Relaxed) {
            true => "on",
            false => "off",
        };
        let _ = writeln!(facts, "chromium: {chromium}");
        let _ = writeln!(facts, "backtrace:");
        facts
    }

    fn settle(&self, files: &[PathBuf]) {
        held(&self.unsettled).retain(|panic| !files.contains(&panic.file));
        for file in files {
            let name = file.file_name().unwrap_or_default().to_string_lossy();
            let name = name.strip_prefix(CRASH).unwrap_or(&name);
            let survived = file.with_file_name(format!("{SURVIVED}{name}"));
            if fs::rename(file, &survived).is_ok()
                && let Ok(mut file) = OpenOptions::new().append(true).open(&survived)
            {
                let _ = file.write_all(b"attn kept running after this panic\n");
            }
        }
        keep_newest(&self.dir, SURVIVED, KEPT_SURVIVED);
    }
}

fn keep_newest(dir: &Path, kind: &str, kept: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with(kind) && name.ends_with(".txt")
        })
        .map(|entry| entry.path())
        .collect();
    files.sort();
    let extra = files.len().saturating_sub(kept);
    for file in files.into_iter().take(extra) {
        let _ = fs::remove_file(file);
    }
}
