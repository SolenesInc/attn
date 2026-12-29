//! The `task` library on Rune's frame clock. `spawn` runs a coroutine at once until it yields;
//! `defer` queues one for the end of the current handler or poll; `delay` and `wait` park one
//! until a deadline on the clock `AppSpec::poll` receives (virtual in headless runs), which the
//! host turns into `Tx::wake_after`; a host async call parks one until its [`Completer`] fires.
//! Nothing polls: with no deadline due and no result waiting, a poll returns without entering
//! the VM.
//!
//! [`Completer`]: crate::Completer

use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};
use std::ffi::c_void;
use std::rc::Rc;
use std::sync::Arc;

use mlua::thread::ThreadStatus;
use mlua::{Function, LightUserData, Lua, MultiValue, Table, Thread, Value};
use rune::time::Instant;
use rustc_hash::FxHashMap;

use crate::ScriptError;
use crate::input_tag;
use crate::workers::Shared;

static WAIT: u8 = 0;
static PARK: u8 = 0;
static JOB: u8 = 0;

fn token(tag: &'static u8) -> LightUserData {
    LightUserData(tag as *const u8 as *mut c_void)
}

/// A deadline, ordered by time then by when it was set.
#[derive(Clone, Copy, PartialEq)]
struct Due(f64, u64);

impl Eq for Due {}

impl PartialOrd for Due {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Due {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

/// A parked task: resumed with the seconds it waited, or with `delay`'s arguments.
struct Parked {
    thread: Thread,
    since: f64,
    args: Option<MultiValue>,
}

/// One VM's scheduler, kept in the VM's app data.
pub(crate) struct Sched {
    clock: f64,
    read_at: Instant,
    timers: BinaryHeap<Reverse<Due>>,
    parked: FxHashMap<u64, Parked>,
    by_thread: FxHashMap<*const c_void, u64>,
    defers: VecDeque<(Thread, MultiValue)>,
    jobs: FxHashMap<u64, Thread>,
    /// The input tag of each task that tagged input led to, by thread, whose keys are weak.
    tags: Option<Table>,
    next: u64,
    /// A deadline was set since the host last read [`Sched::take_changed`].
    changed: bool,
    pub(crate) errors: Vec<ScriptError>,
    pub(crate) shared: Arc<Shared>,
}

impl Sched {
    pub(crate) fn new(shared: Arc<Shared>, clock: f64) -> Self {
        Sched {
            clock,
            read_at: rune::time::now(),
            timers: BinaryHeap::new(),
            parked: FxHashMap::default(),
            by_thread: FxHashMap::default(),
            defers: VecDeque::new(),
            jobs: FxHashMap::default(),
            tags: None,
            next: 0,
            changed: false,
            errors: Vec::new(),
            shared,
        }
    }

    /// Sets the frame clock to `clock` now (a VM built ahead of time starts on the clock of the
    /// moment it runs).
    pub(crate) fn set_clock(&mut self, clock: f64) {
        self.clock = clock;
        self.read_at = rune::time::now();
    }

    /// The frame clock now: the last poll's reading plus the wall time since.
    fn now(&self) -> f64 {
        self.clock + wall_since(self.read_at)
    }

    fn park(&mut self, thread: Thread, at: f64, args: Option<MultiValue>) {
        self.next += 1;
        let since = self.now();
        // A thread waits on one deadline: a new one replaces the old, so cancel stops it.
        if let Some(old) = self.by_thread.insert(thread.to_pointer(), self.next) {
            self.parked.remove(&old);
        }
        self.parked.insert(
            self.next,
            Parked {
                thread,
                since,
                args,
            },
        );
        self.timers.push(Reverse(Due(at, self.next)));
        self.maybe_compact_timers();
        self.changed = true;
    }

    fn forget(&mut self, thread: &Thread) {
        if let Some(seq) = self.by_thread.remove(&thread.to_pointer()) {
            self.parked.remove(&seq);
            self.maybe_compact_timers();
        }
        let ptr = thread.to_pointer();
        self.defers.retain(|(t, _)| t.to_pointer() != ptr);
        self.jobs.retain(|_, t| t.to_pointer() != ptr);
    }

    /// Rebuilds `timers` without cancelled/replaced entries once stale entries outnumber live
    /// ones, keeping heap size O(live) even when stale timers sit behind an earlier live deadline.
    fn maybe_compact_timers(&mut self) {
        let live = self.parked.len();
        if self.timers.len() > live.saturating_mul(2).saturating_add(64) {
            let parked = &self.parked;
            self.timers
                .retain(|Reverse(Due(_, seq))| parked.contains_key(seq));
            let cap_limit = self.timers.len().saturating_mul(4).saturating_add(128);
            if self.timers.capacity() > cap_limit {
                self.timers
                    .shrink_to(self.timers.len().saturating_mul(2).saturating_add(64));
            }
        }
    }

    /// The earliest deadline still set.
    pub(crate) fn next_deadline(&mut self) -> Option<f64> {
        while let Some(Reverse(Due(at, seq))) = self.timers.peek().copied() {
            if self.parked.contains_key(&seq) {
                return Some(at);
            }
            self.timers.pop();
        }
        None
    }

    /// The next parked task whose deadline passed by `now`, among those parked up to `newest`.
    fn take_due(&mut self, now: f64, newest: u64) -> Option<Parked> {
        while let Some(Reverse(Due(at, seq))) = self.timers.peek().copied() {
            if at > now || seq > newest {
                break;
            }
            self.timers.pop();
            if let Some(due) = self.parked.remove(&seq) {
                self.by_thread.remove(&due.thread.to_pointer());
                return Some(due);
            }
        }
        self.maybe_compact_timers();
        None
    }

    pub(crate) fn has_defers(&self) -> bool {
        !self.defers.is_empty()
    }

    pub(crate) fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Seconds from now until `deadline` on the frame clock.
    pub(crate) fn wait_for(&self, deadline: Option<f64>) -> Option<f64> {
        deadline.map(|d| (d - self.now()).max(0.0))
    }

    #[cfg(test)]
    pub(crate) fn timer_heap_len(&self) -> usize {
        self.timers.len()
    }

    #[cfg(test)]
    pub(crate) fn parked_len(&self) -> usize {
        self.parked.len()
    }
}

#[cfg(not(test))]
fn wall_since(read_at: Instant) -> f64 {
    read_at.elapsed().as_secs_f64()
}

/// The crate's tests move the frame clock alone, so how long a machine takes to run a script
/// never moves a deadline.
#[cfg(test)]
fn wall_since(_: Instant) -> f64 {
    0.0
}

/// Builds the `task` table (the prelude adds `wait` and `cancel`) and the host half of cancel.
pub(crate) fn install(lua: &Lua) -> mlua::Result<(Table, Function)> {
    let task = lua.create_table()?;
    task.raw_set(
        "spawn",
        lua.create_function(|lua, (target, args): (Value, MultiValue)| {
            let thread = thread_of(lua, target, "task.spawn")?;
            with(lua, |s| s.forget(&thread));
            if thread.status() == ThreadStatus::Resumable {
                run(lua, &thread, args);
            }
            Ok(thread)
        })?,
    )?;
    task.raw_set(
        "defer",
        lua.create_function(|lua, (target, args): (Value, MultiValue)| {
            let thread = thread_of(lua, target, "task.defer")?;
            keep_tag(lua, &thread)?;
            with(lua, |s| s.defers.push_back((thread.clone(), args)));
            Ok(thread)
        })?,
    )?;
    task.raw_set(
        "delay",
        lua.create_function(
            |lua, (seconds, target, args): (Option<f64>, Value, MultiValue)| {
                let thread = thread_of(lua, target, "task.delay")?;
                keep_tag(lua, &thread)?;
                with(lua, |s| {
                    let at = s.now() + seconds.unwrap_or(0.0).max(0.0);
                    s.park(thread.clone(), at, Some(args));
                });
                Ok(thread)
            },
        )?,
    )?;
    let forget = lua.create_function(|lua, thread: Thread| {
        with(lua, |s| s.forget(&thread));
        Ok(())
    })?;
    Ok((task, forget))
}

/// The tokens the prelude yields: wait, park, job.
pub(crate) fn tokens() -> (LightUserData, LightUserData, LightUserData) {
    (token(&WAIT), token(&PARK), token(&JOB))
}

fn thread_of(lua: &Lua, target: Value, name: &str) -> mlua::Result<Thread> {
    match target {
        Value::Function(f) => lua.create_thread(f),
        Value::Thread(t) => Ok(t),
        other => Err(mlua::Error::runtime(format!(
            "{name} needs a function or a thread, got {}",
            other.type_name()
        ))),
    }
}

fn with<R>(lua: &Lua, f: impl FnOnce(&mut Sched) -> R) -> Option<R> {
    lua.app_data_mut::<Sched>().map(|mut s| f(&mut s))
}

/// Has `thread` run under the input tag of now whenever it runs later, unless it has one of its own.
fn keep_tag(lua: &Lua, thread: &Thread) -> mlua::Result<()> {
    let Some(tag) = input_tag::current() else {
        return Ok(());
    };
    let tags = match with(lua, |s| s.tags.clone()).flatten() {
        Some(tags) => tags,
        None => {
            let weak = lua.create_table()?;
            weak.raw_set("__mode", "k")?;
            let tags = lua.create_table()?;
            tags.set_metatable(Some(weak))?;
            with(lua, |s| s.tags = Some(tags.clone()));
            tags
        }
    };
    if !tags.contains_key(thread)? {
        tags.raw_set(thread, &*tag)?;
    }
    Ok(())
}

fn kept_tag(lua: &Lua, thread: &Thread) -> Option<Rc<str>> {
    let tags = with(lua, |s| s.tags.clone()).flatten()?;
    let tag: Option<String> = tags.raw_get(thread).ok()?;
    tag.map(Rc::from)
}

/// Resumes `thread` with `args` and parks it by what it yielded. An error in the task is
/// recorded, not raised: one failing task doesn't stop the code that started it. A task that tagged
/// input led to runs under that tag, whatever resumes it.
pub(crate) fn run(lua: &Lua, thread: &Thread, args: impl mlua::IntoLuaMulti) {
    let _tag = kept_tag(lua, thread).map(|tag| input_tag::scope(Some(tag)));
    match thread.resume::<MultiValue>(args) {
        Ok(out) if thread.status() == ThreadStatus::Resumable => park(lua, thread, out),
        Ok(_) => {}
        Err(err) => {
            let err = ScriptError::from(err);
            with(lua, |s| s.errors.push(err));
        }
    }
}

fn park(lua: &Lua, thread: &Thread, out: MultiValue) {
    if let Err(err) = keep_tag(lua, thread) {
        let err = ScriptError::from(err);
        with(lua, |s| s.errors.push(err));
    }
    let tag = match out.front() {
        Some(Value::LightUserData(p)) => p.0,
        _ => std::ptr::null_mut(),
    };
    // Whole numbers arrive as integers.
    let arg = match out.get(1) {
        Some(Value::Integer(i)) => Some(*i as f64),
        Some(Value::Number(n)) => Some(*n),
        _ => None,
    };
    with(lua, |s| {
        if tag == token(&PARK).0 {
            return;
        }
        if tag == token(&JOB).0 {
            s.jobs
                .insert(arg.unwrap_or_default() as u64, thread.clone());
            return;
        }
        // `task.wait(seconds)`, or a bare `coroutine.yield()` in a task: resume next frame.
        let wait = if tag == token(&WAIT).0 {
            arg.unwrap_or(0.0).max(0.0)
        } else {
            0.0
        };
        let at = s.now() + wait;
        s.park(thread.clone(), at, None);
    });
}

/// Runs what is due at frame time `now`: finished host calls, then deadlines that passed, then
/// deferred tasks. Tasks parked during this run wait for a later poll, and so do the calls
/// and deadlines left once a task has spent the entry's time. Returns how many tasks resumed.
pub(crate) fn poll(lua: &Lua, now: f64) -> usize {
    let Some((done, newest)) = with(lua, |s| {
        s.set_clock(now);
        let done: Vec<_> = s
            .shared
            .take_completions()
            .into_iter()
            .filter_map(|(id, value)| Some((id, s.jobs.remove(&id)?, value)))
            .collect();
        (done, s.next)
    }) else {
        return 0;
    };
    let _no_press = input_tag::scope(None);
    let mut resumed = 0;
    let mut done = done.into_iter();
    while !crate::watchdog::spent()
        && let Some((_, thread, value)) = done.next()
    {
        resumed += 1;
        run(lua, &thread, value);
    }
    with(lua, |s| {
        for (id, thread, value) in done {
            s.jobs.insert(id, thread);
            s.shared.finish(id, value);
        }
    });
    while !crate::watchdog::spent()
        && let Some(p) = with(lua, |s| s.take_due(now, newest)).flatten()
    {
        resumed += 1;
        match p.args {
            Some(args) => run(lua, &p.thread, args),
            None => run(lua, &p.thread, (now - p.since).max(0.0)),
        }
    }
    resumed += drain_defers(lua);
    resumed
}

/// Runs deferred tasks until none are left, including ones they defer.
pub(crate) fn drain_defers(lua: &Lua) -> usize {
    let _no_press = input_tag::scope(None);
    let mut n = 0;
    while let Some((thread, args)) = with(lua, |s| s.defers.pop_front()).flatten() {
        if thread.status() == ThreadStatus::Resumable {
            run(lua, &thread, args);
        }
        n += 1;
        if n >= 100_000 {
            let err = ScriptError::new(
                crate::ErrorKind::Runtime,
                "task.defer: more than 100,000 deferred tasks in one batch",
            );
            with(lua, |s| {
                s.defers.clear();
                s.errors.push(err);
            });
            break;
        }
    }
    n
}

#[cfg(test)]
#[path = "task_tests.rs"]
mod tests;
