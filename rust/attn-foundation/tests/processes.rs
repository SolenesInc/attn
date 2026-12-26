//! What a process of its own does: the test binary runs again as that process.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};

use attn_foundation::faultpoint::{self, DATABASE_COMMITS, SESSION_DIRECTORY_READS};
use attn_foundation::logging::Logger;
use attn_foundation::{buildinfo, crashpoint};
use attn_rt::files::here;

const CHILD: &str = "FOUNDATION_CHILD";

fn is_child() -> bool {
    std::env::var_os(CHILD).is_some()
}

fn child(program: &Path, test: &str) -> Command {
    let mut child = Command::new(program);
    child.args([test, "--exact", "--nocapture"]).env(CHILD, "1");
    child
}

fn this() -> std::path::PathBuf {
    std::env::current_exe().unwrap()
}

fn go(name: &str) -> String {
    let values = include_str!("../testdata/values.json");
    let values: BTreeMap<String, BTreeMap<String, String>> = serde_json::from_str(values).unwrap();
    values[name][""].clone()
}

/// Another process writes the program: a file that this one has open for writing is inherited by whatever another test
/// starts meanwhile, and cannot be run until that lets go of it.
fn write_program(bytes: &Path, to: &Path, program: &[u8]) {
    fs::write(bytes, program).unwrap();
    let copied = Command::new("cp").args([bytes, to]).status().unwrap();
    assert!(copied.success());
    fs::set_permissions(to, PermissionsExt::from_mode(0o755)).unwrap();
}

#[test]
fn a_build_says_what_gos_patch_wrote_into_it() {
    if is_child() {
        println!("{:?}", buildinfo::get());
        return;
    }
    let name = "a_build_says_what_gos_patch_wrote_into_it";
    let told = |program: &Path| {
        let told = child(program, name).output().unwrap();
        assert!(told.status.success(), "{told:?}");
        String::from_utf8(told.stdout).unwrap()
    };
    assert!(told(&this()).contains(r#"BuildInfo { version: "dev", channel: "unknown""#));

    let slot = go("buildinfo.patched");
    let slot: Vec<u8> = slot
        .as_bytes()
        .chunks(2)
        .map(|two| u8::from_str_radix(str::from_utf8(two).unwrap(), 16).unwrap())
        .collect();
    let mut program = fs::read(this()).unwrap();
    let magic = &slot[..32];
    let places: Vec<_> = program
        .windows(magic.len())
        .enumerate()
        .filter(|(_, bytes)| *bytes == magic)
        .map(|(at, _)| at)
        .collect();
    let [at] = places[..] else {
        panic!("the slot is at {places:?}");
    };
    program[at..at + slot.len()].copy_from_slice(&slot);
    let dir = tempfile::tempdir().unwrap();
    let patched = dir.path().join("patched");
    write_program(&dir.path().join("bytes"), &patched, &program);
    #[cfg(target_os = "macos")]
    assert!(
        Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&patched)
            .status()
            .unwrap()
            .success()
    );
    let want = r#"BuildInfo { version: "1.2.3", channel: "beta", build_time: "then", source_fingerprint: "tree:abc", git_commit: "c0", snapshot_format: "7", release_source: "", repository_path: "/rpo", dirty: true }"#;
    assert!(told(&patched).contains(want), "{}", told(&patched));
}

#[test]
fn a_snapshot_format_that_comes_after_somebody_read_it_stops_the_program() {
    if is_child() {
        if std::env::var_os("READS_FIRST").is_some() {
            buildinfo::get();
        }
        buildinfo::set_snapshot_format("7");
        println!("goes on with {}", buildinfo::get().snapshot_format);
        return;
    }
    let name = "a_snapshot_format_that_comes_after_somebody_read_it_stops_the_program";
    let in_time = child(&this(), name).output().unwrap();
    let said = String::from_utf8(in_time.stdout).unwrap();
    assert!(said.contains("goes on with 7"), "{said}");
    let late = child(&this(), name)
        .env("READS_FIRST", "1")
        .output()
        .unwrap();
    assert!(!late.status.success(), "{late:?}");
    let said = String::from_utf8(late.stderr).unwrap();
    assert!(
        said.contains("the snapshot format 7 was set after it was read"),
        "{said}"
    );
}

#[test]
fn a_process_dies_at_the_point_that_its_environment_names() {
    if is_child() {
        crashpoint::at_blocking("elsewhere");
        println!("passed elsewhere");
        if std::env::var_os("BLOCKING").is_some() {
            crashpoint::at_blocking("here");
        } else {
            let runtime = tokio::runtime::Builder::new_current_thread().build();
            runtime.unwrap().block_on(crashpoint::at("here"));
        }
        println!("passed here");
        return;
    }
    for blocking in [false, true] {
        let mut child = child(
            &this(),
            "a_process_dies_at_the_point_that_its_environment_names",
        );
        if blocking {
            child.env("BLOCKING", "1");
        }
        let died = child.env("ATTN_CRASH_AT", " here ").output().unwrap();
        assert_eq!(died.status.signal(), Some(libc::SIGKILL), "{died:?}");
        let said = String::from_utf8(died.stdout).unwrap();
        assert!(
            said.contains("passed elsewhere") && !said.contains("passed here"),
            "{said}"
        );
    }
}

#[test]
fn a_test_turns_faults_on_and_off_in_a_running_process() {
    if is_child() {
        unsafe { faultpoint::connect() }.unwrap();
        assert!(std::env::var_os(faultpoint::ENV_SOCKET).is_none());
        for _ in std::io::stdin().lines() {
            let on = [DATABASE_COMMITS, SESSION_DIRECTORY_READS].map(faultpoint::on);
            println!("faults {on:?}");
        }
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("faults");
    let listener = UnixListener::bind(&socket).unwrap();
    let mut process = child(
        &this(),
        "a_test_turns_faults_on_and_off_in_a_running_process",
    )
    .env(faultpoint::ENV_SOCKET, &socket)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .spawn()
    .unwrap();
    let (conn, _) = listener.accept().unwrap();
    let mut answers = BufReader::new(&conn).lines();
    let mut asked = process.stdin.take().unwrap();
    let mut said = BufReader::new(process.stdout.take().unwrap()).lines();
    for (line, answer, on) in [
        (
            "set database-commits",
            "set database-commits",
            "[true, false]",
        ),
        ("set nothing", "unknown set nothing", "[true, false]"),
        (
            "set session-directory-reads",
            "set session-directory-reads",
            "[true, true]",
        ),
        (
            "clear database-commits",
            "clear database-commits",
            "[false, true]",
        ),
        ("drop", "unknown drop", "[false, true]"),
    ] {
        writeln!(&conn, "{line}").unwrap();
        assert_eq!(answers.next().unwrap().unwrap(), answer);
        writeln!(asked, "?").unwrap();
        let told = said.find(|said| said.as_ref().unwrap().contains("faults ["));
        assert!(told.unwrap().unwrap().ends_with(on), "after {line}");
    }
    drop(asked);
    assert!(process.wait().unwrap().success());
}

#[test]
fn a_log_that_grew_too_long_keeps_its_last_lines_as_go_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("made/daemon.log");
    fs::create_dir(path.parent().unwrap()).unwrap();
    let old: String = (0..1_400_000).map(|n| format!("line {n:09}\n")).collect();
    fs::write(&path, old).unwrap();
    let logger = here(|fs| Logger::open(fs, path.to_str().unwrap())).unwrap();
    logger.info("one\n");
    logger.error("two");
    logger.debug("three");
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    runtime.unwrap().block_on(logger.flush());
    let log = fs::read_to_string(&path).unwrap();
    let lines: Vec<_> = log.lines().collect();
    let told = |line: &str| line.split_once("] ").unwrap().1.to_string();
    let [first, second, .., one, two] = lines[..] else {
        panic!("{log}");
    };
    let told = [&told(first), second, &told(one), &told(two)].join("|");
    assert_eq!(
        format!("{told}|{} lines|{} bytes", lines.len(), log.len()),
        go("logging.truncated")
    );
}
