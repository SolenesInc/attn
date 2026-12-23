#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::Duration;

use attn_rt::{CancelCtx, CtxError, Lifetime, clock};
use tokio::sync::oneshot;

/// The test's side of the step clock's socket. The daemon ends when it closes, so it stays open for the process's life.
struct Hub(BufReader<UnixStream>);

impl Hub {
    fn accept(listener: UnixListener) -> Hub {
        let mut hub = Hub(BufReader::new(listener.accept().unwrap().0));
        hub.expect(&format!("ready {} steps", std::process::id()));
        hub.send("stepped []");
        hub
    }

    fn send(&mut self, command: &str) {
        writeln!(self.0.get_mut(), "{command}").unwrap();
    }

    fn expect(&mut self, line: &str) {
        let mut read = String::new();
        self.0.read_line(&mut read).unwrap();
        assert_eq!(read.trim_end(), line);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_a_step_clock_a_limit_shows_its_deadline_and_fired_work_belongs_to_the_lifetime() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("clock.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    unsafe { std::env::set_var(clock::ENV_SOCKET, &socket) };
    let accepting = std::thread::spawn(move || Hub::accept(listener));
    let clock = clock::process();
    let hub = Box::leak(Box::new(accepting.join().unwrap()));

    let (limited, limit) =
        clock.with_timeout(&CancelCtx::background(), "limit", Duration::from_secs(5));
    hub.expect("armed t1 limit 5s");
    assert!(limited.deadline().is_some());
    let (below, _below) = limited.with_cancel();
    assert!(below.deadline().is_some());
    hub.send("advance 5s");
    hub.expect("disarmed t1");
    hub.expect("advanced 5s");
    assert_eq!(below.err(), Some(CtxError::DeadlineExceeded));
    drop(limit);
    let (_, unused) =
        clock.with_timeout(&CancelCtx::background(), "unused", Duration::from_secs(5));
    hub.expect("armed t2 unused 5s");
    drop(unused);
    hub.expect("disarmed t2");

    let (_, early) = clock.with_timeout(&CancelCtx::background(), "early", Duration::from_secs(5));
    hub.expect("armed t3 early 5s");
    early.cancel();
    clock.receipt("cancelled");
    hub.expect("disarmed t3");
    hub.expect("receipt cancelled");
    drop(early);

    let life = Lifetime::new();
    let (finish, finished) = oneshot::channel::<()>();
    let (start, started) = oneshot::channel::<()>();
    let receipts = clock.clone();
    let work = life.after_func(&clock, "work", Duration::from_secs(1), move || {
        Box::pin(async move {
            start.send(()).unwrap();
            finished.await.unwrap();
            receipts.receipt("worked");
        })
    });
    hub.expect("armed t4 work 1s");
    hub.send("fire work");
    hub.expect("disarmed t4");
    started.await.unwrap();
    assert_eq!(life.stragglers(), "work x1");
    assert!(!work.stop());
    finish.send(()).unwrap();
    hub.expect("receipt worked");
    hub.expect("fired work");

    let held = clock.hold();
    hub.expect("busy");
    let owns_a_hold = life.after_func(&clock, "holding", Duration::from_secs(1), move || {
        Box::pin(async move { drop(held) })
    });
    hub.expect("armed t5 holding 1s");
    drop(owns_a_hold);
    hub.expect("disarmed t5");
    hub.expect("idle");

    life.end();
    life.wait(|_| {}).await;
    life.after_func(&clock, "late", Duration::ZERO, || {
        Box::pin(async { panic!("ran after the stop") })
    })
    .detach();
    assert_eq!(
        tokio::runtime::Handle::current()
            .metrics()
            .num_alive_tasks(),
        0
    );
}
