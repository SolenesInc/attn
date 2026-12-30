#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::time::{Duration, SystemTime};

use attn_rt::{CancelCtx, CtxError, Lifetime, clock, golang};
use tokio::sync::oneshot;

/// A step that the clock took before the process connected, back in time.
const STARTS_BACK: Duration = Duration::from_secs(10 * 365 * 24 * 60 * 60);

/// The test's side of the step clock's socket. The daemon ends when it closes, so it stays open for the process's life.
struct Hub(BufReader<UnixStream>);

impl Hub {
    fn accept(listener: UnixListener) -> Hub {
        let mut hub = Hub(BufReader::new(listener.accept().unwrap().0));
        hub.expect(&format!("ready {} steps", std::process::id()));
        let back = STARTS_BACK.as_nanos();
        hub.send(&format!(
            r#"stepped [{{"At":"2026-01-02T03:04:05Z","By":-{back}}}]"#
        ));
        hub
    }

    fn send(&mut self, command: &str) {
        writeln!(self.0.get_mut(), "{command}").unwrap();
    }

    fn line(&mut self) -> String {
        let mut read = String::new();
        self.0.read_line(&mut read).unwrap();
        read.trim_end().to_string()
    }

    fn expect(&mut self, line: &str) {
        assert_eq!(self.line(), line);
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
    let minute = Duration::from_secs(60);
    for now in [clock.now(), clock.wall()] {
        let back = SystemTime::now().duration_since(now).unwrap();
        assert!(
            back.abs_diff(STARTS_BACK) < minute,
            "the clock is {back:?} back"
        );
    }

    let (limited, limit) =
        clock.with_timeout(&CancelCtx::background(), "limit", Duration::from_secs(5));
    hub.expect("armed t1 limit 5s");
    assert!(limited.deadline().is_some());
    let (below, _below) = limited.with_cancel();
    assert!(below.deadline().is_some());
    hub.send("advance 5s");
    hub.expect("disarmed t1");
    hub.expect("busy");
    hub.expect("advanced 5s");
    hub.expect("idle");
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
    hub.expect("busy");
    started.await.unwrap();
    assert_eq!(life.stragglers(), "work x1");
    assert!(!work.stop());
    finish.send(()).unwrap();
    hub.expect("receipt worked");
    hub.expect("fired work");
    hub.expect("idle");

    let held = clock.hold();
    let taken_at = line!() - 1;
    hub.expect("busy");
    hub.send("holders");
    let holders = hub.line();
    let named = format!("holders [\"{}:{taken_at}:", file!());
    assert!(holders.starts_with(&named), "{holders}");
    let owns_a_hold = life.after_func(&clock, "holding", Duration::from_secs(1), move || {
        Box::pin(async move { drop(held) })
    });
    hub.expect("armed t5 holding 1s");
    drop(owns_a_hold);
    hub.expect("disarmed t5");
    hub.expect("idle");

    let (working, work) = clock.hold_under(&CancelCtx::background());
    hub.expect("busy");
    let (below, _below) = working.with_cancel();
    let away = clock::let_go(&below.without_cancel());
    hub.expect("idle");
    drop(away);
    hub.expect("busy");
    let away = clock::let_go(&working);
    hub.expect("idle");
    drop(clock::let_go(&below));
    drop(away);
    hub.expect("busy");
    let away = clock::let_go(&working);
    hub.expect("idle");
    drop(work);
    drop(away);
    drop(clock::let_go(&CancelCtx::background()));

    let minutes = |n: u64| Duration::from_secs(n * 60);
    let hour_ahead = clock.wall() + minutes(60);
    let mut at = clock.new_timer_at("at", hour_ahead);
    let armed = hub.line();
    let after = armed.strip_prefix("armed t6 at ").expect(&armed);
    let after = golang::parse_duration(after).unwrap();
    assert!(
        after <= minutes(60) && after > minutes(59),
        "an hour of the clock's wall time ahead is {after:?}"
    );
    hub.send("advance 1h0m0s");
    hub.expect("disarmed t6");
    hub.expect("advanced 1h0m0s");
    at.fired().await;
    let mut past = clock.new_timer_at("past", hour_ahead - minutes(1));
    past.fired().await;
    let receipts = clock.clone();
    life.after_func_at(&clock, "past-work", hour_ahead - minutes(1), move || {
        Box::pin(async move { receipts.receipt("past work") })
    })
    .detach();
    hub.expect("receipt past work");

    life.end();
    life.wait(|_| {}).await;
    let alive = || {
        let runtime = tokio::runtime::Handle::current();
        runtime.metrics().num_alive_tasks()
    };
    let ending = alive();
    life.after_func(&clock, "late", Duration::ZERO, || {
        Box::pin(async { panic!("ran after the stop") })
    })
    .detach();
    assert!(alive() <= ending, "work started after the stop");
}
