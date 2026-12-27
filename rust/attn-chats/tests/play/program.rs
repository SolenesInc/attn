//! The program that a chat runs in a play: it hands the play each line it reads, and writes what the play says.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::FromRawFd;
use std::os::unix::fs::symlink;
use std::os::unix::net::UnixStream;
use std::path::Path;

use serde_json::{Value, json};

use super::link_kept;

/// The script that attn starts, linked into `bin` of a play's root. It moves the program's pipes aside, as a test prints
/// its own words to stdout.
const SCRIPT: &str = r#"#!/bin/sh
root="${0%/bin/agent}"
printf '%s\0' "$@" > "$root/argv.$$"
env > "$root/env.$$"
ATTN_PLAY_PROGRAM="$root" exec "$root/bin/test" --exact program --nocapture 3<&0 4>&1 >/dev/null
"#;

pub fn install(root: &Path) {
    let bin = root.join("bin");
    std::fs::create_dir(&bin).unwrap();
    symlink(std::env::current_exe().unwrap(), bin.join("test")).unwrap();
    link_kept(&bin.join("agent"), SCRIPT);
}

extern "C" fn end(_: libc::c_int) {
    unsafe { libc::_exit(0) }
}

/// Ends with 0 also when it is told to end by a signal, as either may come first.
pub fn run(root: &str) {
    unsafe { libc::signal(libc::SIGTERM, end as *const () as libc::sighandler_t) };
    let root = Path::new(root);
    let id = std::process::id();
    let given = |name: &str| {
        let path = root.join(format!("{name}.{id}"));
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::remove_file(path).unwrap();
        text
    };
    let argv: Vec<String> = given("argv")
        .split_terminator('\0')
        .map(Into::into)
        .collect();
    let env: Vec<String> = given("env").lines().map(Into::into).collect();
    let cwd = std::env::current_dir().unwrap();
    let mut play = UnixStream::connect(root.join("play.sock")).unwrap();
    let hello = json!({"program": id, "host": std::os::unix::process::parent_id(), "argv": argv, "env": env, "cwd": cwd});
    writeln!(play, "{hello}").unwrap();
    let (stdin, mut stdout) = unsafe { (File::from_raw_fd(3), File::from_raw_fd(4)) };
    let mut tells = play.try_clone().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stdin).lines() {
            let read = json!({"read": line.unwrap()});
            writeln!(tells, "{read}").unwrap();
        }
        let _ = writeln!(tells, "{}", json!({"eof": true}));
    });
    for order in BufReader::new(play).lines() {
        let Ok(order) = order else { break };
        let order: Value = serde_json::from_str(&order).unwrap();
        if let Some(text) = order["write"].as_str() {
            if stdout.write_all(text.as_bytes()).is_err() {
                break;
            }
        } else if let Some(text) = order["stderr"].as_str() {
            std::io::stderr().write_all(text.as_bytes()).unwrap();
        } else if let Some(code) = order["exit"].as_i64() {
            std::process::exit(code as i32);
        }
    }
    std::process::exit(0);
}
