//! Each case panics in a process of its own, because a panic hook belongs to the whole process.

#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use attn_app::crash_log;

const CASE: &str = "ATTN_CRASH_LOG_CASE";
const DIR: &str = "ATTN_CRASH_LOG_DIR";

fn panics_in(dir: &Path, case: &str) -> Output {
    Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "panicking_app", "--ignored", "--nocapture"])
        .arg("--test-threads=1")
        .envs([(CASE, case.as_ref()), (DIR, dir.as_os_str())])
        .output()
        .unwrap()
}

fn logs(dir: &Path, kind: &str) -> Vec<(PathBuf, String)> {
    let mut found: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with(kind)
        })
        .collect();
    found.sort();
    let read = |path: PathBuf| (path.clone(), fs::read_to_string(path).unwrap());
    found.into_iter().map(read).collect()
}

fn has(text: &str, line: &str) -> bool {
    text.lines().any(|held| held == line)
}

type MainLoop = Receiver<Box<dyn FnOnce() + Send>>;

fn outlives(main_loop: &MainLoop) {
    main_loop.recv().unwrap()();
}

fn caught(at: impl FnOnce()) {
    assert!(catch_unwind(AssertUnwindSafe(at)).is_err());
}

struct PanicsOnDrop;

impl Drop for PanicsOnDrop {
    fn drop(&mut self) {
        panic!("second, while dropping");
    }
}

#[test]
#[ignore = "the app the other tests start"]
fn panicking_app() {
    let dir = PathBuf::from(std::env::var_os(DIR).unwrap());
    crash_log::install(&dir);
    let (send, main_loop) = channel();
    crash_log::watch(Duration::ZERO, move |outlived| {
        let _ = send.send(outlived);
    });
    match std::env::var(CASE).unwrap().as_str() {
        "uncaught" => panic!("uncaught words"),
        "worker" => {
            let worker = std::thread::Builder::new().name("worker".into());
            let ended = worker.spawn(|| panic!("worker words")).unwrap();
            assert!(ended.join().is_err());
        }
        "caught" => {
            caught(|| panic!("caught words"));
            outlives(&main_loop);
        }
        "caught-then-quit" => {
            caught(|| panic!("caught words"));
            crash_log::quits_in_order();
        }
        "caught-over-and-over-then-crash" => {
            for nth in 0..200 {
                caught(|| panic!("caught {nth}"));
                outlives(&main_loop);
            }
            panic!("the end");
        }
        "caught-with-no-main-loop" => {
            for nth in 0..200 {
                caught(|| panic!("caught {nth}"));
            }
            panic!("the end");
        }
        "same-place-caught-then-crash" => {
            let fails = |words: &str| panic!("{words}");
            caught(|| fails("caught words"));
            fails("the end");
        }
        "while-dropping" => {
            let _second = PanicsOnDrop;
            panic!("first");
        }
        "teardown" => {
            thread_local! {
                static LAST: RefCell<Option<PanicsOnDrop>> = const { RefCell::new(None) };
            }
            let ends = std::thread::spawn(|| LAST.set(Some(PanicsOnDrop)));
            let _ = ends.join();
        }
        "long" => panic!("{}", "é".repeat(1_000_000)),
        case => unreachable!("{case}"),
    }
}

#[test]
fn a_panic_leaves_what_it_said_and_where() {
    for (case, thread) in [("uncaught", "panicking_app"), ("worker", "worker")] {
        let dir = tempfile::tempdir().unwrap();
        panics_in(dir.path(), case);
        let crashes = logs(dir.path(), "crash-");
        let [(path, text)] = crashes.as_slice() else {
            panic!("{case}: {crashes:?}");
        };
        assert!(has(text, &format!("thread: {thread}")), "{text}");
        assert!(has(text, &format!("message: {case} words")), "{text}");
        assert!(text.contains("crash_log.rs:"), "{text}");
        assert!(text.contains("panicking_app"), "{text}");
        let mode = fs::metadata(path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn a_panic_the_app_outlives_is_no_crash() {
    for case in ["caught", "caught-then-quit"] {
        let dir = tempfile::tempdir().unwrap();
        assert!(panics_in(dir.path(), case).status.success());
        assert!(logs(dir.path(), "crash-").is_empty(), "{case}");
        let survived = logs(dir.path(), "survived-");
        assert_eq!(survived.len(), 1, "{case}");
        assert!(has(&survived[0].1, "message: caught words"));
        assert!(has(&survived[0].1, "attn kept running after this panic"));
    }
}

#[test]
fn a_crash_is_kept_after_a_flood_of_caught_panics() {
    let dir = tempfile::tempdir().unwrap();
    panics_in(dir.path(), "caught-over-and-over-then-crash");
    let crashes = logs(dir.path(), "crash-");
    assert_eq!(crashes.len(), 1);
    assert!(has(&crashes[0].1, "message: the end"));
    assert_eq!(logs(dir.path(), "survived-").len(), 5);

    let dir = tempfile::tempdir().unwrap();
    panics_in(dir.path(), "caught-with-no-main-loop");
    let crashes = logs(dir.path(), "crash-");
    assert_eq!(crashes.len(), 3);
    assert!(has(&crashes[2].1, "message: the end"));

    let dir = tempfile::tempdir().unwrap();
    panics_in(dir.path(), "same-place-caught-then-crash");
    let crashes = logs(dir.path(), "crash-");
    assert!(has(&crashes.last().unwrap().1, "message: the end"));
}

#[test]
fn a_panic_during_a_panic_or_a_threads_end_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    panics_in(dir.path(), "while-dropping");
    let crashes = logs(dir.path(), "crash-");
    assert!(has(&crashes[0].1, "message: first"));
    assert!(has(&crashes[1].1, "message: second, while dropping"));

    let dir = tempfile::tempdir().unwrap();
    panics_in(dir.path(), "teardown");
    let crashes = logs(dir.path(), "crash-");
    assert!(has(&crashes[0].1, "message: second, while dropping"));
}

#[test]
fn a_folder_that_takes_no_file_changes_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
    let ended = panics_in(dir.path(), "uncaught");
    assert!(String::from_utf8_lossy(&ended.stderr).contains("uncaught words"));
    assert_eq!(ended.status.code(), Some(101));
    assert!(panics_in(dir.path(), "caught").status.success());
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
    assert!(logs(dir.path(), "").is_empty());
}

#[test]
fn old_logs_and_long_messages_are_cut() {
    let dir = tempfile::tempdir().unwrap();
    let old = |kind: &str, nth: u32| format!("{kind}-20200101-0000{nth:02}Z-1-000.txt");
    for nth in 0..30 {
        fs::write(dir.path().join(old("crash", nth)), "old").unwrap();
        fs::write(dir.path().join(old("survived", nth)), "old").unwrap();
    }
    fs::write(dir.path().join("terminal-incidents.jsonl"), "kept").unwrap();
    panics_in(dir.path(), "long");
    let crashes = logs(dir.path(), "crash-");
    assert_eq!(crashes.len(), 11);
    assert!(crashes[0].0.ends_with(old("crash", 20)));
    let newest = &crashes[10].1;
    assert!(newest.contains("message: éé"));
    assert!(newest.len() < 64 * 1024, "{}", newest.len());
    assert_eq!(logs(dir.path(), "survived-").len(), 5);
    assert_eq!(logs(dir.path(), "terminal").len(), 1);
}
