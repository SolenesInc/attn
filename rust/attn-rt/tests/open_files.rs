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
        "its program found each of the 40 descriptors handed to it\nits program was started in / and entered its folder by itself\nheld 512 files\nits program saw 256, named itself named, and died of SIGPIPE\na missing program is refused as a direct start refuses it\nits program found what was handed to it, and nothing else\nits program saw 256 with another build in the daemon's place\n"
    );
    println!("test a_daemon_started_with_256_files_holds_more_and_gives_its_programs_256 ... ok");
    println!(
        "\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in {:.2}s\n",
        started.elapsed().as_secs_f64()
    );
}

fn daemon() {
    attn_rt::process::raise_open_files();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        finds_all_that_is_handed_to_it().await;
        println!("its program found each of the 40 descriptors handed to it");
        enters_its_folder_after_the_start().await;
        println!("its program was started in / and entered its folder by itself");
    });
    let held: Vec<std::fs::File> = (0..2 * SOFT)
        .map(|_| std::fs::File::open("/dev/null").unwrap())
        .collect();
    println!("held {} files", held.len());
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

/// While the daemon has few files open, the pipes of a start get the low numbers that are handed over.
async fn finds_all_that_is_handed_to_it() {
    const HANDED: i32 = 40;
    let (mut from, handed) = std::io::pipe().unwrap();
    let above = unsafe { libc::fcntl(handed.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3 + HANDED) };
    drop(handed);
    let into_place = move || {
        for at in 3..3 + HANDED {
            if unsafe { libc::dup2(above, at) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    };
    let script = "n=3; while [ $n -lt 43 ]; do echo $n > /dev/fd/$n; n=$((n+1)); done";
    said_by(script, |shell| {
        shell.hands_over(HANDED);
        unsafe { shell.pre_exec(into_place) };
    })
    .await;
    let mut missing = attn_rt::process::command("/nonexistent/attn-rt-open-files");
    missing.hands_over(HANDED);
    unsafe { missing.pre_exec(into_place) };
    let refused = attn_rt::process::spawn(Duration::from_secs(60), missing).await;
    assert_eq!(refused.unwrap_err().raw_os_error(), Some(libc::ENOENT));
    unsafe { libc::close(above) };
    let mut got = String::new();
    from.read_to_string(&mut got).unwrap();
    let want: String = (3..3 + HANDED).map(|at| format!("{at}\n")).collect();
    assert_eq!(got, want);
}

/// No test can make a folder that never answers. This shows that a start is over, and its lock free, before the folder is
/// entered.
async fn enters_its_folder_after_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let real = std::fs::canonicalize(dir.path()).unwrap();
    let in_root = || {
        let mut found = [const { std::mem::MaybeUninit::<libc::stat>::uninit() }; 2];
        let [here, root] = &mut found;
        let same = unsafe {
            libc::stat(c".".as_ptr(), here.as_mut_ptr()) == 0
                && libc::stat(c"/".as_ptr(), root.as_mut_ptr()) == 0
                && here.assume_init_ref().st_ino == root.assume_init_ref().st_ino
                && here.assume_init_ref().st_dev == root.assume_init_ref().st_dev
        };
        match same {
            true => Ok(()),
            false => Err(std::io::Error::from_raw_os_error(libc::EXDEV)),
        }
    };
    let said = said_by("pwd -P; echo \"$ATTN_RT_LAUNCH_DIR\"", |shell| {
        shell.current_dir(dir.path());
        unsafe { shell.pre_exec(in_root) };
    });
    assert_eq!(said.await, format!("{}\n\n", real.display()));
    let mut nowhere = attn_rt::process::command("/bin/sh");
    nowhere.current_dir(dir.path().join("missing"));
    let refused = attn_rt::process::spawn(Duration::from_secs(60), nowhere).await;
    assert_eq!(refused.unwrap_err().raw_os_error(), Some(libc::ENOENT));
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
