//! What a test controls outside the crate: the step clock, and a guard that turns a wait for nothing into a failure.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::OnceLock;
use std::time::Duration;

use attn_rt::{Clock, clock, golang};
use tokio::sync::{Mutex, MutexGuard, mpsc};

/// Healthy waits take milliseconds. No test needs it to pass: it turns a wait for nothing into a failure that says so.
const STUCK: Duration = Duration::from_secs(60);

pub async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    tokio::time::timeout(STUCK, wait)
        .await
        .unwrap_or_else(|_| panic!("waited {STUCK:?} for {what}"))
}

/// The one clock of the process, which moves only when a test tells it to. A test holds it until it ends.
pub struct StepClock {
    hub: UnixStream,
    lines: mpsc::UnboundedReceiver<String>,
    /// Name and wait of each armed timer.
    armed: BTreeMap<String, (String, String)>,
    busy: bool,
}

pub async fn step_clock() -> MutexGuard<'static, StepClock> {
    static CLOCK: OnceLock<Mutex<StepClock>> = OnceLock::new();
    CLOCK
        .get_or_init(|| Mutex::new(StepClock::start()))
        .lock()
        .await
}

impl StepClock {
    fn start() -> StepClock {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("clock.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        unsafe { std::env::set_var(clock::ENV_SOCKET, &socket) };
        let (told, lines) = mpsc::unbounded_channel();
        let accepting = std::thread::spawn(move || {
            let mut hub = listener.accept().unwrap().0;
            let mut said = BufReader::new(hub.try_clone().unwrap()).lines();
            said.next().unwrap().unwrap();
            writeln!(hub, "stepped []").unwrap();
            std::thread::spawn(move || said.for_each(|line| drop(told.send(line.unwrap()))));
            hub
        });
        clock::process();
        StepClock {
            hub: accepting.join().unwrap(),
            lines,
            armed: BTreeMap::new(),
            busy: false,
        }
    }

    pub fn clock(&self) -> Clock {
        clock::process()
    }

    async fn read(&mut self) -> String {
        let line = soon("the step clock", self.lines.recv()).await.unwrap();
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["armed", id, name, after] => {
                let armed = (name.to_string(), after.to_string());
                self.armed.insert(id.into(), armed);
            }
            ["disarmed", id] => {
                self.armed.remove(id);
            }
            ["busy"] => self.busy = true,
            ["idle"] => self.busy = false,
            _ => {}
        }
        line
    }

    async fn command(&mut self, command: &str, answer: &str) {
        writeln!(self.hub, "{command}").unwrap();
        while !self.read().await.starts_with(answer) {}
    }

    /// Waits until a timer of the name is armed, and returns how long it was armed for.
    pub async fn armed(&mut self, name: &str) -> String {
        self.command("now", "now ").await;
        loop {
            if let Some((_, after)) = self.armed.values().find(|(armed, _)| armed == name) {
                return after.clone();
            }
            self.read().await;
        }
    }

    /// Moves the clock, and returns once the work of every timer that it passed has ended.
    pub async fn advance(&mut self, by: Duration) {
        let by = golang::duration_string(by);
        self.command(&format!("advance {by}"), &format!("advanced {by}"))
            .await;
    }

    /// Waits until nothing holds the clock.
    pub async fn settled(&mut self) {
        self.command("now", "now ").await;
        while self.busy {
            self.read().await;
        }
    }
}
