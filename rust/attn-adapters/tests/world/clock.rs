//! The one clock of the process, which moves only when a test tells it to.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};

use attn_rt::{Clock, clock};
use tokio::sync::mpsc;

use super::soon;

pub struct StepClock {
    hub: UnixStream,
    lines: mpsc::UnboundedReceiver<String>,
    /// How often a timer of each name was armed.
    armings: HashMap<String, usize>,
    busy: bool,
}

impl StepClock {
    /// Only a test binary of one test may start it.
    pub fn start() -> StepClock {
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
            armings: HashMap::new(),
            busy: false,
        }
    }

    pub fn clock(&self) -> Clock {
        clock::process()
    }

    async fn read(&mut self) -> String {
        let line = soon("the step clock", self.lines.recv()).await.unwrap();
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["armed", _, name, _] => *self.armings.entry(name.into()).or_default() += 1,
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

    /// How often a timer of the name was armed until now.
    pub async fn armings(&mut self, name: &str) -> usize {
        self.command("now", "now ").await;
        self.armings.get(name).copied().unwrap_or_default()
    }

    /// Waits until a timer of the name was armed more often than that.
    pub async fn armed_since(&mut self, name: &str, armings: usize) {
        while self.armings.get(name).copied().unwrap_or_default() <= armings {
            self.read().await;
        }
    }

    /// Moves the clock, and returns once the work of every timer that it passed has ended.
    pub async fn advance(&mut self, by: &str) {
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
