//! Starts and stops through processes of their own: this test binary runs again as each of them, in a home that is a
//! temporary folder. Nothing here starts a daemon; a script takes its place.
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::fs::{self, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::thread::JoinHandle;

use attn_foundation::{buildinfo, config};
use attn_machine::daemonctl::{NON_DAEMON_HOLDER, ensure, stop};
use attn_rt::{CancelCtx, Clock};
use serde_json::json;
use tempfile::TempDir;

const ROLE: &str = "DAEMONCTL_ROLE";
const GIVEN: &str = "DAEMONCTL_GIVEN";
const ANSWER: &str = "answer: ";

#[test]
fn as_another_process() {
    let given = std::env::var(GIVEN).unwrap_or_default();
    match std::env::var(ROLE).unwrap_or_default().as_str() {
        "hold" => hold(&given),
        "ensure" => run_ensure(&given),
        "stop" => {
            let stopped = runtime().block_on(stop(&config::pid_path(), "stop"));
            println!(
                "{ANSWER}{}",
                stopped.map_or_else(|err| err, |s| format!("{s:?}"))
            );
        }
        _ => {}
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Runtime::new().unwrap()
}

/// Holds the lock of the pid file until its input ends.
fn hold(says: &str) {
    let mut how = OpenOptions::new();
    how.create(true).truncate(true).write(true);
    let mut file = how.open(config::pid_path()).unwrap();
    assert_eq!(unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) }, 0);
    let own = std::process::id().to_string();
    let says = if says.is_empty() { &own } else { says };
    file.write_all(says.as_bytes()).unwrap();
    println!("ready");
    std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
}

/// The script is written here, where no other test forks while it is open for writing.
fn run_ensure(script: &str) {
    let program = format!("{}/daemon.sh", config::data_dir());
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    let (mut told, lifeline) = std::io::pipe().unwrap();
    unsafe {
        std::env::set_var("ATTN_HARNESS_DATA_DIR", config::data_dir());
        std::env::set_var("ATTN_HARNESS_LIFELINE_FD", lifeline.as_raw_fd().to_string());
    }
    let ended = runtime().block_on(ensure(
        &Clock::default(),
        &CancelCtx::background(),
        &program,
    ));
    drop(lifeline);
    let mut held = String::new();
    told.read_to_string(&mut held).unwrap();
    let ended = ended.map_or_else(|err| err, |ok| serde_json::to_string(&ok).unwrap());
    println!("{ANSWER}{}{ended}", held.replace('\n', " "));
}

struct Home(TempDir);

struct Holder {
    pid: u32,
    _output: BufReader<ChildStdout>,
    input: Option<ChildStdin>,
    collected: Option<JoinHandle<()>>,
}

impl Drop for Holder {
    fn drop(&mut self) {
        drop(self.input.take());
        self.collected.take().unwrap().join().unwrap();
    }
}

impl Holder {
    fn is_alive(&self) -> bool {
        unsafe { libc::kill(self.pid as i32, 0) == 0 }
    }
}

impl Home {
    fn new() -> Home {
        Home(tempfile::tempdir().unwrap())
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.0.path().to_str().unwrap())
    }

    fn process(&self, role: &str, given: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        for (name, _) in std::env::vars_os() {
            if name.to_string_lossy().starts_with("ATTN_") {
                command.env_remove(name);
            }
        }
        command.args(["as_another_process", "--exact", "--nocapture"]);
        command.env(ROLE, role).env(GIVEN, given);
        command.env("HOME", self.0.path());
        command.env("XDG_CONFIG_HOME", self.path("config"));
        command.env("ATTN_DATA_DIR", self.0.path());
        let path = std::env::var("PATH").unwrap();
        command.env("PATH", format!("{}:{path}", self.path("bin")));
        command
    }

    fn answer(&self, command: &mut Command) -> String {
        let ran = command.output().unwrap();
        let said = String::from_utf8(ran.stdout).unwrap();
        let answer = said.lines().find_map(|line| line.split_once(ANSWER));
        let answer = answer.unwrap_or_else(|| panic!("{said}{:?}", ran.stderr));
        answer.1.into()
    }

    fn holder(&self, says: &str) -> Holder {
        let mut child = self
            .process("hold", says)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut output = BufReader::new(child.stdout.take().unwrap());
        let ready = output.by_ref().lines().map_while(Result::ok);
        assert!(ready.into_iter().any(|line| line.ends_with("ready")));
        Holder {
            pid: child.id(),
            _output: output,
            input: child.stdin.take(),
            collected: Some(std::thread::spawn(move || drop(child.wait()))),
        }
    }

    fn stop(&self) -> String {
        self.answer(&mut self.process("stop", ""))
    }

    fn note(&self) -> String {
        fs::read_to_string(self.path("daemon-stop.json")).unwrap()
    }

    /// A systemd unit for this home, and a systemctl that runs the script.
    #[cfg(target_os = "linux")]
    fn install_unit(&self, systemctl: &str) {
        let units = self.path("config/systemd/user");
        fs::create_dir_all(&units).unwrap();
        let unit = format!("Environment=\"ATTN_DATA_DIR={}\"\n", self.path(""));
        let unit = unit.replace("/\"", "\"");
        fs::write(format!("{units}/attn.service"), unit).unwrap();
        fs::create_dir_all(self.path("bin")).unwrap();
        let program = self.path("bin/systemctl");
        let script = format!("printf '%s\\n' '#!/bin/sh' '{systemctl}' > \"$0\"; chmod +x \"$0\"");
        let written = Command::new("sh").args(["-c", &script, &program]).status();
        assert!(written.unwrap().success());
    }
}

/// Answers every request with one health, for as long as the test runs.
fn answer_health(instance: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    let health = json!({
        "status": "ok",
        "protocol": attn_protocol::PROTOCOL_VERSION,
        "source_fingerprint": buildinfo::get().source_fingerprint,
        "instance": instance,
    });
    let health = health.to_string();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let asked = BufReader::new(conn.try_clone().unwrap()).lines();
            asked.map_while(Result::ok).find(|line| line.is_empty());
            let length = health.len();
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n");
            conn.write_all((head + &health).as_bytes()).unwrap();
        }
    });
    port
}

#[test]
fn a_start_says_how_the_daemon_said_it_went() {
    for (script, want) in [
        (
            r#"echo "$1 has it" >"/dev/fd/$ATTN_HARNESS_LIFELINE_FD"; echo ready >"/dev/fd/$ATTN_DAEMON_READY_FD""#,
            r#"daemon has it {"status":"started"}"#,
        ),
        (
            "echo error:no disk >/dev/fd/$ATTN_DAEMON_READY_FD",
            "daemon startup failed: no disk",
        ),
        (
            r"printf 'error:\377\n' >/dev/fd/$ATTN_DAEMON_READY_FD",
            "daemon startup failed: \u{fffd}",
        ),
        ("exit 0", "EOF"),
        (
            "echo gone >/dev/fd/$ATTN_DAEMON_READY_FD",
            "daemon exited before signaling readiness",
        ),
    ] {
        let home = Home::new();
        let port = answer_health("default");
        let mut start = home.process("ensure", script);
        assert_eq!(home.answer(start.env("ATTN_WS_PORT", port)), want);
    }
}

#[test]
fn a_running_daemon_of_this_build_is_kept_and_another_one_replaced() {
    let home = Home::new();
    let _socket = UnixListener::bind(home.path("attn.sock")).unwrap();
    let old = home.holder("");
    let ensure = |instance| {
        let mut ensure = home.process("ensure", "echo ready >/dev/fd/$ATTN_DAEMON_READY_FD");
        home.answer(ensure.env("ATTN_WS_PORT", answer_health(instance)))
    };
    assert_eq!(ensure("default"), r#"{"status":"already_running"}"#);
    assert!(old.is_alive());
    let replaced = r#"{"status":"restarted","reason":"instance_mismatch"}"#;
    assert_eq!(ensure("other"), replaced);
    let note = format!(r#"{{"pid":{},"reason":"instance_mismatch"}}"#, old.pid);
    assert_eq!(home.note(), note);
}

#[test]
fn a_start_that_meets_another_one_waits_for_the_daemon_that_won() {
    let home = Home::new();
    let _socket = UnixListener::bind(home.path("won.sock")).unwrap();
    let script = r#"ln -s won.sock "$ATTN_DATA_DIR/attn.sock"; echo already-running >/dev/fd/$ATTN_DAEMON_READY_FD"#;
    let mut ensure = home.process("ensure", script);
    let answer = home.answer(ensure.env("ATTN_WS_PORT", answer_health("default")));
    assert_eq!(answer, r#"{"status":"already_running"}"#);
}

#[test]
fn a_stop_ends_only_the_daemon_that_holds_the_lock() {
    let home = Home::new();
    assert!(home.stop().contains("not running (no pid file)"));
    fs::write(home.path("attn.pid"), "1").unwrap();
    assert!(home.stop().contains("not running (stale pid file)"));

    let other = home.holder(NON_DAEMON_HOLDER);
    assert!(
        home.stop()
            .contains("daemon lock held by another attn process")
    );
    drop(other);

    let elsewhere = Home::new();
    let bystander = elsewhere.holder("");
    let holder = home.holder(&bystander.pid.to_string());
    let refused = format!("pid {} does not hold the daemon lock", bystander.pid);
    assert!(home.stop().contains(&refused));
    assert!(bystander.is_alive() && holder.is_alive());
    drop(holder);

    let daemon = home.holder("");
    let pid = daemon.pid;
    let stopped = format!(
        r#"StopResult {{ stopped: true, forced: false, pid: {pid}, note: "", stop_note_err: None }}"#
    );
    assert_eq!(home.stop(), stopped);
    assert!(!daemon.is_alive());
    assert_eq!(home.note(), format!(r#"{{"pid":{pid},"reason":"stop"}}"#));
}

#[cfg(target_os = "linux")]
#[test]
fn a_stop_goes_through_the_unit_that_keeps_the_daemon_running() {
    let home = Home::new();
    let daemon = home.holder("");
    home.install_unit("echo no bus; exit 1");
    let failed = "systemctl --user stop attn.service: exit status 1: no bus";
    assert_eq!(home.stop(), failed);
    assert!(daemon.is_alive());
    let asked = home.path("asked");
    home.install_unit(&format!("echo \"$@\" >> {asked}"));
    assert!(home.stop().contains("stopped: true, forced: false"));
    assert!(!daemon.is_alive());
    assert!(home.stop().contains("not running (stale pid file)"));
    let asked = fs::read_to_string(asked).unwrap();
    assert_eq!(asked, "--user stop attn.service\n".repeat(2));
}
