use std::any::Any;
use std::cell::{Cell, RefCell};
use std::future::poll_fn;
use std::io;
use std::panic::{self, AssertUnwindSafe, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::Poll;

use serde::{Deserialize, Serialize};

use crate::files::{self, Fs};

/// The file in the data folder that names the job a panic stopped.
pub const RECORD: &str = "panicked-job.json";

thread_local! {
    static CATCHING: Cell<usize> = const { Cell::new(0) };
    static CARRIED: RefCell<Option<String>> = const { RefCell::new(None) };
}

tokio::task_local! {
    static JOB: String;
}

/// The job that was running when a panic stopped the daemon, with the error Go's runner gives a handler's panic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PanickedJob {
    pub job: String,
    pub error: String,
}

/// Runs a call that may panic, as Go recovers one for the backup, an SVG icon and a terminal's picture: the panic becomes
/// the error. A panic anywhere else stops the daemon.
pub fn catch<T>(call: impl FnOnce() -> T) -> Result<T, String> {
    CATCHING.with(|n| n.set(n.get() + 1));
    let caught = panic::catch_unwind(AssertUnwindSafe(call));
    CATCHING.with(|n| n.set(n.get() - 1));
    caught.map_err(|payload| message(payload.as_ref()))
}

/// `catch` for work that waits.
pub async fn catch_in<T>(work: impl Future<Output = T>) -> Result<T, String> {
    let mut work = pin!(work);
    poll_fn(|cx| match catch(|| work.as_mut().poll(cx)) {
        Ok(polled) => polled.map(Ok),
        Err(why) => Poll::Ready(Err(why)),
    })
    .await
}

/// Runs a job's work so that a panic in it is written down as that job's before the daemon stops.
pub async fn as_job<F: Future>(job: String, work: F) -> F::Output {
    JOB.scope(job, work).await
}

/// The job whose work runs here: on its task, or on a thread of the base that runs work for it.
pub(crate) fn running_job() -> Option<String> {
    JOB.try_with(Clone::clone)
        .ok()
        .or_else(|| CARRIED.with(|job| job.borrow().clone()))
}

/// Runs work handed to a thread of the base as part of the job that handed it, as Go's recover covers what a handler
/// calls in its own goroutine.
pub(crate) fn carrying<T>(job: Option<String>, work: impl FnOnce() -> T) -> T {
    let before = CARRIED.replace(job);
    let done = work();
    CARRIED.set(before);
    done
}

/// Makes a panic that `catch` does not catch stop the process, also inside a task, after writing down the job it stopped
/// in the data folder. One that `is_caught` knows to be caught elsewhere is only reported.
pub fn install(dir: &Path, is_caught: fn(&PanicHookInfo) -> bool) {
    let record = dir.join(RECORD);
    let report = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if CATCHING.with(Cell::get) > 0 {
            return;
        }
        report(info);
        if is_caught(info) {
            return;
        }
        if let Some(job) = running_job() {
            let error = format!("jobs: handler panic: {}", message(info.payload()));
            if let Err(err) = write(&record, &PanickedJob { job, error }) {
                #[expect(
                    clippy::print_stderr,
                    reason = "the process aborts next, and no log is at hand"
                )]
                {
                    eprintln!("write down the panicked job in {}: {err}", record.display());
                }
            }
        }
        std::process::abort();
    }));
}

/// The job a panic stopped, left until `clear` so that a start stopped before it counted the failure reads it again.
pub fn read(fs: &Fs, dir: &Path) -> io::Result<Option<PanickedJob>> {
    match fs.read(dir.join(RECORD)) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err),
    }
}

pub fn clear(fs: &Fs, dir: &Path) -> io::Result<()> {
    match fs.remove_file(dir.join(RECORD)) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

fn write(record: &PathBuf, panicked: &PanickedJob) -> io::Result<()> {
    let staged = record.with_extension("json.new");
    #[expect(
        clippy::disallowed_methods,
        reason = "panic hook writes synchronously outside the async runtime"
    )]
    files::here(|fs| {
        fs.write(&staged, serde_json::to_vec(panicked)?, 0o600)?;
        fs.rename(&staged, record)
    })
}

fn message(payload: &(dyn Any + Send)) -> String {
    match (
        payload.downcast_ref::<&str>(),
        payload.downcast_ref::<String>(),
    ) {
        (Some(text), _) => (*text).to_string(),
        (_, Some(text)) => text.clone(),
        _ => "Box<dyn Any>".to_string(),
    }
}
