#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::path::Path;
use std::time::Duration;

use attn_links::outpostssh::{Client, REMOVE_STEP_TIMEOUT, REMOVE_STEP_TIMER};
use attn_network::enrollment::Home;
use attn_rt::{CancelCtx, CtxError, clock};
use attn_test_programs::write_program;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

const SSH: &str = r#"#!/bin/sh
case "$*" in
*"-O check"*)
  echo check >> "$TEST_LOG"
  exit 0
  ;;
*"enrollment status"*)
  step=status
  ;;
*"enrollment leave"*)
  step=leave
  ;;
*"daemon stop"*)
  step=stop
  ;;
*)
  echo "unexpected ssh args: $*" >&2
  exit 2
  ;;
esac
echo "$step" >> "$TEST_LOG"
echo "$step" > "$TEST_DIR/reached-$step"
read -r _ < "$TEST_DIR/release-$step"
case "$step" in
status)
  echo '{"daemon_id":"d-outpost","home_id":"h-home","home_daemon_id":"d-home"}'
  ;;
leave)
  echo '{}'
  ;;
esac
"#;

struct StepHub {
    lines: BufReader<UnixStream>,
}

impl StepHub {
    async fn accept(listener: UnixListener) -> StepHub {
        let (stream, _) = listener.accept().await.unwrap();
        let mut hub = StepHub {
            lines: BufReader::new(stream),
        };
        let ready = hub.line().await;
        assert_eq!(ready, format!("ready {} steps", std::process::id()));
        hub.send("stepped []").await;
        hub
    }

    async fn send(&mut self, command: &str) {
        self.lines
            .get_mut()
            .write_all(format!("{command}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn line(&mut self) -> String {
        let mut read = String::new();
        self.lines.read_line(&mut read).await.unwrap();
        read.trim_end().to_string()
    }

    async fn expect_armed(&mut self, name: &str, duration: &str) -> String {
        loop {
            let line = self.line().await;
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() == 4 && parts[0] == "armed" && parts[2] == name && parts[3] == duration {
                return parts[1].to_string();
            }
        }
    }

    async fn expect_disarmed(&mut self, id: &str) {
        let expected = format!("disarmed {id}");
        loop {
            if self.line().await == expected {
                return;
            }
        }
    }

    async fn advance(&mut self, duration: &str) {
        self.send(&format!("advance {duration}")).await;
        let expected = format!("advanced {duration}");
        loop {
            if self.line().await == expected {
                return;
            }
        }
    }
}

fn mkfifo(path: &Path) {
    let cpath = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(cpath.as_ptr(), 0o600) }, 0);
}

fn make_fifos(dir: &Path) {
    for step in ["status", "leave", "stop"] {
        for kind in ["reached", "release"] {
            let path = dir.join(format!("{kind}-{step}"));
            let _ = fs::remove_file(&path);
            mkfifo(&path);
        }
    }
}

async fn await_reached(dir: &Path, step: &str) {
    let path = dir.join(format!("reached-{step}"));
    let got = tokio::task::spawn_blocking(move || fs::read_to_string(path))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(got.trim(), step);
}

async fn release_step(dir: &Path, step: &str) {
    let path = dir.join(format!("release-{step}"));
    tokio::task::spawn_blocking(move || fs::write(path, "go\n"))
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn remove_gives_each_step_its_own_timeout_and_still_bounds_a_hung_step() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("clock.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let ssh = dir.path().join("ssh");
    let log = dir.path().join("steps.log");
    write_program(&ssh, SSH, 0o700);
    let path = format!(
        "{}:{}",
        dir.path().display(),
        std::env::var("PATH").unwrap()
    );
    unsafe {
        std::env::set_var(clock::ENV_SOCKET, &socket);
        std::env::set_var("PATH", path);
        std::env::set_var("TEST_DIR", dir.path());
        std::env::set_var("TEST_LOG", &log);
    }

    let accepting = tokio::spawn(StepHub::accept(listener));
    let stepped_clock = tokio::task::spawn_blocking(clock::process).await.unwrap();
    let hub = Box::leak(Box::new(accepting.await.unwrap()));

    let client = Client::new("me@box", "/none.sock", "default");
    let home = Home {
        id: "h-home".into(),
        daemon_id: "d-home".into(),
        name: "home".into(),
        ..Home::default()
    };
    let step_limit = format!("{}s", REMOVE_STEP_TIMEOUT.as_secs());
    assert!(REMOVE_STEP_TIMEOUT > Duration::from_secs(10));

    make_fifos(dir.path());
    let slow_each_step = {
        let (client, clock, home) = (client.clone(), stepped_clock.clone(), home.clone());
        tokio::spawn(async move { client.remove(&CancelCtx::background(), &clock, &home).await })
    };

    let check_timer = hub.expect_armed(REMOVE_STEP_TIMER, &step_limit).await;
    hub.expect_disarmed(&check_timer).await;
    for step in ["status", "leave", "stop"] {
        let timer = hub.expect_armed(REMOVE_STEP_TIMER, &step_limit).await;
        await_reached(dir.path(), step).await;
        hub.advance("10s").await;
        release_step(dir.path(), step).await;
        hub.expect_disarmed(&timer).await;
    }
    slow_each_step.await.unwrap().unwrap();
    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        "check\nstatus\nleave\nstop\n"
    );

    fs::remove_file(&log).unwrap();
    make_fifos(dir.path());
    let hung_leave = {
        let (client, clock, home) = (client.clone(), stepped_clock.clone(), home.clone());
        tokio::spawn(async move { client.remove(&CancelCtx::background(), &clock, &home).await })
    };

    let check_timer = hub.expect_armed(REMOVE_STEP_TIMER, &step_limit).await;
    hub.expect_disarmed(&check_timer).await;
    let status_timer = hub.expect_armed(REMOVE_STEP_TIMER, &step_limit).await;
    await_reached(dir.path(), "status").await;
    release_step(dir.path(), "status").await;
    hub.expect_disarmed(&status_timer).await;

    let _leave_timer = hub.expect_armed(REMOVE_STEP_TIMER, &step_limit).await;
    await_reached(dir.path(), "leave").await;
    hub.advance(&step_limit).await;

    let err = hung_leave.await.unwrap().unwrap_err();
    assert_eq!(err.ended(), Some(&CtxError::DeadlineExceeded));
    assert_eq!(fs::read_to_string(&log).unwrap(), "check\nstatus\nleave\n");
}
