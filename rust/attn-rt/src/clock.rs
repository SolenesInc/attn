#![expect(clippy::disallowed_types, reason = "it is the clock")]

use std::collections::HashMap;
use std::fmt::Display;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::panic::Location;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use parking_lot::Mutex;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::BoxFuture;
use crate::cancel::{CancelCtx, CancelGuard, CtxError};
use crate::golang;
use crate::lifetime::Lifetime;

pub const ENV_SOCKET: &str = "ATTN_STEP_CLOCK_SOCK";

type Callback = Box<dyn FnOnce(Option<Arc<Answer>>) + Send>;

/// Each callback a command fired holds a part of it. The command is answered when the last of them has ended, and until
/// then the clock is held: another step does not wait for this command's answer.
struct Answer {
    clock: Arc<Stepped>,
    line: String,
    _hold: Option<Hold>,
}

impl Drop for Answer {
    fn drop(&mut self) {
        self.clock.state.lock().report(&self.line);
    }
}

#[derive(Clone, Default)]
pub struct Clock(Option<Arc<Stepped>>);

pub struct Stepped {
    state: Mutex<State>,
}

/// How far a step moves the clock, in nanoseconds. A test that starts in the past steps back.
type Step = i64;

fn stepped(at: SystemTime, by: Step) -> SystemTime {
    let distance = Duration::from_nanos(by.unsigned_abs());
    if by < 0 { at - distance } else { at + distance }
}

struct State {
    started: SystemTime,
    /// Where a clock began that stands still between its steps. Any other moves with the machine's.
    stands_from: Option<SystemTime>,
    now: SystemTime,
    steps: Vec<(SystemTime, Step)>,
    next_id: u64,
    pending: HashMap<u64, Armed>,
    last_hold: u64,
    holds: HashMap<u64, Holder>,
    report: Option<UnixStream>,
}

struct Holder {
    by: String,
    since: Instant,
}

struct Armed {
    name: String,
    deadline: SystemTime,
    fires: Fires,
}

enum Fires {
    Channel(Arc<Fired>),
    Callback(Callback),
}

#[derive(Default)]
struct Fired {
    at: Mutex<Option<SystemTime>>,
    changed: Notify,
}

static PROCESS: OnceLock<Clock> = OnceLock::new();

pub fn process() -> Clock {
    PROCESS
        .get_or_init(|| match std::env::var(ENV_SOCKET) {
            Ok(socket) if !socket.is_empty() => Clock(Some(connect(&socket))),
            _ => Clock(None),
        })
        .clone()
}

pub fn app_dropped(address: &str) -> String {
    format!("app-dropped:{address}")
}

/// When a timer ends: after a while, or at an instant of `Clock::wall`.
#[derive(Clone, Copy)]
enum Due {
    After(Duration),
    At(SystemTime),
}

impl Due {
    fn on_real_time(self) -> Duration {
        match self {
            Due::After(after) => after,
            #[expect(clippy::disallowed_methods, reason = "it is the clock")]
            Due::At(at) => at.duration_since(SystemTime::now()).unwrap_or_default(),
        }
    }

    fn on_steps(self, state: &State) -> Duration {
        match self {
            Due::After(after) => after,
            Due::At(at) => {
                #[expect(clippy::disallowed_methods, reason = "it is the clock")]
                let wall = state.wall_at(SystemTime::now());
                at.duration_since(wall).unwrap_or_default()
            }
        }
    }
}

#[must_use = "dropping the hold lets the clock report idle"]
pub struct Hold(Option<(Arc<Stepped>, u64)>);

impl Drop for Hold {
    fn drop(&mut self) {
        if let Some((clock, id)) = &self.0 {
            let mut state = clock.state.lock();
            state.holds.remove(id);
            if state.holds.is_empty() {
                state.report("idle");
            }
        }
    }
}

impl Clock {
    pub fn now(&self) -> SystemTime {
        #[expect(clippy::disallowed_methods, reason = "it is the clock")]
        self.0
            .as_ref()
            .map_or_else(SystemTime::now, |clock| clock.state.lock().now)
    }

    /// Time since the process first asked, which nobody who sets the machine's clock moves. Go measures so between two `Now`.
    pub fn monotonic(&self) -> Duration {
        static FIRST: OnceLock<Instant> = OnceLock::new();
        match &self.0 {
            #[expect(clippy::disallowed_methods, reason = "it is the clock")]
            None => FIRST.get_or_init(Instant::now).elapsed(),
            Some(clock) => {
                let state = clock.state.lock();
                state.now.duration_since(state.started).unwrap_or_default()
            }
        }
    }

    pub fn wall(&self) -> SystemTime {
        #[expect(clippy::disallowed_methods, reason = "it is the clock")]
        self.wall_at(SystemTime::now())
    }

    pub fn wall_at(&self, at: SystemTime) -> SystemTime {
        self.0
            .as_ref()
            .map_or(at, |clock| clock.state.lock().wall_at(at))
    }

    pub fn receipt(&self, tag: &str) {
        if let Some(clock) = &self.0 {
            clock.state.lock().report(&format!("receipt {tag}"));
        }
    }

    /// A test that waits in vain for the clock is told which line holds it.
    #[track_caller]
    pub fn hold(&self) -> Hold {
        self.hold_for(Location::caller())
    }

    /// As `hold`, for a line that takes the holds of many.
    pub fn hold_for(&self, by: impl Display) -> Hold {
        Hold(self.0.as_ref().map(|clock| {
            let mut state = clock.state.lock();
            state.last_hold += 1;
            let id = state.last_hold;
            #[expect(clippy::disallowed_methods, reason = "it is the clock")]
            let holder = Holder {
                by: by.to_string(),
                since: Instant::now(),
            };
            state.holds.insert(id, holder);
            if state.holds.len() == 1 {
                state.report("busy");
            }
            (clock.clone(), id)
        }))
    }

    /// Holds the clock for work that runs under the context it returns, and under those made from it. `let_go` gives up
    /// that hold while the work waits for something outside the process.
    #[track_caller]
    pub fn hold_under(&self, ctx: &CancelCtx) -> (CancelCtx, HeldWork) {
        if self.0.is_none() {
            return (ctx.clone(), HeldWork(None));
        }
        let held = Arc::new(ContextHold {
            clock: self.clone(),
            by: Location::caller(),
            holds: Mutex::new(Some(Shared {
                hold: Some(self.hold()),
                let_go: 0,
            })),
        });
        (ctx.holding(held.clone()), HeldWork(Some(held)))
    }

    pub fn new_timer(&self, name: &str, after: Duration) -> Timer {
        self.timer(name, Due::After(after))
    }

    /// Ends at an instant of `wall`.
    pub fn new_timer_at(&self, name: &str, at: SystemTime) -> Timer {
        self.timer(name, Due::At(at))
    }

    fn timer(&self, name: &str, due: Due) -> Timer {
        let kind = match &self.0 {
            None => Kind::Real { sleep: None },
            Some(clock) => {
                let id = clock.state.lock().new_id(name);
                Kind::Stepped {
                    clock: clock.clone(),
                    id,
                    name: name.to_string(),
                    fired: Arc::default(),
                }
            }
        };
        let mut timer = Timer(kind);
        timer.set(due);
        timer
    }

    /// On either clock the work is a task of the lifetime. So is a real timer while it waits: a stop ends it.
    pub(crate) fn after_func(
        &self,
        life: &Lifetime,
        name: &str,
        after: Duration,
        work: impl FnOnce() -> BoxFuture<()> + Send + 'static,
    ) -> FuncTimer {
        self.call(life, name, Due::After(after), work)
    }

    pub(crate) fn after_func_at(
        &self,
        life: &Lifetime,
        name: &str,
        at: SystemTime,
        work: impl FnOnce() -> BoxFuture<()> + Send + 'static,
    ) -> FuncTimer {
        self.call(life, name, Due::At(at), work)
    }

    fn call(
        &self,
        life: &Lifetime,
        name: &str,
        due: Due,
        work: impl FnOnce() -> BoxFuture<()> + Send + 'static,
    ) -> FuncTimer {
        let Some(clock) = &self.0 else {
            let after = due.on_real_time();
            let (claimed, stopped) = (Arc::new(AtomicBool::new(false)), life.done().child_token());
            let (claim, stop) = (claimed.clone(), stopped.clone());
            life.go(name, async move {
                #[expect(clippy::disallowed_methods, reason = "it is the clock")]
                let waiting = tokio::time::sleep(after);
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    () = waiting => {}
                }
                if !claim.swap(true, Ordering::AcqRel) {
                    work().await;
                }
            });
            return FuncTimer(Some(Waiting::Real { claimed, stopped }));
        };
        let (life, held_name) = (life.clone(), name.to_string());
        clock.after_func(name, due, move |answer| {
            life.go(&held_name, async move {
                work().await;
                drop(answer);
            });
        })
    }

    pub fn with_timeout(
        &self,
        ctx: &CancelCtx,
        name: &str,
        limit: Duration,
    ) -> (CancelCtx, CancelGuard) {
        let Some(clock) = &self.0 else {
            return ctx.with_timeout(limit);
        };
        let (limited, guard) = ctx.with_shown_deadline(limit);
        let ends = limited.clone();
        let timer = clock.after_func(name, Due::After(limit), move |_answer| {
            ends.cancel_cause(CtxError::DeadlineExceeded)
        });
        (limited, guard.owning(timer))
    }
}

/// The hold that a context carries: none once its work has ended.
pub(crate) struct ContextHold {
    clock: Clock,
    by: &'static Location<'static>,
    holds: Mutex<Option<Shared>>,
}

/// The hold itself is missing while anyone has let go of it.
struct Shared {
    hold: Option<Hold>,
    let_go: usize,
}

/// Ends the hold of `hold_under` when it is dropped.
#[must_use = "dropping it ends the hold"]
pub struct HeldWork(Option<Arc<ContextHold>>);

impl Drop for HeldWork {
    fn drop(&mut self) {
        if let Some(held) = &self.0 {
            let ended = held.holds.lock().take();
            drop(ended);
        }
    }
}

/// Holds the clock again when the last one is dropped, unless the work has ended meanwhile.
#[must_use = "dropping it holds the clock again"]
pub struct LetGo(Option<Arc<ContextHold>>);

/// Releases the hold that ctx carries until the answer is dropped. Without one it does nothing.
pub fn let_go(ctx: &CancelCtx) -> LetGo {
    let held = ctx.hold().cloned();
    if let Some(held) = &held {
        let released = held.holds.lock().as_mut().and_then(|shared| {
            shared.let_go += 1;
            shared.hold.take()
        });
        drop(released);
    }
    LetGo(held)
}

impl Drop for LetGo {
    fn drop(&mut self) {
        let Some(held) = &self.0 else { return };
        if let Some(shared) = held.holds.lock().as_mut() {
            shared.let_go -= 1;
            if shared.let_go == 0 {
                shared.hold = Some(held.clock.hold_for(held.by));
            }
        }
    }
}

/// Dropping it stops a callback that has not started, where Go's timer runs on. One that started runs to its end.
#[must_use = "dropping it stops the timer: keep it, or call detach where Go drops the timer it got"]
pub struct FuncTimer(Option<Waiting>);

enum Waiting {
    Real {
        claimed: Arc<AtomicBool>,
        stopped: CancellationToken,
    },
    Stepped {
        clock: Arc<Stepped>,
        id: u64,
    },
}

impl Waiting {
    fn stop(self) -> bool {
        match self {
            Waiting::Real { claimed, stopped } => {
                stopped.cancel();
                !claimed.swap(true, Ordering::AcqRel)
            }
            Waiting::Stepped { clock, id } => clock.disarm(id),
        }
    }
}

impl FuncTimer {
    /// True when it kept the callback from starting.
    pub fn stop(mut self) -> bool {
        self.0.take().is_some_and(Waiting::stop)
    }

    /// Lets the timer run on without a holder. The lifetime still owns its work.
    pub fn detach(mut self) {
        self.0.take();
    }
}

impl Drop for FuncTimer {
    fn drop(&mut self) {
        if let Some(waiting) = self.0.take() {
            waiting.stop();
        }
    }
}

#[must_use = "keep the timer and await fired() or the timer stops"]
pub struct Timer(Kind);

enum Kind {
    Real {
        sleep: Option<Pin<Box<tokio::time::Sleep>>>,
    },
    Stepped {
        clock: Arc<Stepped>,
        id: u64,
        name: String,
        fired: Arc<Fired>,
    },
}

impl Timer {
    /// Cancel safe: a firing is taken only by the call that returns it.
    pub async fn fired(&mut self) -> SystemTime {
        match &mut self.0 {
            Kind::Real { sleep } => {
                match sleep {
                    Some(sleep) => sleep.as_mut().await,
                    None => std::future::pending().await,
                }
                *sleep = None;
                #[expect(clippy::disallowed_methods, reason = "it is the clock")]
                SystemTime::now()
            }
            Kind::Stepped { fired, .. } => loop {
                if let Some(at) = fired.at.lock().take() {
                    return at;
                }
                fired.changed.notified().await;
            },
        }
    }

    pub fn reset(&mut self, after: Duration) -> bool {
        self.set(Due::After(after))
    }

    fn set(&mut self, due: Due) -> bool {
        let active = self.stop();
        match &mut self.0 {
            Kind::Real { sleep } => {
                #[expect(clippy::disallowed_methods, reason = "it is the clock")]
                let timer = tokio::time::sleep(due.on_real_time());
                *sleep = Some(Box::pin(timer));
            }
            Kind::Stepped {
                clock,
                id,
                name,
                fired,
            } => {
                let mut state = clock.state.lock();
                let after = due.on_steps(&state);
                let deadline = state.now + after;
                if after.is_zero() {
                    fired.fire(state.now);
                } else {
                    state.arm(
                        *id,
                        Armed {
                            name: name.clone(),
                            deadline,
                            fires: Fires::Channel(fired.clone()),
                        },
                        after,
                    );
                }
            }
        }
        active
    }

    /// Go's Stop since 1.23: true also when the timer has elapsed and nobody read it.
    pub fn stop(&mut self) -> bool {
        match &mut self.0 {
            Kind::Real { sleep } => sleep.take().is_some(),
            Kind::Stepped {
                clock, id, fired, ..
            } => {
                let active = clock.disarm(*id);
                fired.at.lock().take().is_some() || active
            }
        }
    }
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Kind::Stepped { clock, id, .. } = &self.0 {
            clock.disarm(*id);
        }
    }
}

impl Fired {
    fn fire(&self, at: SystemTime) {
        *self.at.lock() = Some(at);
        self.changed.notify_one();
    }
}

impl State {
    fn wall_at(&self, at: SystemTime) -> SystemTime {
        self.steps
            .iter()
            .filter(|(when, _)| *when <= at)
            .fold(self.stands_from.unwrap_or(at), |wall, (_, by)| {
                stepped(wall, *by)
            })
    }

    fn new_id(&mut self, name: &str) -> u64 {
        assert!(
            !name.is_empty() && !name.contains(char::is_whitespace),
            "stepclock timer name {name:?} is not one word"
        );
        self.next_id += 1;
        self.next_id
    }

    fn arm(&mut self, id: u64, armed: Armed, after: Duration) {
        let line = format!(
            "armed t{id} {} {}",
            armed.name,
            golang::duration_string(after)
        );
        self.pending.insert(id, armed);
        self.report(&line);
    }

    /// The oldest first, with how long each has held on the machine's own clock.
    fn holders(&self) -> Vec<String> {
        let mut holders: Vec<&Holder> = self.holds.values().collect();
        holders.sort_by_key(|holder| holder.since);
        let told = holders
            .into_iter()
            .map(|Holder { by, since }| format!("{by} for {:.1}s", since.elapsed().as_secs_f64()));
        told.collect()
    }

    fn report(&mut self, line: &str) {
        if let Some(conn) = self.report.as_mut() {
            writeln!(conn, "{line}").unwrap_or_else(|err| panic!("stepclock send {line:?}: {err}"));
        }
    }

    fn take_due(&mut self, due: impl Fn(&Armed) -> bool) -> Vec<Callback> {
        let ids: Vec<u64> = self
            .pending
            .iter()
            .filter(|(_, armed)| due(armed))
            .map(|(id, _)| *id)
            .collect();
        let mut callbacks = Vec::new();
        for id in ids {
            let Some(armed) = self.pending.remove(&id) else {
                continue;
            };
            self.report(&format!("disarmed t{id}"));
            match armed.fires {
                Fires::Channel(fired) => fired.fire(armed.deadline.min(self.now)),
                Fires::Callback(callback) => callbacks.push(callback),
            }
        }
        callbacks
    }
}

impl Stepped {
    /// The callback may own a hold or a timer of this clock, so it is dropped after the state is unlocked.
    fn disarm(&self, id: u64) -> bool {
        let stopped = {
            let mut state = self.state.lock();
            let stopped = state.pending.remove(&id);
            if stopped.is_some() {
                state.report(&format!("disarmed t{id}"));
            }
            stopped
        };
        stopped.is_some()
    }

    fn after_func(
        self: &Arc<Self>,
        name: &str,
        due: Due,
        callback: impl FnOnce(Option<Arc<Answer>>) + Send + 'static,
    ) -> FuncTimer {
        let mut state = self.state.lock();
        let id = state.new_id(name);
        let after = due.on_steps(&state);
        if after.is_zero() {
            drop(state);
            callback(None);
        } else {
            let deadline = state.now + after;
            state.arm(
                id,
                Armed {
                    name: name.to_string(),
                    deadline,
                    fires: Fires::Callback(Box::new(callback)),
                },
                after,
            );
        }
        FuncTimer(Some(Waiting::Stepped {
            clock: self.clone(),
            id,
        }))
    }

    fn run(self: &Arc<Self>, callbacks: Vec<Callback>, line: String) {
        let hold = (!callbacks.is_empty()).then(|| Clock(Some(self.clone())).hold_for(&line));
        let answer = Arc::new(Answer {
            clock: self.clone(),
            line,
            _hold: hold,
        });
        for callback in callbacks {
            callback(Some(answer.clone()));
        }
    }

    fn command(self: &Arc<Self>, line: &str) {
        let (command, value) = line.split_once(' ').unwrap_or((line, ""));
        match (command, value) {
            ("now", "") => {
                let mut state = self.state.lock();
                let now = golang::rfc3339_nano(state.now);
                state.report(&format!("now {now}"));
            }
            ("holders", "") => {
                let mut state = self.state.lock();
                let holders = state.holders();
                state.report(&format!("holders {}", serde_json::json!(holders)));
            }
            ("fire", name) if !name.is_empty() => {
                let callbacks = self.state.lock().take_due(|armed| armed.name == name);
                self.run(callbacks, format!("fired {name}"));
            }
            ("sleep", text) => {
                let by = golang::parse_duration_nanos(text)
                    .unwrap_or_else(|err| panic!("stepclock invalid command {line:?}: {err}"));
                let mut state = self.state.lock();
                #[expect(clippy::disallowed_methods, reason = "it is the clock")]
                state.steps.push((SystemTime::now(), by));
                state.report(&format!("slept {text}"));
            }
            ("advance", text) => {
                let by = golang::parse_duration_nanos(text)
                    .unwrap_or_else(|err| panic!("stepclock invalid command {line:?}: {err}"));
                let callbacks = {
                    let mut state = self.state.lock();
                    state.now = stepped(state.now, by);
                    #[expect(clippy::disallowed_methods, reason = "it is the clock")]
                    state.steps.push((SystemTime::now(), by));
                    let now = state.now;
                    state.take_due(|armed| armed.deadline <= now)
                };
                self.run(callbacks, format!("advanced {text}"));
            }
            _ => panic!("stepclock invalid command {line:?}"),
        }
    }
}

/// Reads "stepped STEPS", or "stands INSTANT STEPS" for a clock that stands still between its steps.
fn greeted(line: &str) -> Option<(Option<SystemTime>, &str)> {
    if let Some(steps) = line.strip_prefix("stepped ") {
        return Some((None, steps));
    }
    let (from, steps) = line.strip_prefix("stands ")?.split_once(' ')?;
    Some((Some(golang::parse_rfc3339(from)?), steps))
}

fn steps_so_far(steps: &str) -> Vec<(SystemTime, Step)> {
    let parsed: serde_json::Value = serde_json::from_str(steps)
        .unwrap_or_else(|err| panic!("stepclock invalid steps {steps:?}: {err}"));
    parsed
        .as_array()
        .map(|steps| {
            steps
                .iter()
                .filter_map(|step| {
                    Some((
                        golang::parse_rfc3339(step.get("At")?.as_str()?)?,
                        step.get("By")?.as_i64()?,
                    ))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn connect(socket: &str) -> Arc<Stepped> {
    let mut conn = UnixStream::connect(socket)
        .unwrap_or_else(|err| panic!("stepclock connect {socket}: {err}"));
    writeln!(conn, "ready {} steps", std::process::id())
        .unwrap_or_else(|err| panic!("stepclock greet: {err}"));
    let mut reader = BufReader::new(
        conn.try_clone()
            .unwrap_or_else(|err| panic!("stepclock connect {socket}: {err}")),
    );
    let mut greeting = String::new();
    reader
        .read_line(&mut greeting)
        .unwrap_or_else(|err| panic!("stepclock read the steps so far: {err}"));
    let (stands_from, steps) = greeted(greeting.trim())
        .unwrap_or_else(|| panic!("stepclock invalid greeting {greeting:?}"));
    let steps = steps_so_far(steps);
    #[expect(clippy::disallowed_methods, reason = "it is the clock")]
    let from = stands_from.unwrap_or_else(SystemTime::now);
    let started = steps.iter().fold(from, |now, (_, by)| stepped(now, *by));
    let state = State {
        started,
        stands_from,
        now: started,
        steps,
        next_id: 0,
        pending: HashMap::new(),
        last_hold: 0,
        holds: HashMap::new(),
        report: Some(conn),
    };
    let clock = Arc::new(Stepped {
        state: Mutex::new(state),
    });
    let serving = clock.clone();
    #[expect(clippy::disallowed_methods, reason = "it is the clock")]
    std::thread::Builder::new()
        .name("stepclock".into())
        .spawn(move || {
            for line in reader.lines() {
                let line = line.unwrap_or_else(|err| panic!("stepclock read: {err}"));
                serving.command(line.trim());
            }
            panic!("stepclock read: the hub closed the clock socket");
        })
        .unwrap_or_else(|err| panic!("start the stepclock reader: {err}"));
    clock
}

pub fn elapsed_micros(since: Instant) -> i64 {
    i64::try_from(since.elapsed().as_micros()).unwrap_or(i64::MAX)
}
