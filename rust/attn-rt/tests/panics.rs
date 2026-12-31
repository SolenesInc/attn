#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::sync::Arc;

use attn_rt::bus::{Bus, DEFAULT_RETENTION, Event, EventLog, Filter, Options};
use attn_rt::panics::{self, PanickedJob};
use attn_rt::{Clock, files};

const MODE: &str = "ATTN_PANICS_CHILD";
const DIR: &str = "ATTN_PANICS_DIR";

#[test]
fn child() {
    let (Ok(mode), Ok(dir)) = (std::env::var(MODE), std::env::var(DIR)) else {
        return;
    };
    panics::install(Path::new(&dir), |_| false);
    let runtime = tokio::runtime::Builder::new_multi_thread().build().unwrap();
    runtime.block_on(async {
        match mode.as_str() {
            "job panics" => panics::as_job("j-1".into(), async { panic!("boom") }).await,
            "job catches" => {
                let caught = panics::as_job("j-2".into(), async {
                    panics::catch(|| -> () { panic!("the icon does not parse") })
                })
                .await;
                assert_eq!(caught, Err("the icon does not parse".to_string()));
            }
            "future catches" => {
                let caught: Result<(), String> = panics::as_job("j-6".into(), async {
                    panics::catch_in(async {
                        tokio::task::yield_now().await;
                        panic!("the step does not know the line")
                    })
                    .await
                })
                .await;
                assert_eq!(caught, Err("the step does not know the line".to_string()));
            }
            "database panics" => {
                let db = files::here(|fs| {
                    attn_rt::Database::open(fs, &Path::new(&dir).join("t.db"), 1, |_| Ok(false))
                })
                .unwrap();
                panics::as_job("j-3".into(), async move {
                    let _ = db
                        .read(|_| -> Result<(), attn_rt::db::DbError> {
                            panic!("a row does not decode")
                        })
                        .await;
                })
                .await;
            }
            "file panics" => {
                panics::as_job(
                    "j-4".into(),
                    files::run(|_| panic!("a file does not parse")),
                )
                .await;
            }
            "listener panics" => {
                let db = files::here(|fs| {
                    attn_rt::Database::open(fs, &Path::new(&dir).join("t.db"), 1, |_| Ok(false))
                })
                .unwrap();
                let bus = Bus::new(Options {
                    log: EventLog::new(Arc::new(db), Box::new(|_| Ok(()))),
                    logf: Arc::new(|_| {}),
                    clock: Clock::default(),
                    retention: DEFAULT_RETENTION,
                    pin_alarm_age: None,
                    compactable: &[],
                    leaves_once_read: &[],
                })
                .await;
                let _listening = bus.subscribe(Filter::all(), |_| async {
                    panic!("a listener does not know the event")
                });
                let events = vec![Event::new("note.added", "a")];
                let _ = panics::as_job("j-5".into(), bus.publish(events)).await;
            }
            "task panics" => {
                let _ = tokio::spawn(async { panic!("outside any job") }).await;
            }
            _ => unreachable!("{mode}"),
        }
    });
}

fn run_child(mode: &str, dir: &Path) -> std::process::ExitStatus {
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--nocapture", "--test-threads=1"])
        .env(MODE, mode)
        .env(DIR, dir)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap()
}

fn panicked(dir: &Path) -> Option<PanickedJob> {
    files::here(|fs| panics::read(fs, dir)).unwrap()
}

#[test]
fn a_job_that_panics_stops_the_process_and_the_next_start_reads_it_until_it_is_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let status = run_child("job panics", dir.path());
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    let want = Some(PanickedJob {
        job: "j-1".into(),
        error: "jobs: handler panic: boom".into(),
    });
    assert_eq!(panicked(dir.path()), want);
    assert_eq!(panicked(dir.path()), want, "read twice");
    files::here(|fs| panics::clear(fs, dir.path())).unwrap();
    assert_eq!(panicked(dir.path()), None);
}

#[test]
fn a_job_that_panics_in_work_that_runs_elsewhere_for_it_is_written_down_as_that_job() {
    for (mode, job, message) in [
        ("database panics", "j-3", "a row does not decode"),
        ("file panics", "j-4", "a file does not parse"),
        (
            "listener panics",
            "j-5",
            "a listener does not know the event",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let status = run_child(mode, dir.path());
        assert_eq!(status.signal(), Some(libc::SIGABRT), "{mode}: {status}");
        assert_eq!(
            panicked(dir.path()),
            Some(PanickedJob {
                job: job.into(),
                error: format!("jobs: handler panic: {message}"),
            }),
            "{mode}"
        );
    }
}

#[test]
fn a_panic_that_catch_catches_inside_a_job_is_its_error_and_leaves_no_record() {
    for mode in ["job catches", "future catches"] {
        let dir = tempfile::tempdir().unwrap();
        let status = run_child(mode, dir.path());
        assert!(status.success(), "{mode}: {status}");
        assert_eq!(panicked(dir.path()), None, "{mode}");
    }
}

#[test]
fn a_panic_in_a_task_outside_a_job_stops_the_process_and_leaves_no_record() {
    let dir = tempfile::tempdir().unwrap();
    let status = run_child("task panics", dir.path());
    assert_eq!(status.signal(), Some(libc::SIGABRT), "{status}");
    assert_eq!(panicked(dir.path()), None);
}
