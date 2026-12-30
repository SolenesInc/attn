#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

#[expect(
    dead_code,
    reason = "shared test world includes helpers used by other integration tests"
)]
mod world;

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use attn_machine::supervise::{
    DISCONNECT_GRACE, Exit, GIVE_UP_AFTER, Options, Park, Phase, Process, RESTART_BACKOFF,
    STABLE_CONNECTION, START_DEADLINE, Snapshot, StartFunc, StartRequest, SuperviseError,
    Supervisor,
};
use attn_rt::{BoxFuture, CancelCtx, golang};
use parking_lot::Mutex;
use tokio::sync::{mpsc, watch};
use world::{StepClock, soon, step_clock};

const RESTART: &str = "supervise-restart";
const DEADLINE: &str = "supervise-start-deadline";
const GRACE: &str = "supervise-disconnect-grace";
const STABLE: &str = "supervise-stable";
const NAME: &str = "fixture";
const MOMENT: Duration = Duration::from_millis(1);

struct Fake {
    exit: watch::Sender<Option<Exit>>,
    kills: mpsc::UnboundedSender<u64>,
    generation: u64,
    lingers: bool,
}

impl Fake {
    fn exit(&self, error: &str) {
        let error = error.into();
        self.exit.send_replace(Some(Exit {
            error,
            ..Exit::default()
        }));
    }
}

impl Process for Fake {
    fn wait(&self) -> BoxFuture<Exit> {
        let mut exit = self.exit.subscribe();
        Box::pin(async move {
            let ended = exit.wait_for(Option::is_some).await;
            ended.unwrap().clone().unwrap()
        })
    }

    fn kill(&self) -> Result<(), String> {
        self.kills.send(self.generation).unwrap();
        if !self.lingers {
            self.exit("signal: killed");
        }
        Ok(())
    }
}

/// Starts fake processes, and tells the test of each start and kill.
struct Launcher {
    start: StartFunc,
    started: mpsc::UnboundedReceiver<Arc<Fake>>,
    kills: mpsc::UnboundedReceiver<u64>,
}

impl Launcher {
    fn new(lingers: bool, failures: usize) -> Launcher {
        let (tell, started) = mpsc::unbounded_channel();
        let (kills, killed) = mpsc::unbounded_channel();
        let failures = Mutex::new(failures);
        let start = move |request: StartRequest| -> BoxFuture<Result<Arc<dyn Process>, String>> {
            if let Some(mut log) = request.log {
                writeln!(log, "generation {} speaking", request.generation).unwrap();
            }
            let mut failures = failures.lock();
            if *failures > 0 {
                *failures -= 1;
                return Box::pin(std::future::ready(Err("bun missing".into())));
            }
            let fake = Arc::new(Fake {
                exit: watch::Sender::new(None),
                kills: kills.clone(),
                generation: request.generation,
                lingers,
            });
            tell.send(fake.clone()).unwrap();
            Box::pin(std::future::ready(Ok(fake as Arc<dyn Process>)))
        };
        Launcher {
            start: Arc::new(start),
            started,
            kills: killed,
        }
    }

    async fn next(&mut self) -> Arc<Fake> {
        soon("a start", self.started.recv()).await.unwrap()
    }

    async fn killed(&mut self) -> u64 {
        soon("a kill", self.kills.recv()).await.unwrap()
    }

    fn is_quiet(&mut self) -> bool {
        self.started.try_recv().is_err() && self.kills.try_recv().is_err()
    }
}

struct Supervised {
    supervisor: Supervisor,
    parked: mpsc::UnboundedReceiver<Snapshot>,
}

fn supervised(clock: &StepClock, log_dir: Option<String>) -> Supervised {
    let (gave_up, parked) = mpsc::unbounded_channel();
    let supervisor = Supervisor::new(Options {
        clock: clock.clock(),
        log_dir,
        on_change: None,
        on_give_up: Some(Arc::new(move |_, snapshot| {
            gave_up.send(snapshot).unwrap();
            Box::pin(std::future::ready(()))
        })),
        logf: Arc::new(|_| {}),
        connected_on_start: false,
    });
    Supervised { supervisor, parked }
}

impl Supervised {
    async fn snapshot(&self) -> Snapshot {
        self.supervisor.snapshot(NAME).await.unwrap()
    }

    /// Ends each process that starts until the supervisor gives up.
    async fn park(&mut self, clock: &mut StepClock, launcher: &mut Launcher) {
        for attempt in 0..GIVE_UP_AFTER {
            launcher.next().await.exit("crash");
            let wait = RESTART_BACKOFF[attempt.min(RESTART_BACKOFF.len() - 1)];
            assert_eq!(clock.armed(RESTART).await, golang::duration_string(wait));
            let waiting = self.snapshot().await;
            assert_eq!(waiting.phase, Phase::Backoff);
            assert_eq!(waiting.restart_attempt, attempt + 1);
            assert_eq!(waiting.next_restart_at, Some(clock.clock().now() + wait));
            clock.advance(wait).await;
        }
        launcher.next().await.exit("crash");
        let parked = soon("the park", self.parked.recv()).await.unwrap();
        assert_eq!(parked.phase, Phase::Parked);
        assert_eq!(parked.last_exit.unwrap().error, "crash");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_child_that_never_stays_waits_longer_each_time_and_is_given_up_on() {
    let mut clock = step_clock().await;
    let mut launcher = Launcher::new(false, 0);
    let mut s = supervised(&clock, None);
    s.supervisor
        .ensure(NAME, launcher.start.clone())
        .await
        .unwrap();
    s.park(&mut clock, &mut launcher).await;
    let refused = s
        .supervisor
        .ensure_unless_parked(NAME, launcher.start.clone());
    assert_eq!(refused.await, Err(SuperviseError::Parked));

    s.supervisor.stop(NAME).await;
    assert_eq!(s.snapshot().await.restart_attempt, 0);
    s.supervisor
        .ensure(NAME, launcher.start.clone())
        .await
        .unwrap();
    launcher.next().await.exit("crash");
    assert_eq!(clock.armed(RESTART).await, "250ms");
    s.supervisor.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_start_that_fails_is_tried_again_and_the_log_keeps_every_generation() {
    let mut clock = step_clock().await;
    let mut launcher = Launcher::new(false, 1);
    let dir = tempfile::tempdir().unwrap();
    let logs = dir.path().join("logs");
    let s = supervised(&clock, Some(logs.to_str().unwrap().into()));
    let failed = s.supervisor.ensure(NAME, launcher.start.clone()).await;
    assert_eq!(failed.unwrap_err().to_string(), "bun missing");
    let waiting = s.snapshot().await;
    assert_eq!((waiting.phase, waiting.running), (Phase::Backoff, false));
    clock.armed(RESTART).await;
    clock.advance(RESTART_BACKOFF[0]).await;
    launcher.next().await;
    assert_eq!(s.snapshot().await.phase, Phase::Starting);
    let log = std::fs::read_to_string(logs.join("fixture.log")).unwrap();
    for line in [
        "starting fixture generation 1 ===\ngeneration 1 speaking\n",
        "starting fixture generation 2 ===\ngeneration 2 speaking\n",
    ] {
        assert!(log.contains(line), "{log}");
    }
    s.supervisor.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn only_a_stable_connection_clears_the_attempts() {
    let mut clock = step_clock().await;
    let mut launcher = Launcher::new(false, 0);
    let s = supervised(&clock, None);
    s.supervisor
        .ensure(NAME, launcher.start.clone())
        .await
        .unwrap();
    launcher.next().await.exit("crash");
    clock.armed(RESTART).await;
    clock.advance(RESTART_BACKOFF[0]).await;
    launcher.next().await;
    let nobody = CancelCtx::background();
    let connected = s.supervisor.await_connected(&nobody, NAME, 2);
    let (noted, connected) = tokio::join!(s.supervisor.note_connected(NAME, 2), connected);
    assert_eq!((noted, connected), (true, Ok(())));
    assert!(!s.supervisor.note_connected(NAME, 1).await);
    clock.armed(STABLE).await;
    clock.advance(STABLE_CONNECTION - MOMENT).await;
    assert_eq!(s.snapshot().await.restart_attempt, 1);
    clock.advance(MOMENT).await;
    let stable = s.snapshot().await;
    assert_eq!((stable.restart_attempt, stable.connected()), (0, true));
    s.supervisor.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_child_has_a_while_to_connect_and_a_shorter_one_to_connect_again() {
    let mut clock = step_clock().await;
    let mut launcher = Launcher::new(false, 0);
    let s = supervised(&clock, None);
    s.supervisor
        .ensure(NAME, launcher.start.clone())
        .await
        .unwrap();
    launcher.next().await;
    clock.armed(DEADLINE).await;
    clock.advance(START_DEADLINE - MOMENT).await;
    assert!(launcher.is_quiet());
    assert!(s.supervisor.note_connected(NAME, 1).await);
    clock.advance(MOMENT).await;
    s.supervisor.note_disconnected(NAME, 1).await;
    clock.advance(DISCONNECT_GRACE - MOMENT).await;
    assert!(s.supervisor.note_connected(NAME, 1).await);
    clock.advance(MOMENT).await;
    assert!(launcher.is_quiet());

    s.supervisor.note_disconnected(NAME, 1).await;
    clock.armed(GRACE).await;
    clock.advance(DISCONNECT_GRACE).await;
    assert_eq!(launcher.killed().await, 1);
    clock.armed(RESTART).await;
    let exit = s.snapshot().await.last_exit.unwrap();
    assert_eq!(exit.error, "stopped after 5s without a connection");
    clock.advance(RESTART_BACKOFF[0]).await;
    launcher.next().await;
    clock.armed(DEADLINE).await;
    clock.advance(START_DEADLINE).await;
    assert_eq!(launcher.killed().await, 2);
    s.supervisor.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_child_stopped_on_purpose_stays_stopped() {
    let mut clock = step_clock().await;
    let mut launcher = Launcher::new(false, 0);
    let s = supervised(&clock, None);
    let start = || launcher.start.clone();
    s.supervisor.ensure(NAME, start()).await.unwrap();
    s.supervisor.ensure("other", start()).await.unwrap();
    s.supervisor.stop(NAME).await;
    let stopped = s.snapshot().await;
    assert_eq!((stopped.phase, stopped.running), (Phase::Stopped, false));
    assert!(!s.supervisor.note_connected(NAME, 1).await);
    let nobody = CancelCtx::background();
    let ended = s.supervisor.await_connected(&nobody, NAME, 1);
    let why = r#""fixture" was stopped before it connected"#;
    assert_eq!(ended.await, Err(why.into()));
    s.supervisor.shutdown().await;
    let refused = s.supervisor.ensure("third", start()).await.unwrap_err();
    let why = r#"supervise: supervisor is shut down, cannot start "third""#;
    assert_eq!(refused.to_string(), why);
    assert_eq!([launcher.killed().await, launcher.killed().await], [1, 1]);
    launcher.next().await;
    launcher.next().await;
    clock.advance(Duration::from_hours(1)).await;
    assert!(launcher.is_quiet());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_starts_the_new_child_once_whatever_the_old_one_was_doing() {
    let mut clock = step_clock().await;
    for before in [Phase::Starting, Phase::Backoff, Phase::Parked] {
        let mut old = Launcher::new(false, 0);
        let mut new = Launcher::new(false, 0);
        let mut s = supervised(&clock, None);
        s.supervisor.ensure(NAME, old.start.clone()).await.unwrap();
        match before {
            Phase::Backoff => {
                old.next().await.exit("crash");
                clock.armed(RESTART).await;
            }
            Phase::Parked => s.park(&mut clock, &mut old).await,
            _ => drop(old.next().await),
        }
        let was = s.snapshot().await;
        assert_eq!(was.phase, before);
        let generation = s.supervisor.restart(NAME, new.start.clone()).await.unwrap();
        if was.running {
            assert_eq!(old.killed().await, was.generation);
        }
        let is = s.snapshot().await;
        assert_eq!((is.phase, is.running), (Phase::Starting, true));
        assert_eq!((is.generation, is.restart_attempt), (generation, 0));
        assert!(generation > was.generation && is.parked_at.is_none());
        assert!(!s.supervisor.note_connected(NAME, was.generation).await);
        assert!(s.supervisor.note_connected(NAME, generation).await);
        clock.advance(Duration::from_hours(1)).await;
        assert_eq!(new.next().await.generation, generation);
        assert!(new.is_quiet() && old.is_quiet());
        s.supervisor.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_waits_until_the_old_process_is_gone() {
    let clock = step_clock().await;
    let mut old = Launcher::new(true, 0);
    let mut new = Launcher::new(false, 0);
    let s = supervised(&clock, None);
    s.supervisor.ensure(NAME, old.start.clone()).await.unwrap();
    let lingers = old.next().await;
    let (supervisor, start) = (s.supervisor.clone(), new.start.clone());
    let restarting = tokio::spawn(async move { supervisor.restart(NAME, start).await });
    assert_eq!(old.killed().await, 1);
    assert!(new.is_quiet());
    lingers.exit("signal: killed");
    let generation = soon("the restart", restarting).await.unwrap().unwrap();
    assert_eq!(new.next().await.generation, generation);
    s.supervisor.shutdown().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_park_of_the_last_daemon_is_taken_over() {
    let clock = step_clock().await;
    let mut launcher = Launcher::new(false, 0);
    let s = supervised(&clock, None);
    let park = Park {
        restart_attempt: 3,
        ..Park::default()
    };
    s.supervisor.adopt_parked(NAME, park.clone()).await.unwrap();
    let kept = s.snapshot().await;
    assert_eq!((kept.phase, kept.restart_attempt), (Phase::Parked, 3));
    assert!(s.supervisor.adopt_parked(NAME, park.clone()).await.is_err());
    assert!(s.supervisor.adopt_parked("a/b", park).await.is_err());
    s.supervisor
        .ensure(NAME, launcher.start.clone())
        .await
        .unwrap();
    launcher.next().await;
    assert_eq!(s.snapshot().await.restart_attempt, 0);
    s.supervisor.shutdown().await;
}
