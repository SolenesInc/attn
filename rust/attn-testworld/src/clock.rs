use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::door::{Door, send_line};
use crate::watched::Watched;

pub const TRANSCRIPT_POLL: &str = "transcript-poll";
pub const CLAUDE_MOD_POLL_HOLD: &str = "claude-mod-poll-hold";

/// The test's end of the stepped clock, which every process of the world's daemon joins.
#[derive(Clone)]
pub struct Clock {
    state: Arc<Watched<State>>,
    firing: Arc<Mutex<()>>,
    _door: Arc<Door>,
}

#[derive(Default)]
struct State {
    joined: u64,
    processes: BTreeMap<u64, Process>,
    armed: HashMap<(u64, String), Armed>,
    armings: u64,
    steps: Vec<Value>,
    stepped: SignedDuration,
    holds: Vec<Hold>,
    received: HashMap<Receipt, usize>,
}

struct Process {
    pid: u32,
    conn: UnixStream,
    busy: bool,
    asked: HashMap<Answer, usize>,
    answered: HashMap<Answer, usize>,
    readings: Vec<Timestamp>,
}

struct Armed {
    name: String,
    arming: u64,
}

struct Hold {
    what: String,
    until: Receipt,
    again_from: Option<Receipt>,
    let_go: bool,
}

type Receipt = (u32, String);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Answer {
    Advanced,
    Slept,
    Fired,
    Now,
}

impl Clock {
    pub fn listen(socket: &Path) -> Clock {
        let state = Arc::new(Watched::<State>::default());
        let serving = state.clone();
        let door = Door::open(socket, move |conn| serve(&serving, conn));
        Clock {
            state,
            firing: Arc::default(),
            _door: Arc::new(door),
        }
    }

    /// Real time moved by the steps so far, as every process on the clock reads its wall.
    pub fn wall(&self) -> Timestamp {
        self.state.change(|state| Timestamp::now() + state.stepped)
    }

    pub fn now(&self, pid: u32) -> Timestamp {
        let asked = self.ask(Answer::Now, "now", |process| process.pid == pid);
        let (id, nth) = asked[0];
        self.state.change(|state| {
            let process = state.processes.get(&id);
            process
                .expect("the process left before it told its time")
                .readings[nth - 1]
        })
    }

    pub fn advance(&self, by: Duration) {
        self.step(Answer::Advanced, "advance", by);
    }

    /// The wall goes on as a machine sleeps, and no timer does.
    pub fn sleep(&self, by: Duration) {
        self.step(Answer::Slept, "sleep", by);
    }

    fn step(&self, answer: Answer, command: &str, by: Duration) {
        let nanos = i64::try_from(by.as_nanos()).unwrap();
        let step = json!({"At": Timestamp::now().to_string(), "By": nanos});
        let line = format!("{command} {nanos}ns");
        let asked = self.state.change(|state| {
            state.stepped += SignedDuration::from_nanos(nanos);
            state.steps.push(step);
            state.ask(answer, &line, |_| true)
        });
        self.answered(answer, &line, &asked);
    }

    pub fn fire(&self, timer: &str) {
        let _firing = self.firing.lock();
        self.ask(Answer::Fired, &format!("fire {timer}"), |_| true);
    }

    fn ask(
        &self,
        answer: Answer,
        line: &str,
        whom: impl Fn(&Process) -> bool,
    ) -> Vec<(u64, usize)> {
        let asked = self.state.change(|state| state.ask(answer, line, whom));
        self.answered(answer, line, &asked);
        asked
    }

    fn answered(&self, answer: Answer, line: &str, asked: &[(u64, usize)]) {
        self.state.wait(
            |_| format!("every process on the clock to answer {line:?}"),
            |state| {
                let answered = |(id, nth): &(u64, usize)| {
                    let process = state.processes.get(id);
                    process.is_none_or(|process| process.answered.get(&answer) >= Some(nth))
                };
                asked.iter().all(answered).then_some(())
            },
        );
    }

    pub fn armings(&self) -> u64 {
        self.state.change(|state| state.armings)
    }

    pub fn await_armed_since(&self, timer: &str, armings: u64) {
        self.state.wait(
            |_| format!("the timer {timer} to be armed"),
            |state| {
                let mut armed = state.armed.values();
                let since = armed.any(|armed| armed.name == timer && armed.arming > armings);
                since.then_some(())
            },
        );
    }

    pub fn await_disarmed(&self, timer: &str) {
        self.state.wait(
            |_| format!("the timer {timer} to be disarmed"),
            |state| {
                let still_armed = state.armed.values().any(|armed| armed.name == timer);
                (!still_armed).then_some(())
            },
        );
    }

    /// Has the next settle wait until the process has dropped the app connection that came from the address.
    pub fn hold_until_app_dropped(&self, pid: u32, address: &str) {
        let until = (pid, format!("app-dropped:{address}"));
        self.state.change(|state| {
            let on_clock = state.processes.values().any(|process| process.pid == pid);
            if on_clock && !state.received.contains_key(&until) {
                let what = format!("the daemon dropping the app connection from {address}");
                state.holds.push(Hold::until(what, until));
            }
        });
    }

    /// Acts, and returns once the process has sent the receipt again.
    pub fn await_receipt_of(&self, pid: u32, receipt: &str, act: impl FnOnce()) {
        let receipt = (pid, receipt.to_string());
        let received = |state: &State| state.received.get(&receipt).copied().unwrap_or_default();
        let before = self.state.change(|state| received(state));
        act();
        self.state.wait(
            |_| format!("the receipt {receipt:?}"),
            |state| (received(state) > before).then_some(()),
        );
    }

    /// Has each settle wait while the process holds no poll of the Claude mod.
    pub fn hold_while_mod_away(&self, pid: u32, instance: &str) {
        let what = format!("the poll of the Claude mod {instance}");
        let mut hold = Hold::until(what, (pid, format!("claude-mod-waiting:{instance}")));
        hold.again_from = Some((pid, format!("claude-mod-away:{instance}")));
        self.state.change(|state| state.holds.push(hold));
    }

    /// Reads each process's time first, so it has heard every busy report that was sent before the call.
    pub fn await_idle(&self) {
        self.ask(Answer::Now, "now", |_| true);
        self.state.wait(
            |state| format!("an idle daemon; held by {:?}", state.held()),
            |state| state.held().is_empty().then_some(()),
        );
    }
}

impl Hold {
    fn until(what: String, until: Receipt) -> Hold {
        Hold {
            what,
            until,
            again_from: None,
            let_go: false,
        }
    }

    fn hear(&mut self, receipt: &Receipt) {
        if self.until == *receipt {
            self.let_go = true;
        } else if self.again_from.as_ref() == Some(receipt) {
            self.let_go = false;
        }
    }
}

impl State {
    fn ask(
        &mut self,
        answer: Answer,
        line: &str,
        whom: impl Fn(&Process) -> bool,
    ) -> Vec<(u64, usize)> {
        let processes = self.processes.iter_mut();
        processes
            .filter(|(_, process)| whom(process))
            .map(|(id, process)| {
                let nth = process.asked.entry(answer).or_default();
                *nth += 1;
                let _ = send_line(&process.conn, line);
                (*id, *nth)
            })
            .collect()
    }

    fn held(&self) -> Vec<String> {
        let busy = self.processes.values().filter(|process| process.busy);
        let holds = self.holds.iter().filter(|hold| !hold.let_go);
        busy.map(|process| format!("process {}", process.pid))
            .chain(holds.map(|hold| hold.what.clone()))
            .collect()
    }

    fn join(&mut self, pid: u32, conn: UnixStream) -> u64 {
        let _ = send_line(
            &conn,
            format!("stepped {}", Value::from(self.steps.clone())),
        );
        self.joined += 1;
        let process = Process {
            pid,
            conn,
            busy: false,
            asked: HashMap::new(),
            answered: HashMap::new(),
            readings: Vec::new(),
        };
        self.processes.insert(self.joined, process);
        self.joined
    }

    fn leave(&mut self, id: u64) {
        self.processes.remove(&id);
        self.armed.retain(|(process, _), _| *process != id);
        let on_clock: HashSet<u32> = self.processes.values().map(|other| other.pid).collect();
        self.holds.retain(|hold| on_clock.contains(&hold.until.0));
        self.received.retain(|(pid, _), _| on_clock.contains(pid));
    }

    fn hear(&mut self, id: u64, line: &str) {
        let process = self.processes.get_mut(&id).unwrap();
        let mut answer = |answer| *process.answered.entry(answer).or_default() += 1;
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["advanced", _] => answer(Answer::Advanced),
            ["slept", _] => answer(Answer::Slept),
            ["fired", _] => answer(Answer::Fired),
            ["now", at] => {
                answer(Answer::Now);
                process.readings.push(at.parse().unwrap());
            }
            ["busy"] => process.busy = true,
            ["idle"] => process.busy = false,
            ["armed", timer, name, _] => {
                self.armings += 1;
                let armed = Armed {
                    name: name.to_string(),
                    arming: self.armings,
                };
                self.armed.insert((id, timer.to_string()), armed);
            }
            ["disarmed", timer] => {
                self.armed.remove(&(id, timer.to_string()));
            }
            ["receipt", tag] => {
                let receipt = (process.pid, tag.to_string());
                self.holds.iter_mut().for_each(|hold| hold.hear(&receipt));
                (self.holds).retain(|hold| !hold.let_go || hold.again_from.is_some());
                *self.received.entry(receipt).or_default() += 1;
            }
            _ => panic!("a process on the clock sent {line:?}"),
        }
    }
}

fn serve(state: &Watched<State>, conn: UnixStream) {
    let mut lines = BufReader::new(conn.try_clone().unwrap()).lines();
    let Some(Ok(greeting)) = lines.next() else {
        return;
    };
    let pid = greeting
        .strip_prefix("ready ")
        .and_then(|rest| rest.strip_suffix(" steps"))
        .and_then(|pid| pid.parse().ok())
        .unwrap_or_else(|| panic!("a process greeted the clock with {greeting:?}"));
    let id = state.change(|state| state.join(pid, conn));
    for line in lines.map_while(Result::ok) {
        state.change(|state| state.hear(id, &line));
    }
    state.change(|state| state.leave(id));
}
