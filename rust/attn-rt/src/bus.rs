mod filter;
pub mod log;
mod pins;
mod rules;
mod status;

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, SystemTime};

use parking_lot::Mutex;
use tokio::sync::{Notify, oneshot};
use tokio_util::sync::CancellationToken;

pub use filter::Filter;
pub use log::{Consumer, Event, EventLog, ProducerRow};
pub use pins::{PinEpisodes, pin_alarm_age_from_env, retention_from_env};
pub use rules::Rules;
pub use status::*;

use crate::{BoxFuture, CancelCtx, CancelGuard, Clock, Hold, Lifetime, golang, panics, pausepoint};

pub const ANNOUNCE: &str = "bus-announce";
pub const PUBLISHER_WAITS: &str = "bus-publisher-waits";
pub const EVENT_HANDLED: &str = "bus-event-handled";
pub const CURSOR_ADVANCED: &str = "bus-cursor-advanced";

// Go's own numbers, unmeasured there too.
pub const DEFAULT_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const TRIM_INTERVAL: Duration = Duration::from_secs(60 * 60);
const BATCH_SIZE: i64 = 200;
const POLL_INTERVAL: Duration = Duration::from_secs(5);
const RETRY_BASE: Duration = Duration::from_secs(1);
const RETRY_CAP: Duration = Duration::from_secs(2 * 60);

const DELIVER_TIMER: &str = "bus-deliver";
const TRIM_TIMER: &str = "bus-trim";

pub type Logf = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BusError(String);

impl std::fmt::Display for BusError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BusError {}

impl From<String> for BusError {
    fn from(text: String) -> BusError {
        BusError(text)
    }
}

type Result<T> = std::result::Result<T, BusError>;

fn failed<E: std::fmt::Display>(doing: impl std::fmt::Display) -> impl FnOnce(E) -> BusError {
    move |err| BusError(format!("{doing}: {err}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handled {
    Done,
    Retry(String),
    Halt(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreDrain {
    Proceed,
    AdvanceToHead,
    Retry(String),
    Halt(String),
}

type Handler = Box<dyn Fn(CancelCtx, Event) -> BoxFuture<Handled> + Send + Sync>;
type PreDrainer =
    Box<dyn Fn(CancelCtx, Consumer, Option<Gap>) -> BoxFuture<PreDrain> + Send + Sync>;
type Listener = Arc<dyn Fn(Arc<Event>) -> BoxFuture<()> + Send + Sync>;

/// Events trimmed before a consumer read them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub cursor: i64,
    pub earliest: i64,
    pub head: i64,
    pub missed: i64,
}

pub struct Options {
    pub log: EventLog,
    pub logf: Logf,
    pub clock: Clock,
    pub retention: Duration,
    /// None when the alarm is off.
    pub pin_alarm_age: Option<Duration>,
    /// Names of which the log keeps only the newest event about each subject, once every consumer has read them.
    pub compactable: &'static [&'static str],
    /// Names whose events leave the log at the next retention pass after every enabled consumer has read them.
    pub leaves_once_read: &'static [&'static str],
}

/// The durable event log and who is told of it. Listeners are told in log order, before the write that published returns.
/// Consumers each read the log from a cursor of their own, so an event reaches them at least once, also after a crash.
pub struct Bus {
    log: EventLog,
    logf: Logf,
    clock: Clock,
    retention: Duration,
    pin_alarm_age: Option<Duration>,
    compactable: &'static [&'static str],
    leaves_once_read: &'static [&'static str],

    /// Held over an append and its announcement, so listeners are told in log order.
    publishing: tokio::sync::Mutex<()>,
    marked: AtomicBool,
    announced: AtomicI64,
    holds: Arc<Mutex<Holds>>,
    listeners: Arc<Mutex<Listeners>>,

    /// Held over the store calls that register a consumer, as Go holds its mutex, so an announcement waits for them and wakes it.
    consumers: tokio::sync::Mutex<Consumers>,
    retiring: Mutex<HashSet<String>>,
    life: Lifetime,
}

#[derive(Default)]
struct Holds {
    closed: bool,
    next: u64,
    by_token: BTreeMap<u64, i64>,
}

#[derive(Default)]
struct Listeners {
    next: u64,
    by_id: BTreeMap<u64, (Filter, Listener)>,
}

#[derive(Default)]
struct Consumers {
    started: bool,
    durables: Vec<Arc<Durable>>,
}

/// A listener's place on the bus. Dropping it unsubscribes.
#[must_use = "dropping it unsubscribes the listener"]
pub struct Subscription {
    listeners: Arc<Mutex<Listeners>>,
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.listeners.lock().by_id.remove(&self.id);
    }
}

/// Keeps consumers and listeners from every event at or after a seq until it is released or dropped.
#[must_use = "dropping a BusHold releases the bus hold immediately"]
pub struct BusHold {
    holds: Arc<Mutex<Holds>>,
    token: u64,
    released: bool,
}

impl BusHold {
    /// True when the hold was still there. Announce afterwards to tell of what it held back.
    pub fn release(mut self) -> bool {
        self.released = true;
        self.holds.lock().by_token.remove(&self.token).is_some()
    }
}

impl Drop for BusHold {
    fn drop(&mut self) {
        if !self.released {
            self.holds.lock().by_token.remove(&self.token);
        }
    }
}

struct Durable {
    name: String,
    handler: Handler,
    pre_drain: Option<PreDrainer>,
    wake: Notify,
    ctx: CancelCtx,
    cancel: CancelGuard,
    done: CancellationToken,
    launched: AtomicBool,
    state: Mutex<DurableState>,
}

struct DurableState {
    filter: Filter,
    cursor: i64,
    stalled: String,
    halted: String,
    failures: u32,
    retired: bool,
    busy: Option<Hold>,
}

enum Undrained {
    Disabled,
    Retry(String),
    Halt(String),
}

impl From<String> for Undrained {
    fn from(why: String) -> Undrained {
        Undrained::Retry(why)
    }
}

type Drained<T> = std::result::Result<T, Undrained>;

struct Retiring<'a> {
    bus: &'a Bus,
    name: &'a str,
}

impl Drop for Retiring<'_> {
    fn drop(&mut self) {
        self.bus.retiring.lock().remove(self.name);
    }
}

impl Bus {
    /// Call it on a runtime thread.
    pub async fn new(options: Options) -> Arc<Bus> {
        let life = Lifetime::near(options.log.database());
        let bus = Bus {
            log: options.log,
            logf: options.logf,
            clock: options.clock,
            retention: options.retention,
            pin_alarm_age: options.pin_alarm_age,
            compactable: options.compactable,
            leaves_once_read: options.leaves_once_read,
            publishing: Default::default(),
            marked: AtomicBool::new(false),
            announced: AtomicI64::new(0),
            holds: Default::default(),
            listeners: Default::default(),
            consumers: Default::default(),
            retiring: Default::default(),
            life,
        };
        bus.mark_head().await;
        Arc::new(bus)
    }

    pub fn log(&self) -> &EventLog {
        &self.log
    }

    pub fn retention(&self) -> Duration {
        self.retention
    }

    pub fn pin_alarm_age(&self) -> Option<Duration> {
        self.pin_alarm_age
    }

    fn logf(&self, message: String) {
        (self.logf)(message);
    }

    fn now(&self) -> SystemTime {
        self.clock.wall()
    }

    /// Runs the work to its end, also when the caller is dropped: an announcement cut short would tell a listener twice or
    /// leave a consumer asleep.
    async fn to_its_end<T: Send + 'static>(
        &self,
        work: impl Future<Output = T> + Send + 'static,
    ) -> T {
        let (done, ended) = oneshot::channel();
        let work = async move {
            let _ = done.send(work.await);
        };
        let work: BoxFuture<()> = match panics::running_job() {
            Some(job) => Box::pin(panics::as_job(job, work)),
            None => Box::pin(work),
        };
        if let Err(refused) = self.life.go_or_hand_back("announce", work) {
            refused.await;
        }
        match ended.await {
            Ok(value) => value,
            Err(_) => std::future::pending().await,
        }
    }

    /// Appends the events in one transaction, tells the listeners and wakes the consumers. When the append fails the
    /// listeners are told anyway, because what the events report has happened.
    pub async fn publish(self: &Arc<Self>, events: Vec<Event>) -> Result<Vec<i64>> {
        if events.is_empty() {
            return Ok(Vec::new());
        }
        if events.iter().any(|event| event.name.trim().is_empty()) {
            return Err(BusError("bus: publish requires an event name".into()));
        }
        let bus = self.clone();
        self.to_its_end(async move { bus.publish_all(events).await })
            .await
    }

    /// Runs the work between two announcements, so what it reads and sends has a place in their order. The work must not
    /// publish, and a listener must not wait for it.
    pub async fn in_order<T>(&self, work: impl Future<Output = T>) -> T {
        let _publishing = self.publishing.lock().await;
        work.await
    }

    async fn turn_to_publish(&self) -> tokio::sync::MutexGuard<'_, ()> {
        if let Ok(turn) = self.publishing.try_lock() {
            return turn;
        }
        pausepoint::at(PUBLISHER_WAITS).await;
        self.publishing.lock().await
    }

    async fn publish_all(&self, mut events: Vec<Event>) -> Result<Vec<i64>> {
        let _publishing = self.turn_to_publish().await;
        let now = self.now();
        for event in &mut events {
            event.created_at = Some(now);
        }
        if !self.marked.load(Ordering::Acquire) {
            self.mark_head().await;
        }
        let seqs = match self.log.append(events.clone(), now).await {
            Ok(seqs) => seqs,
            Err(err) => {
                let what = match &events[..] {
                    [event] => event.name.clone(),
                    _ => format!("{} events", events.len()),
                };
                for event in events {
                    self.fan_out(event).await;
                }
                return Err(BusError(format!("bus: appending {what}: {err}")));
            }
        };
        for (event, seq) in events.iter_mut().zip(&seqs) {
            event.seq = *seq;
        }
        let (names, wake_all) = self.announce_locked(events).await;
        self.wake_consumers_of(&names, wake_all).await;
        Ok(seqs)
    }

    /// Tells of what store writes committed together with their own change.
    pub async fn announce(self: &Arc<Self>) {
        let bus = self.clone();
        self.to_its_end(async move {
            pausepoint::at(ANNOUNCE).await;
            let _publishing = bus.turn_to_publish().await;
            let (names, wake_all) = bus.announce_locked(Vec::new()).await;
            bus.wake_consumers_of(&names, wake_all).await;
        })
        .await;
    }

    #[must_use = "dropping a BusHold releases the bus hold immediately"]
    pub fn hold(&self, min_seq: i64) -> Option<BusHold> {
        let mut holds = self.holds.lock();
        if min_seq <= 0 || holds.closed {
            return None;
        }
        holds.next += 1;
        let token = holds.next;
        holds.by_token.insert(token, min_seq);
        Some(BusHold {
            holds: self.holds.clone(),
            token,
            released: false,
        })
    }

    fn min_held(&self) -> Option<i64> {
        self.holds.lock().by_token.values().min().copied()
    }

    fn visible_ceiling(&self, seq: i64) -> i64 {
        self.min_held().map_or(seq, |held| seq.min(held - 1))
    }

    fn is_held(&self, seq: i64) -> bool {
        self.min_held().is_some_and(|held| seq >= held)
    }

    fn announced_up_to(&self, head: i64) -> i64 {
        if !self.marked.load(Ordering::Acquire) {
            return self.visible_ceiling(head);
        }
        self.visible_ceiling(head.min(self.announced.load(Ordering::Acquire)))
    }

    async fn mark_head(&self) -> bool {
        match self.log.bounds().await {
            Ok((_, head)) => {
                self.mark(self.visible_ceiling(head));
                true
            }
            Err(err) => {
                self.logf(format!(
                    "bus: reading log bounds to place the announce mark: {err}"
                ));
                false
            }
        }
    }

    fn mark(&self, seq: i64) {
        self.announced.fetch_max(seq, Ordering::AcqRel);
        self.marked.store(true, Ordering::Release);
    }

    /// Reads the log forward from the announce mark, so it tells of every committed event once and in log order, whoever
    /// wrote it. The fallback is told when the log cannot be read.
    async fn announce_locked(&self, fallback: Vec<Event>) -> (Vec<String>, bool) {
        if !self.marked.load(Ordering::Acquire) && !self.mark_head().await {
            for event in fallback {
                if self.is_held(event.seq) {
                    break;
                }
                self.fan_out(event).await;
            }
            return (Vec::new(), self.min_held().is_none());
        }
        let mut names: Vec<String> = Vec::new();
        loop {
            let announced = self.announced.load(Ordering::Acquire);
            let limit = match self.min_held() {
                Some(held) if announced >= held - 1 => return (names, false),
                Some(held) => BATCH_SIZE.min(held - 1 - announced),
                None => BATCH_SIZE,
            };
            let events = match self.log.since(announced, limit).await {
                Ok(events) => events,
                Err(err) => {
                    self.logf(format!(
                        "bus: reading the log forward from seq {announced} to announce: {err}"
                    ));
                    for event in fallback {
                        if self.is_held(event.seq) {
                            break;
                        }
                        let seq = event.seq;
                        if seq > self.announced.load(Ordering::Acquire) {
                            self.fan_out(event).await;
                            self.announced.store(seq, Ordering::Release);
                        }
                    }
                    return (Vec::new(), self.min_held().is_none());
                }
            };
            let read = events.len() as i64;
            for event in events {
                if self.is_held(event.seq) {
                    return (names, false);
                }
                let seq = event.seq;
                if !names.contains(&event.name) {
                    names.push(event.name.clone());
                }
                self.fan_out(event).await;
                self.announced.store(seq, Ordering::Release);
            }
            if read < limit {
                return (names, false);
            }
        }
    }

    async fn fan_out(&self, event: Event) {
        let listeners: Vec<Listener> = self
            .listeners
            .lock()
            .by_id
            .values()
            .filter(|(filter, _)| filter.matches(&event.name))
            .map(|(_, listener)| listener.clone())
            .collect();
        let event = Arc::new(event);
        for listener in listeners {
            listener(event.clone()).await;
        }
    }

    async fn wake_consumers_of(&self, names: &[String], wake_all: bool) {
        if !wake_all && names.is_empty() {
            return;
        }
        let durables = self.consumers.lock().await.durables.clone();
        for durable in durables {
            if wake_all || durable.matches_any(names) {
                self.signal(&durable);
            }
        }
    }

    async fn durable(&self, name: &str) -> Option<Arc<Durable>> {
        let consumers = self.consumers.lock().await;
        consumers.durables.iter().find(|d| d.name == name).cloned()
    }

    pub async fn wake(&self, name: &str) {
        if let Some(durable) = self.durable(name).await {
            self.notify(&durable, true);
        }
    }

    /// Tells the listener of each matching event while it is being announced. The publisher waits for the listener, so it
    /// must not publish.
    pub fn subscribe<F: Future<Output = ()> + Send + 'static>(
        &self,
        filter: Filter,
        listener: impl Fn(Arc<Event>) -> F + Send + Sync + 'static,
    ) -> Subscription {
        let mut listeners = self.listeners.lock();
        let id = listeners.next;
        listeners.next += 1;
        let listener: Listener = Arc::new(move |event| Box::pin(listener(event)));
        listeners.by_id.insert(id, (filter, listener));
        Subscription {
            listeners: self.listeners.clone(),
            id,
        }
    }

    /// Adds a consumer, which starts at the head when it is new. An event whose handler fails is handed over again later.
    pub async fn register<F: Future<Output = Handled> + Send + 'static>(
        self: &Arc<Self>,
        name: &str,
        filter: Filter,
        handler: impl Fn(CancelCtx, Event) -> F + Send + Sync + 'static,
    ) -> Result<()> {
        let handler: Handler = Box::new(move |ctx, event| Box::pin(handler(ctx, event)));
        self.register_consumer(name, filter, None, handler).await
    }

    /// As `register`, with a function that runs before each batch and also decides about a gap: while it retries or halts,
    /// nothing is handed over.
    pub async fn register_with_pre_drain<
        P: Future<Output = PreDrain> + Send + 'static,
        F: Future<Output = Handled> + Send + 'static,
    >(
        self: &Arc<Self>,
        name: &str,
        filter: Filter,
        pre_drain: impl Fn(CancelCtx, Consumer, Option<Gap>) -> P + Send + Sync + 'static,
        handler: impl Fn(CancelCtx, Event) -> F + Send + Sync + 'static,
    ) -> Result<()> {
        let pre_drain: PreDrainer =
            Box::new(move |ctx, consumer, gap| Box::pin(pre_drain(ctx, consumer, gap)));
        let handler: Handler = Box::new(move |ctx, event| Box::pin(handler(ctx, event)));
        self.register_consumer(name, filter, Some(pre_drain), handler)
            .await
    }

    async fn register_consumer(
        self: &Arc<Self>,
        name: &str,
        filter: Filter,
        pre_drain: Option<PreDrainer>,
        handler: Handler,
    ) -> Result<()> {
        if name.trim().is_empty() {
            return Err(BusError("bus: consumer name is required".into()));
        }
        let mut consumers = self.consumers.lock().await;
        if consumers.durables.iter().any(|d| d.name == name) {
            return Err(BusError(format!("bus: consumer {name} already registered")));
        }
        if self.retiring.lock().contains(name) {
            return Err(BusError(format!(
                "bus: consumer {name} is being unregistered; retry once it is gone"
            )));
        }
        let (ctx, cancel) = self.life.ctx().with_cancel();
        let durable = Arc::new(Durable {
            name: name.into(),
            handler,
            pre_drain,
            wake: Notify::new(),
            ctx,
            cancel,
            done: CancellationToken::new(),
            launched: AtomicBool::new(false),
            state: Mutex::new(DurableState {
                filter,
                cursor: 0,
                stalled: String::new(),
                halted: String::new(),
                failures: 0,
                retired: false,
                busy: None,
            }),
        });
        if consumers.started {
            let (_, head) = self.log.bounds().await.map_err(failed(format!(
                "bus: reading log bounds to register {name}"
            )))?;
            self.init_consumer(&durable, self.announced_up_to(head))
                .await?;
            self.launch(&durable);
        }
        consumers.durables.push(durable);
        Ok(())
    }

    /// Waits until the consumer has finished the event it is handling, then forgets its cursor.
    pub async fn unregister(&self, name: &str) -> Result<()> {
        let (found, _retiring) = {
            let mut consumers = self.consumers.lock().await;
            let at = consumers.durables.iter().position(|d| d.name == name);
            self.retiring.lock().insert(name.into());
            let retiring = Retiring { bus: self, name };
            (at.map(|at| consumers.durables.remove(at)), retiring)
        };
        if let Some(durable) = found {
            durable.state.lock().retired = true;
            durable.cancel.cancel();
            if durable.launched.load(Ordering::Acquire) {
                durable.done.cancelled().await;
            }
        }
        self.log
            .delete_consumer(name)
            .await
            .map_err(failed(format!("bus: deleting consumer {name}")))
    }

    pub async fn registered(&self, name: &str) -> bool {
        self.durable(name).await.is_some()
    }

    fn launch(self: &Arc<Self>, durable: &Arc<Durable>) {
        let delivering = Delivering(durable.clone());
        let bus = self.clone();
        let launched = self.life.go("busDeliver", async move {
            bus.deliver(&delivering.0).await;
        });
        durable.launched.store(launched, Ordering::Release);
    }

    pub async fn start(self: &Arc<Self>) -> Result<()> {
        let mut consumers = self.consumers.lock().await;
        if consumers.started {
            return Ok(());
        }
        consumers.started = true;
        let (_, head) = self
            .log
            .bounds()
            .await
            .map_err(failed("bus: reading log bounds"))?;
        let visible_head = self.visible_ceiling(head);
        self.mark(visible_head);
        for durable in &consumers.durables {
            self.init_consumer(durable, visible_head).await?;
            self.launch(durable);
        }
        let retaining = self.clone();
        self.life
            .go("busRetain", async move { retaining.retain().await });
        Ok(())
    }

    async fn init_consumer(&self, durable: &Durable, head: i64) -> Result<()> {
        let name = &durable.name;
        let existing = self
            .log
            .consumer(name)
            .await
            .map_err(failed(format!("bus: loading consumer {name}")))?;
        let doing = if existing.is_some() {
            "updating"
        } else {
            "registering"
        };
        let saved = Consumer {
            name: name.clone(),
            cursor: existing.as_ref().map_or(head, |found| found.cursor),
            filter: durable.state.lock().filter.to_string(),
            enabled: existing.as_ref().is_none_or(|found| found.enabled),
            updated_at: None,
        };
        let (cursor, enabled) = (saved.cursor, saved.enabled);
        self.log
            .save_consumer(saved, self.now())
            .await
            .map_err(failed(format!("bus: {doing} consumer {name}")))?;
        durable.state.lock().cursor = cursor;
        if enabled && cursor < head {
            self.signal(durable);
        }
        Ok(())
    }

    /// Ends every consumer after the event it is handling, and waits for them.
    pub async fn stop(&self) {
        {
            let mut holds = self.holds.lock();
            holds.closed = true;
            holds.by_token.clear();
        }
        self.life.end();
        self.life.wait(|_| {}).await;
    }

    async fn deliver(&self, d: &Durable) {
        let mut timer = self
            .clock
            .new_timer(&format!("{DELIVER_TIMER}:{}", d.name), POLL_INTERVAL);
        let mut retrying = false;
        let mut halted = false;
        loop {
            tokio::select! {
                biased;
                () = d.ctx.token().cancelled() => return,
                _ = timer.fired(), if !halted => {}
                () = d.wake.notified() => {
                    if retrying || d.is_halted() {
                        drop(d.take_busy());
                        continue;
                    }
                }
            }
            let _busy = d.take_busy();
            let failures = d.state.lock().failures;
            retrying = false;
            halted = false;
            match self.drain(d).await {
                Ok(()) | Err(Undrained::Disabled) => {
                    timer.reset(POLL_INTERVAL);
                }
                Err(Undrained::Retry(why)) => {
                    if d.ctx.err().is_some() {
                        return;
                    }
                    let wait = backoff(failures + 1);
                    retrying = true;
                    timer.reset(wait);
                    d.record_failure(&why, failures + 1);
                    self.logf(format!(
                        "bus: consumer {} stalled at seq {} (attempt {}, retry in {}): {why}",
                        d.name,
                        d.position() + 1,
                        failures + 1,
                        golang::duration_string(wait)
                    ));
                }
                Err(Undrained::Halt(why)) => {
                    if d.ctx.err().is_some() {
                        return;
                    }
                    halted = true;
                    timer.stop();
                    d.record_halt(&why);
                    self.logf(format!(
                        "bus: consumer {} halted at seq {}: {why}",
                        d.name,
                        d.position() + 1,
                    ));
                }
            }
        }
    }

    /// Keeps a step clock from moving on until the consumer has drained what it was woken for.
    fn signal(&self, d: &Durable) {
        self.notify(d, false);
    }

    fn notify(&self, d: &Durable, clear_halt: bool) {
        {
            let mut state = d.state.lock();
            if clear_halt {
                state.halted.clear();
            } else if !state.halted.is_empty() {
                return;
            }
            if state.busy.is_none() && d.ctx.err().is_none() {
                state.busy = Some(self.clock.hold_for(format_args!("bus consumer {}", d.name)));
            }
        }
        d.wake.notify_one();
    }

    async fn registration(&self, d: &Durable, reading: &str, gone: &str) -> Drained<Consumer> {
        let read = self.log.consumer(&d.name).await;
        read.map_err(|err| format!("{reading}: {err}"))?
            .ok_or_else(|| Undrained::Retry(format!("registration for {} {gone}", d.name)))
    }

    async fn advance_past_gap(&self, d: &Durable, gap: Gap) -> Drained<()> {
        self.advance(d, gap.head).await?;
        self.logf(format!(
            "bus: consumer {} resumed at head {}; {} event(s) were trimmed before its cursor {}",
            d.name, gap.head, gap.missed, gap.cursor
        ));
        Ok(())
    }

    /// False when the consumer is disabled.
    async fn prepare(&self, d: &Durable) -> Drained<bool> {
        let registration = self
            .registration(d, "reading registration", "disappeared")
            .await?;
        d.state.lock().cursor = registration.cursor;
        if !registration.enabled {
            return Ok(false);
        }
        let (earliest, head) = self
            .log
            .bounds()
            .await
            .map_err(|err| format!("reading log bounds: {err}"))?;
        let cursor = registration.cursor;
        let gap = (cursor < earliest - 1).then(|| Gap {
            cursor,
            earliest,
            head: self.announced_up_to(head),
            missed: earliest - 1 - cursor,
        });
        let Some(pre_drain) = &d.pre_drain else {
            if let Some(gap) = gap {
                self.advance_past_gap(d, gap).await?;
            }
            return Ok(true);
        };
        match pre_drain(d.ctx.clone(), registration, gap).await {
            PreDrain::Proceed => {}
            PreDrain::AdvanceToHead => {
                if let Some(gap) = gap {
                    self.advance_past_gap(d, gap).await?;
                }
            }
            PreDrain::Retry(why) => {
                if d.ctx.err().is_some() {
                    return Ok(false);
                }
                return Err(Undrained::Retry(format!("before draining: {why}")));
            }
            PreDrain::Halt(why) => {
                if d.ctx.err().is_some() {
                    return Ok(false);
                }
                return Err(Undrained::Halt(format!("before draining: {why}")));
            }
        }
        let registration = self
            .registration(
                d,
                "reading registration after pre-drain",
                "disappeared during pre-drain",
            )
            .await?;
        d.state.lock().cursor = registration.cursor;
        Ok(registration.enabled)
    }

    async fn drain(&self, d: &Durable) -> Drained<()> {
        if d.pre_drain.is_none() && !self.prepare(d).await? {
            return Ok(());
        }
        let mut checked = self.now();
        loop {
            if d.ctx.err().is_some() {
                return Ok(());
            }
            if d.pre_drain.is_some() && !self.prepare(d).await? {
                return Ok(());
            }
            let cursor = d.position();
            let fence = if self.marked.load(Ordering::Acquire) {
                Some(self.visible_ceiling(self.announced.load(Ordering::Acquire)))
            } else {
                self.min_held().map(|held| held - 1)
            };
            if fence.is_some_and(|fence| cursor >= fence) {
                d.clear_failure();
                return Ok(());
            }
            let limit = fence.map_or(BATCH_SIZE, |fence| BATCH_SIZE.min(fence - cursor));
            let mut events = self
                .log
                .since(cursor, limit)
                .await
                .map_err(|err| format!("reading log: {err}"))?;
            if let Some(fence) = fence {
                let visible = events
                    .iter()
                    .take_while(|event| event.seq <= fence && !self.is_held(event.seq))
                    .count();
                events.truncate(visible);
            }
            if events.is_empty() {
                d.clear_failure();
                return Ok(());
            }
            let read = events.len() as i64;
            let mut skipped = None;
            for event in events {
                if d.ctx.err().is_some() || self.killed(d, &mut checked).await? {
                    return Ok(());
                }
                if !d.state.lock().filter.matches(&event.name) {
                    skipped = Some(event.seq);
                    continue;
                }
                if let Some(seq) = skipped.take() {
                    self.advance(d, seq).await?;
                }
                let (seq, name) = (event.seq, event.name.clone());
                match (d.handler)(d.ctx.clone(), event).await {
                    Handled::Done => {}
                    Handled::Retry(why) => {
                        if d.ctx.err().is_some() {
                            return Ok(());
                        }
                        return Err(Undrained::Retry(format!(
                            "handling {name} (seq {seq}): {why}"
                        )));
                    }
                    Handled::Halt(why) => {
                        if d.ctx.err().is_some() {
                            return Ok(());
                        }
                        return Err(Undrained::Halt(format!(
                            "handling {name} (seq {seq}): {why}"
                        )));
                    }
                }
                pausepoint::at(EVENT_HANDLED).await;
                self.advance(d, seq).await?;
                d.clear_failure();
            }
            if let Some(seq) = skipped {
                self.advance(d, seq).await?;
                d.clear_failure();
            }
            if read < BATCH_SIZE {
                return Ok(());
            }
        }
    }

    /// Reads the kill switch again at most once each poll interval.
    async fn killed(&self, d: &Durable, checked: &mut SystemTime) -> Drained<bool> {
        let now = self.now();
        if now.duration_since(*checked).unwrap_or_default() < POLL_INTERVAL {
            return Ok(false);
        }
        *checked = now;
        let registration = self
            .registration(d, "reading registration", "disappeared")
            .await?;
        Ok(!registration.enabled)
    }

    async fn advance(&self, d: &Durable, seq: i64) -> Drained<()> {
        if d.state.lock().retired {
            return Ok(());
        }
        let moved = self
            .log
            .set_cursor(&d.name, seq, self.now())
            .await
            .map_err(|err| format!("persisting cursor: {err}"))?;
        if !moved {
            return Err(Undrained::Disabled);
        }
        d.state.lock().cursor = seq;
        pausepoint::at(CURSOR_ADVANCED).await;
        Ok(())
    }

    async fn retain(&self) {
        let mut timer = self.clock.new_timer(TRIM_TIMER, TRIM_INTERVAL);
        loop {
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                _ = timer.fired() => {}
            }
            let _ = self.trim().await;
            self.report_loud_producers().await;
            timer.reset(TRIM_INTERVAL);
        }
    }

    pub async fn report_loud_producers(&self) {
        match self.status().await {
            Ok(status) => {
                for health in status.health {
                    if health.kind == PRODUCER_SURGING {
                        self.logf(format!("bus: {}", health.message));
                    }
                }
            }
            Err(err) => self.logf(format!(
                "bus: reading the log to check producer rates: {err}"
            )),
        }
    }

    /// Removes what is past the retention window, then compacts, then removes what leaves once it is read. Each runs even
    /// when one before it fails.
    /// What one retention pass removed, which is not nothing when only a part of it failed.
    pub async fn trim(&self) -> (usize, Result<()>) {
        let trimmed = match self.log.trim(self.now() - self.retention).await {
            Ok(removed) => {
                if removed > 0 {
                    self.logf(format!(
                        "bus: trimmed {removed} event(s) older than {}",
                        golang::duration_string(self.retention)
                    ));
                }
                Ok(removed)
            }
            Err(err) => {
                self.logf(format!("bus: retention pass failed: {err}"));
                Err(BusError(format!("retention pass: {err}")))
            }
        };
        let compacted = self.compact().await;
        let left = self.remove_read().await;
        let removed = |pass: &Result<usize>| *pass.as_ref().unwrap_or(&0);
        (
            removed(&trimmed) + removed(&compacted) + removed(&left),
            trimmed.and(compacted).and(left).map(|_| ()),
        )
    }

    async fn remove_read(&self) -> Result<usize> {
        if self.leaves_once_read.is_empty() {
            return Ok(0);
        }
        let pass = async {
            let floor = self.consumer_floor().await?;
            let removed = self.log.remove_read(self.leaves_once_read, floor).await;
            removed.map_err(|err| BusError(err.to_string()))
        };
        let removed = pass.await.map_err(|err| {
            self.logf(format!("bus: removing read events failed: {err}"));
            BusError(format!("removing read events: {err}"))
        })?;
        if removed > 0 {
            self.logf(format!(
                "bus: removed {removed} event(s) that every consumer has read"
            ));
        }
        Ok(removed)
    }

    async fn compact(&self) -> Result<usize> {
        if self.compactable.is_empty() {
            return Ok(0);
        }
        let pass = async {
            let floor = self.consumer_floor().await?;
            let compacted = self.log.compact(self.compactable, floor).await;
            Ok((compacted.map_err(|err| BusError(err.to_string()))?, floor))
        };
        let (compacted, floor) = pass.await.map_err(|err: BusError| {
            self.logf(format!("bus: compaction pass failed: {err}"));
            BusError(format!("compaction pass: {err}"))
        })?;
        if compacted > 0 {
            self.logf(format!(
                "bus: compacted {compacted} superseded event(s) at or below seq {floor}"
            ));
        }
        Ok(compacted)
    }

    async fn consumer_floor(&self) -> Result<i64> {
        let consumers = self
            .log
            .consumers()
            .await
            .map_err(failed("listing consumers"))?;
        if let Some(floor) = retention_floor(&consumers) {
            return Ok(floor.cursor);
        }
        let (_, head) = self
            .log
            .bounds()
            .await
            .map_err(failed("reading log bounds"))?;
        Ok(head)
    }
}

/// Marks a consumer done and lets a step clock move on, however its delivery ends.
struct Delivering(Arc<Durable>);

impl Drop for Delivering {
    fn drop(&mut self) {
        drop(self.0.take_busy());
        self.0.done.cancel();
    }
}

impl Durable {
    fn matches_any(&self, names: &[String]) -> bool {
        let state = self.state.lock();
        names.iter().any(|name| state.filter.matches(name))
    }

    fn position(&self) -> i64 {
        self.state.lock().cursor
    }

    fn take_busy(&self) -> Option<Hold> {
        self.state.lock().busy.take()
    }

    fn is_halted(&self) -> bool {
        !self.state.lock().halted.is_empty()
    }

    fn record_failure(&self, why: &str, failures: u32) {
        let mut state = self.state.lock();
        if !state.retired {
            state.stalled = why.into();
            state.halted.clear();
            state.failures = failures;
        }
    }

    fn record_halt(&self, why: &str) {
        let busy = {
            let mut state = self.state.lock();
            if !state.retired {
                state.halted = why.into();
                state.stalled.clear();
                state.failures = 0;
            }
            state.busy.take()
        };
        drop(busy);
    }

    fn clear_failure(&self) {
        let mut state = self.state.lock();
        state.stalled.clear();
        state.halted.clear();
        state.failures = 0;
    }
}

fn backoff(attempt: u32) -> Duration {
    let doubled = 2u32.checked_pow(attempt.saturating_sub(1));
    doubled.map_or(RETRY_CAP, |by| RETRY_BASE.saturating_mul(by).min(RETRY_CAP))
}
