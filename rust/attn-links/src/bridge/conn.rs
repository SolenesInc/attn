use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use attn_rt::clock::FuncTimer;
use attn_rt::{CancelCtx, CancelGuard, Clock, Lifetime, gojson, golang, pausepoint};
use parking_lot::Mutex;
use serde::Serialize;
use tokio::sync::{Notify, mpsc, watch};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::channels::{Handlers, dispatch};
use super::error::{Error, Kind};
use super::hello::Identity;
use super::input::InputSender;
use super::lines::Lines;
use super::output_credit::OutputCredit;
use super::raw::RawControl;
use super::transport::{Channel, NewChannel, Transport};

pub const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(500);
pub const STALL_AFTER: Duration = Duration::from_secs(3);
pub const LOST_AFTER: Duration = Duration::from_mins(1);
pub const ANSWER_WITHIN: Duration = Duration::from_secs(10);
pub const REFUSED_RETRY_INTERVAL: Duration = Duration::from_secs(10);
pub const RECONNECT_INTERVAL: Duration = Duration::from_secs(2);

pub const HEARTBEAT_TIMER: &str = "bridge-heartbeat";
pub const STALL_TIMER: &str = "bridge-stall";
pub const LOST_TIMER: &str = "bridge-lost";
pub const ANSWER_TIMER: &str = "bridge-answer";
pub const RETRY_TIMER: &str = "bridge-retry";

const CONNECTION_CLOSED: &str = "bridge-connection-closed";

/// Ends every read and write on a connection whose peer has not answered within `ANSWER_WITHIN`.
pub struct AnswerDeadline {
    life: Lifetime,
    clock: Clock,
    control: RawControl,
    timer: Mutex<Option<FuncTimer>>,
}

impl AnswerDeadline {
    pub fn start(life: &Lifetime, clock: &Clock, control: RawControl) -> AnswerDeadline {
        let deadline = AnswerDeadline {
            life: life.clone(),
            clock: clock.clone(),
            control,
            timer: Mutex::new(None),
        };
        deadline.restart();
        deadline
    }

    pub fn restart(&self) {
        let control = self.control.clone();
        let expire =
            move || -> attn_rt::BoxFuture<()> { Box::pin(async move { control.expire() }) };
        let mut timer = self.timer.lock();
        drop(timer.take());
        *timer = Some(
            self.life
                .after_func(&self.clock, ANSWER_TIMER, ANSWER_WITHIN, expire),
        );
    }

    /// The peer has answered. Fails when that was too late.
    pub fn met(self) -> Result<(), Error> {
        match self.timer.lock().take().map(FuncTimer::stop) {
            Some(true) => Ok(()),
            _ => Err(Error::timeout()),
        }
    }
}

gojson::from_json! {
    #[derive(Serialize)]
    struct Heartbeat {
        #[serde(skip_serializing_if = "is_zero")]
        beat: u64,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        echo: bool,
    }
}
gojson::to_json!(Heartbeat);

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if passes a reference to the field"
)]
fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Connecting,
    Connected,
    Stalled,
    Lost,
    Refused,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Connecting => "connecting",
            State::Connected => "connected",
            State::Stalled => "stalled",
            State::Lost => "lost",
            State::Refused => "refused",
        }
    }
}

/// What a bridge goes through. One who reads late gets the newest, and none comes after the bridge ended.
pub struct States(watch::Receiver<State>);

impl States {
    pub async fn next(&mut self) -> Option<State> {
        self.0.changed().await.ok()?;
        Some(*self.0.borrow_and_update())
    }
}

/// A bridge whose two sides know each other.
#[derive(Clone)]
pub struct Conn(Arc<Inner>);

struct Inner {
    life: Lifetime,
    clock: Clock,
    ctx: CancelCtx,
    cancel: CancelGuard,
    peer: Identity,
    remote: String,
    transport: Transport,
    credit: OutputCredit,
    input: OnceLock<InputSender>,
    heartbeat_gap: AtomicU64,
    states: Mutex<Option<watch::Sender<State>>>,
    watched: Mutex<Option<watch::Receiver<State>>>,
    done: CancellationToken,
    err: OnceLock<Error>,
}

/// What a new bridge does with the channels that its peer opens.
pub(super) struct Serves {
    pub handlers: Handlers,
    pub after: Option<CancellationToken>,
    pub incoming: mpsc::UnboundedReceiver<NewChannel>,
}

impl Conn {
    pub(super) fn pending(
        life: &Lifetime,
        clock: &Clock,
        ctx: &CancelCtx,
        transport: Transport,
        remote: String,
        peer: Identity,
    ) -> Conn {
        let (ctx, cancel) = ctx.with_cancel();
        let (states, watched) = watch::channel(State::Connecting);
        let done = CancellationToken::new();
        Conn(Arc::new(Inner {
            life: life.clone(),
            clock: clock.clone(),
            ctx,
            cancel,
            peer,
            remote,
            transport,
            credit: OutputCredit::start(life, done.clone()),
            input: OnceLock::new(),
            heartbeat_gap: AtomicU64::new(0),
            states: Mutex::new(Some(states)),
            watched: Mutex::new(Some(watched)),
            done,
            err: OnceLock::new(),
        }))
    }

    /// The longest that nothing came from the peer.
    pub fn max_heartbeat_gap(&self) -> Duration {
        Duration::from_nanos(self.0.heartbeat_gap.load(Ordering::Relaxed))
    }

    pub fn ctx(&self) -> &CancelCtx {
        &self.0.ctx
    }

    pub fn peer(&self) -> &Identity {
        &self.0.peer
    }

    pub fn remote(&self) -> &str {
        &self.0.remote
    }

    /// Only the first call gets them.
    pub fn states(&self) -> Option<States> {
        self.0.watched.lock().take().map(States)
    }

    pub async fn done(&self) {
        self.0.done.cancelled().await;
    }

    /// Why the bridge ended, once it has.
    pub async fn err(&self) -> Error {
        self.done().await;
        self.0.err.get().cloned().unwrap_or_else(Error::eof)
    }

    /// Ends the bridge without waiting for its end.
    pub fn cancel(&self) {
        self.0.cancel.cancel();
    }

    pub async fn close(&self) {
        self.cancel();
        self.done().await;
    }

    /// Whether two are the same bridge.
    pub fn is(&self, other: &Conn) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(super) fn life(&self) -> &Lifetime {
        &self.0.life
    }

    pub(super) fn transport(&self) -> &Transport {
        &self.0.transport
    }

    pub(super) fn credit(&self) -> &OutputCredit {
        &self.0.credit
    }

    pub(super) fn input(&self) -> &OnceLock<InputSender> {
        &self.0.input
    }

    /// Carries the bridge from here on, in tasks of its own.
    pub(super) fn start(&self, serves: Serves, control: Arc<Channel>, lines: Lines) {
        let conn = self.clone();
        let started = self.0.life.go("bridgeConn", async move {
            conn.run(serves, control, lines).await;
        });
        if !started {
            self.abort(Error::of(Kind::Canceled, "context canceled"));
        }
    }

    /// Ends a bridge that nothing carries.
    pub(super) fn abort(&self, err: Error) {
        let _ = self.0.err.set(err);
        self.cancel();
        self.0.states.lock().take();
        self.0.done.cancel();
    }

    fn publish(&self, state: State) {
        if let Some(states) = &*self.0.states.lock() {
            let _ = states.send(state);
        }
    }

    async fn run(self, serves: Serves, control: Arc<Channel>, lines: Lines) {
        let dispatched = CancellationToken::new();
        let guard = dispatched.clone().drop_guard();
        let conn = self.clone();
        self.0.life.go("bridgeDispatch", async move {
            let _guard = guard;
            dispatch(&conn, serves).await;
        });
        let ended = self.watch(&control, lines).await;
        let _ = self.0.err.set(ended);
        pausepoint::at(CONNECTION_CLOSED).await;
        self.cancel();
        self.0.transport.close();
        dispatched.cancelled().await;
        self.0.transport.wait().await;
        self.publish(State::Lost);
        self.0.states.lock().take();
        self.0.done.cancel();
    }

    /// Returns why the bridge ended.
    async fn watch(&self, control: &Channel, mut lines: Lines) -> Error {
        let (alive, mut life) = mpsc::channel(1);
        let echoes = Notify::new();
        let listening = async {
            loop {
                let frame: Heartbeat = match lines.next().await {
                    Err(err) => return err,
                    Ok(line) => match gojson::parse(&line) {
                        Err(err) => return Error::new(err.to_string()),
                        Ok(frame) => frame,
                    },
                };
                if frame.beat != 0 {
                    echoes.notify_one();
                }
                let _ = alive.send(()).await;
            }
        };
        let lost = |err: Error| err.within(&format!("bridge to {} lost", self.0.peer.daemon_id));
        tokio::select! {
            err = self.0.ctx.done() => err.into(),
            err = listening => lost(err),
            err = self.beat(control, &echoes) => lost(err),
            err = self.wait_for_life(&mut life) => lost(err),
        }
    }

    async fn beat(&self, control: &Channel, echoes: &Notify) -> Error {
        let clock = &self.0.clock;
        let mut beat = clock.new_timer(HEARTBEAT_TIMER, HEARTBEAT_INTERVAL);
        let mut seq = 0;
        let mut answered_at: Option<Duration> = None;
        loop {
            let mut frame = Heartbeat::default();
            tokio::select! {
                _ = beat.fired() => {
                    beat.reset(HEARTBEAT_INTERVAL);
                    let now = clock.monotonic();
                    if answered_at.is_some_and(|at| now.saturating_sub(at) <= HEARTBEAT_INTERVAL) {
                        continue;
                    }
                    seq += 1;
                    frame.beat = seq;
                }
                () = echoes.notified() => {
                    frame.echo = true;
                    answered_at = Some(clock.monotonic());
                }
            }
            if let Err(err) = write_line(control, &frame).await {
                return err;
            }
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "it measures the gap between heartbeats of a real connection"
    )]
    async fn wait_for_life(&self, life: &mut mpsc::Receiver<()>) -> Error {
        let clock = &self.0.clock;
        let mut stall = clock.new_timer(STALL_TIMER, STALL_AFTER);
        let mut lost = clock.new_timer(LOST_TIMER, LOST_AFTER);
        self.publish(State::Connected);
        let mut stalled = false;
        let mut last = Instant::now();
        loop {
            tokio::select! {
                Some(()) = life.recv() => {
                    let gap = u64::try_from(last.elapsed().as_nanos()).unwrap_or(u64::MAX);
                    last = Instant::now();
                    self.0.heartbeat_gap.fetch_max(gap, Ordering::Relaxed);
                    stall.reset(STALL_AFTER);
                    lost.reset(LOST_AFTER);
                    if std::mem::take(&mut stalled) {
                        self.publish(State::Connected);
                    }
                }
                _ = stall.fired() => {
                    stalled = true;
                    self.publish(State::Stalled);
                }
                _ = lost.fired() => {
                    return Error::of(Kind::Timeout, "no frame for 1m0s");
                }
            }
        }
    }
}

/// Go's json.Encoder: the value on a line of its own.
pub(super) async fn write_line(to: &Channel, value: &(impl Serialize + Sync)) -> Result<(), Error> {
    to.write(&line(value)?).await
}

pub(super) fn line(value: &impl Serialize) -> Result<Vec<u8>, Error> {
    let line = golang::json(value).map_err(|err| Error::new(err.to_string()))?;
    Ok((line + "\n").into_bytes())
}
