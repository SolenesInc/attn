#![allow(clippy::disallowed_methods)]

use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::process::Stdio;
use std::time::Duration;

const AS_DAEMON: &str = "ATTN_RT_OPEN_FILES_DAEMON";
const SOFT: libc::rlim_t = 256;

fn main() {
    attn_rt::process::launch_if_asked();
    if std::env::var_os(AS_DAEMON).is_some() {
        daemon();
        return;
    }
    let started = std::time::Instant::now();
    println!("\nrunning 1 test");
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("daemon");
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let mut daemon = std::process::Command::new(&program);
    daemon.env(AS_DAEMON, "1");
    unsafe {
        daemon.pre_exec(|| {
            let mut limit = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit);
            limit.rlim_cur = SOFT;
            match libc::setrlimit(libc::RLIMIT_NOFILE, &limit) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    let ran = daemon.output().unwrap();
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(
        ran.status.success(),
        "{said}{}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(
        said,
        "held 512 files\nits program saw 256, named itself named, and died of SIGPIPE\na missing program is refused as a direct start refuses it\nits program found what was handed to it, and nothing else\nits program saw 256 with another build in the daemon's place\n"
    );
    println!("test a_daemon_started_with_256_files_holds_more_and_gives_its_programs_256 ... ok");
    println!(
        "\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in {:.2}s\n",
        started.elapsed().as_secs_f64()
    );
}

fn daemon() {
    attn_rt::process::raise_open_files();
    let held: Vec<std::fs::File> = (0..2 * SOFT)
        .map(|_| std::fs::File::open("/dev/null").unwrap())
        .collect();
    println!("held {} files", held.len());
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let limit = Duration::from_secs(60);
        let mut shell = attn_rt::process::command("/bin/sh");
        shell
            .arg0("named")
            .args([
                "-c",
                "ulimit -Sn; echo \"$0\"; kill -PIPE $$; echo survived",
            ])
            .stdout(Stdio::piped());
        let ran = attn_rt::process::spawn(limit, shell)
            .await
            .unwrap()
            .wait_with_output()
            .await
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&ran.stdout), "256\nnamed\n");
        assert_eq!(ran.status.signal(), Some(libc::SIGPIPE));
        println!("its program saw 256, named itself named, and died of SIGPIPE");
        let missing = "/nonexistent/attn-rt-open-files";
        let refused = attn_rt::process::spawn(limit, attn_rt::process::command(missing))
            .await
            .unwrap_err();
        let direct = std::process::Command::new(missing).spawn().unwrap_err();
        assert_eq!(
            (refused.kind(), refused.raw_os_error()),
            (direct.kind(), direct.raw_os_error())
        );
        println!("a missing program is refused as a direct start refuses it");
        finds_only_what_is_handed_to_it().await;
        println!("its program found what was handed to it, and nothing else");
        let this = std::env::current_exe().unwrap();
        let other = this.with_file_name("other");
        std::fs::copy("/bin/sh", &other).unwrap();
        std::fs::rename(other, this).unwrap();
        assert_eq!(said_by("ulimit -Sn", |_| {}).await, "256\n");
        finds_only_what_is_handed_to_it().await;
        println!("its program saw 256 with another build in the daemon's place");
    });
    drop(held);
}

async fn said_by(script: &str, with: impl FnOnce(&mut attn_rt::process::Command)) -> String {
    let mut shell = attn_rt::process::command("/bin/sh");
    shell.args(["-c", script]).stdout(Stdio::piped());
    with(&mut shell);
    let child = attn_rt::process::spawn(Duration::from_secs(60), shell).await;
    let ran = child.unwrap().wait_with_output().await.unwrap();
    String::from_utf8(ran.stdout).unwrap()
}

/// A Mac opens a pipe, a socket and what it accepts so that a process started at that instant inherits them. The
/// descriptor that dup makes stays that way.
async fn finds_only_what_is_handed_to_it() {
    let (mut from, handed) = std::io::pipe().unwrap();
    let fd = handed.as_raw_fd();
    let inheritable = unsafe { libc::dup(1) };
    let script = format!("echo handed >&3; [ -e /dev/fd/{inheritable} ] && echo leaked; :");
    let said = said_by(&script, |shell| {
        shell.hands_over(1);
        let into_place = move || match unsafe { libc::dup2(fd, 3) } {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        };
        unsafe { shell.pre_exec(into_place) };
    });
    let said = said.await;
    unsafe { libc::close(inheritable) };
    if !cfg!(target_os = "linux") {
        assert_eq!(said, "");
    }
    drop(handed);
    let mut got = String::new();
    from.read_to_string(&mut got).unwrap();
    assert_eq!(got, "handed\n");
}
