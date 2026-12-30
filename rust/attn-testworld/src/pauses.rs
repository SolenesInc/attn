use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;

use crate::door::{Door, send_line};
use crate::watched::Watched;

/// The test's end of the pause socket. The daemon asks it at every pause point, and only an armed one holds.
pub struct Pauses {
    state: Arc<Watched<State>>,
    _door: Door,
}

#[derive(Default)]
struct State {
    points: HashMap<String, Point>,
    held: Vec<UnixStream>,
    closed: bool,
}

#[derive(Default)]
struct Point {
    every: bool,
    reached: bool,
    reached_in_this_run: bool,
    arrivals: VecDeque<Arrival>,
}

struct Arrival {
    pid: u32,
    conn: UnixStream,
    failed: Option<String>,
}

/// An armed pause point.
pub struct Pause {
    name: String,
    state: Arc<Watched<State>>,
}

/// A process that waits at a pause point. It goes on when this is released or dropped.
#[must_use = "the process goes on as soon as this is dropped"]
pub struct Held {
    pub pid: u32,
    conn: UnixStream,
}

impl Pauses {
    pub fn listen(socket: &Path) -> Pauses {
        let state = Arc::new(Watched::<State>::default());
        let serving = state.clone();
        Pauses {
            state,
            _door: Door::open(socket, move |conn| serve(&serving, conn)),
        }
    }

    pub fn arm(&self, name: &str, every: bool) -> Pause {
        let point = Point {
            every,
            ..Point::default()
        };
        self.state
            .change(|state| state.points.insert(name.into(), point));
        Pause {
            name: name.into(),
            state: self.state.clone(),
        }
    }

    /// Lets every held process go on, and holds none until the next run.
    pub fn release_all(&self) {
        self.state.change(|state| {
            state.closed = true;
            for conn in state.held.drain(..) {
                release(&conn);
            }
        });
    }

    pub fn begin_run(&self) {
        self.state.change(|state| {
            state.closed = false;
            for point in state.points.values_mut() {
                point.reached_in_this_run = false;
                point.arrivals.clear();
            }
        });
    }

    pub fn assert_all_reached(&self) {
        let unreached = self.state.change(|state| {
            let points = state.points.iter();
            let unreached = points.filter(|(_, point)| !point.reached);
            unreached.map(|(name, _)| name.clone()).collect::<Vec<_>>()
        });
        assert!(
            unreached.is_empty(),
            "armed pause points that no process reached: {unreached:?}"
        );
    }
}

impl Pause {
    /// Waits until a process stands at the point.
    pub fn held(&self) -> Held {
        let arrival = self.state.wait(
            |_| format!("a process at the pause point {}", self.name),
            |state| state.points.get_mut(&self.name)?.arrivals.pop_front(),
        );
        if let Some(why) = arrival.failed {
            panic!("the step at the pause point {} failed: {why}", self.name);
        }
        Held {
            pid: arrival.pid,
            conn: arrival.conn,
        }
    }

    /// Stops holding future arrivals at this pause point, including across a restart.
    pub fn disarm(self) {
        self.state.change(|state| {
            let Some(point) = state.points.remove(&self.name) else {
                return;
            };
            assert!(
                point.reached,
                "disarmed pause point {} before any process reached it",
                self.name
            );
            for arrival in point.arrivals {
                release(&arrival.conn);
            }
        });
    }
}

impl Held {
    pub fn release(self) {}
}

impl Drop for Held {
    fn drop(&mut self) {
        release(&self.conn);
    }
}

fn release(conn: &UnixStream) {
    let _ = send_line(conn, "go");
}

fn serve(state: &Watched<State>, conn: UnixStream) {
    let mut line = String::new();
    let mut reader = BufReader::new(&conn);
    if reader.read_line(&mut line).unwrap_or_default() == 0 {
        return;
    }
    let fields: Vec<_> = line.trim_end().splitn(4, ' ').collect();
    let (name, pid, failed) = match fields[..] {
        [name, pid] => (name, pid, None),
        [name, pid, "failed", why] => (name, pid, Some(why.to_string())),
        _ => panic!("a process at a pause point sent {line:?}"),
    };
    state.change(|state| {
        let point = state.points.get_mut(name);
        let Some(point) = point.filter(|point| point.every || !point.reached_in_this_run) else {
            return release(&conn);
        };
        point.reached = true;
        if state.closed {
            return release(&conn);
        }
        point.reached_in_this_run = true;
        state.held.push(conn.try_clone().unwrap());
        point.arrivals.push_back(Arrival {
            pid: pid.parse().unwrap(),
            conn: conn.try_clone().unwrap(),
            failed,
        });
    });
}
