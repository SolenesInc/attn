//! The other mechanism in D4: one function over the whole list, run in a worker thread with its
//! own VM and its own copy of the data. The drawing thread sends changes and takes back the order.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

use rune_luau::{Data, Script, ScriptOptions, Sources};

use crate::fences;
use crate::store::Change;

/// What the worker should order after taking the changes.
#[derive(Clone, Copy)]
pub(crate) enum Whole {
    Sessions,
    Chats { open: usize },
}

struct Ask {
    changes: Vec<Change>,
    whole: Whole,
}

/// The worker's answer: the order, and what the worker spent on it.
pub(crate) struct Answer {
    pub(crate) keys: Vec<Data>,
    pub(crate) cpu_ms: f64,
    pub(crate) copy_ms: f64,
    pub(crate) gc: super::gc::Seen,
    pub(crate) memory: usize,
}

pub(crate) struct Worker {
    asks: Option<Sender<Ask>>,
    answers: Receiver<Answer>,
    thread: Option<JoinHandle<()>>,
}

/// A worker's VM may hold the whole list and run over all of it, unlike a tile's.
const WORKER_ENTRY: Duration = Duration::from_secs(10);
const WORKER_MEMORY: usize = 512 << 20;

impl Worker {
    pub(crate) fn start(now: &str) -> Worker {
        let (asks, inbox) = channel::<Ask>();
        let (outbox, answers) = channel::<Answer>();
        let now = now.to_owned();
        let thread = std::thread::Builder::new()
            .name("timing-whole-list".into())
            .spawn(move || serve(&now, &inbox, &outbox))
            .expect("the worker thread starts");
        Worker {
            asks: Some(asks),
            answers,
            thread: Some(thread),
        }
    }

    pub(crate) fn send(&self, changes: Vec<Change>, whole: Whole) {
        if let Some(asks) = &self.asks {
            asks.send(Ask { changes, whole })
                .expect("the worker takes asks");
        }
    }

    pub(crate) fn answer(&self) -> Answer {
        self.answers.recv().expect("the worker answers")
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.asks.take();
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

fn serve(now: &str, inbox: &Receiver<Ask>, outbox: &Sender<Answer>) {
    let file = "whole.luau";
    let options = ScriptOptions::new()
        .time_limit(WORKER_ENTRY)
        .start_limit(fences::START)
        .memory_limit(WORKER_MEMORY);
    let script = Script::with_options(
        "whole",
        Sources::new()
            .with(file, include_str!("whole.luau"))
            .entry(file),
        options,
    );
    if let Some(error) = script.error() {
        panic!("whole: {}", error.message);
    }
    script
        .with_lua(super::gc::observe)
        .expect("the VM runs")
        .expect("the GC observer installs");
    super::gc::take();
    let mut first = true;
    while let Ok(ask) = inbox.recv() {
        let mark = rune::thread_cpu_mark();
        let copy = super::clock::now();
        for change in ask.changes {
            let path = Data::List(change.path.into_iter().map(Data::String).collect());
            script
                .query("put", [path, change.value.unwrap_or_default()])
                .expect("put runs");
        }
        let copy_ms = copy.elapsed().as_secs_f64() * 1e3;
        let keys = match ask.whole {
            Whole::Sessions => script.query("sessions", [Data::String(now.to_owned())]),
            Whole::Chats { open } => script.query(
                "chats",
                [Data::String(super::fixture::chat_path(open)[2].clone())],
            ),
        }
        .unwrap_or_else(|e| panic!("whole list: {}", e.message));
        let cpu_ms = mark
            .and_then(rune::thread_cpu_since)
            .map_or(f64::NAN, |ns| ns / 1e6);
        let keys = match keys {
            Data::List(keys) => keys,
            other => panic!("whole list gave {other:?}"),
        };
        let gc = super::gc::take();
        if std::mem::take(&mut first) {
            script.collect_garbage();
        }
        let answer = Answer {
            keys,
            cpu_ms,
            copy_ms,
            gc,
            memory: script.memory(),
        };
        if outbox.send(answer).is_err() {
            return;
        }
    }
}
