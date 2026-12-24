//! Carries one stream of loads to one screen, such as a chat's timeline: deflated, in order, held back while the screen is
//! behind, and kept for a while when the screen goes away.

mod deflate;

use std::collections::HashMap;
use std::sync::{Arc, Weak};
use std::time::Duration;

use attn_rt::clock::FuncTimer;
use attn_rt::{BoxFuture, CancelCtx, CancelGuard, Clock, KeyedLocks, Lifetime};
use parking_lot::Mutex;
use tokio::sync::Notify;

use deflate::Deflater;
pub use deflate::{Inflater, deflate, inflate};

/// Deflated load a courier sends ahead of its screen's acknowledgements.
// On the three recorded Claude Code runs of seed s-b7122f (link-lab-data.json, 2026-11-30) a chat's screen 2 s away holds at
// most 0.8 KB of plain load unacknowledged and one 5 s away 1.7 KB, after opening at 1.8 to 4.5 KB (6 KB on a scripted 301-run
// conversation). A measured tool call with 3,000 lines of output changed the timeline by 5 to 15 KB at once (s-9afkpb,
// live-5.txt). Deflated, those runs send 18 to 40% of their plain bytes (s-sww7cy), so the budget is further past them.
pub const SEND_AHEAD: usize = 16 << 10;

/// How many messages a courier sends ahead of its screen's acknowledgements, so a screen that falls behind gets fewer,
/// larger changes before its 256-slot control lane can fill.
// A streaming change deflates to about 23 bytes, so SEND_AHEAD alone let a screen that acknowledged nothing through 60 s of the
// spike's fastest Claude stream (46 lines a second) hold 706 messages; one that acknowledges at once holds 1, and 8 chats
// streaming into a stalled socket stay within the lane's command backlog of 128 (timeline C9 receipt, seed s-4z5wca, 2026-12-08).
pub const MESSAGES_AHEAD: usize = 16;

/// How long a courier whose screen went away stays kept.
// A screen notices a dead link and comes back within the bridge's loss (60 s), the daemon's ping deadline (30 s and 10 s) and
// the app's last retry (5 s, native/crates/attn-client/src/link.rs): 105 s.
pub const GRACE: Duration = Duration::from_mins(2);

pub const GRACE_TIMER: &str = "courier-grace";

const STOPPING: &str = "attn is stopping";

pub struct Load {
    pub bytes: Vec<u8>,
    /// It stands alone. One that is not fresh changes the loads before it.
    pub fresh: bool,
}

/// Waits for the next load. It is asked for one load at a time and ends when the context does.
pub type Source = Box<dyn FnMut(CancelCtx) -> BoxFuture<Result<Load, String>> + Send>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub n: i64,
    pub fresh: bool,
    pub deflated: Arc<[u8]>,
}

/// Where a courier's messages go. The courier calls it while it holds its locks, so that messages leave in order: it only
/// queues, and never calls the courier back.
pub struct Screen {
    pub send: Box<dyn Fn(Message) + Send + Sync>,
    pub end: Box<dyn Fn(&str) + Send + Sync>,
    pub lost: Box<dyn Fn(&str) + Send + Sync>,
}

pub struct Couriers(Arc<Shared>);

struct Shared {
    life: Lifetime,
    clock: Clock,
    /// Holds a second screen for the same id until the first has opened its source.
    opening: KeyedLocks<String>,
    by_id: Mutex<HashMap<String, Arc<Courier>>>,
}

struct Courier {
    shared: Weak<Shared>,
    id: String,
    state: Mutex<State>,
    room: Notify,
}

struct State {
    channel: Option<Arc<Screen>>,
    sent: Vec<Message>,
    unacked: usize,
    next: i64,
    running: Option<CancelGuard>,
    grace: Option<FuncTimer>,
    leaves: u64,
    closed: bool,
}

/// One screen's hold on a courier, until it leaves or another screen takes its place.
pub struct Channel {
    courier: Arc<Courier>,
    screen: Arc<Screen>,
}

impl Couriers {
    pub fn new(life: Lifetime, clock: Clock) -> Couriers {
        Couriers(Arc::new(Shared {
            life,
            clock,
            opening: KeyedLocks::default(),
            by_id: Mutex::default(),
        }))
    }

    /// Goes on with the courier of that id when the screen says how far it got and the courier still has the rest.
    /// Otherwise a new one takes its place.
    pub async fn carry<F: Future<Output = Result<Source, String>>>(
        &self,
        id: &str,
        resume: Option<i64>,
        screen: Screen,
        open: impl FnOnce(CancelCtx) -> F,
    ) -> Result<Channel, String> {
        let shared = &self.0;
        let screen = Arc::new(screen);
        let _turn = shared.opening.lock(id.to_string()).await;
        if let Some(courier) = shared.resume_or_remove(id, resume, &screen) {
            return Ok(Channel { courier, screen });
        }
        let (ctx, running) = shared.life.ctx().with_cancel();
        let source = open(ctx.clone()).await?;
        let courier = Arc::new(Courier {
            shared: Arc::downgrade(shared),
            id: id.into(),
            state: Mutex::new(State {
                channel: Some(screen.clone()),
                sent: Vec::new(),
                unacked: 0,
                next: 0,
                running: Some(running),
                grace: None,
                leaves: 0,
                closed: false,
            }),
            room: Notify::new(),
        });
        let mut by_id = shared.by_id.lock();
        let carrying = courier.clone();
        if !shared.life.go("courier", carrying.run(ctx, source)) {
            return Err(STOPPING.into());
        }
        by_id.insert(id.into(), courier.clone());
        Ok(Channel { courier, screen })
    }
}

impl Channel {
    /// The screen has applied every message up to that one.
    pub fn ack(&self, applied: i64) {
        let mut state = self.courier.state.lock();
        if state.is_held_by(&self.screen) {
            self.courier.forget_through(&mut state, applied);
        }
    }

    /// The screen went away and may come back.
    pub fn leave(&self) {
        let mut state = self.courier.state.lock();
        if !state.is_held_by(&self.screen) || state.closed {
            return;
        }
        let Some(shared) = self.courier.shared.upgrade() else {
            return;
        };
        state.channel = None;
        state.leaves += 1;
        let (left, leave) = (self.courier.clone(), state.leaves);
        let expire = move || -> BoxFuture<()> { Box::pin(async move { left.expire(leave) }) };
        let grace = shared
            .life
            .after_func(&shared.clock, GRACE_TIMER, GRACE, expire);
        state.grace = Some(grace);
    }

    pub fn close(&self) {
        self.courier
            .remove_if(|state| state.is_held_by(&self.screen), None);
    }

    pub fn screen(&self) -> &Screen {
        &self.screen
    }
}

/// Whoever stops carrying without a word leaves: the grace then ends the courier.
impl Drop for Channel {
    fn drop(&mut self) {
        self.leave();
    }
}

impl Shared {
    fn resume_or_remove(
        &self,
        id: &str,
        resume: Option<i64>,
        screen: &Arc<Screen>,
    ) -> Option<Arc<Courier>> {
        let mut by_id = self.by_id.lock();
        let courier = by_id.get(id)?.clone();
        if resume.is_some_and(|applied| courier.resume(screen, applied)) {
            return Some(courier);
        }
        by_id.remove(id);
        courier.close(&mut courier.state.lock());
        None
    }
}

impl State {
    fn is_held_by(&self, screen: &Arc<Screen>) -> bool {
        let holder = self.channel.as_ref();
        holder.is_some_and(|holder| Arc::ptr_eq(holder, screen))
    }

    fn has_room(&self) -> bool {
        self.unacked < SEND_AHEAD && self.sent.len() < MESSAGES_AHEAD
    }

    /// Whether what is kept leads on from the last message that the screen applied.
    fn can_resume(&self, applied: i64) -> bool {
        if self.closed || applied > self.next {
            return false;
        }
        match self.sent.first() {
            None => applied == self.next,
            Some(first) => first.fresh || applied >= first.n - 1,
        }
    }
}

impl Courier {
    fn expire(self: &Arc<Self>, leave: u64) {
        self.remove_if(
            |state| state.channel.is_none() && state.leaves == leave,
            None,
        );
    }

    fn end(self: &Arc<Self>, reason: &str) {
        self.remove_if(|_| true, Some(reason));
    }

    /// Its screen gets the reason while the locks are held, so before anything from a courier that takes the id next.
    fn remove_if(self: &Arc<Self>, still: impl FnOnce(&State) -> bool, reason: Option<&str>) {
        let shared = self.shared.upgrade();
        let mut by_id = shared.as_ref().map(|shared| shared.by_id.lock());
        let mut state = self.state.lock();
        if state.closed || !still(&state) {
            return;
        }
        if let Some(by_id) = &mut by_id
            && by_id.get(&self.id).is_some_and(|c| Arc::ptr_eq(c, self))
        {
            by_id.remove(&self.id);
        }
        if let Some(reason) = reason
            && let Some(holder) = &state.channel
        {
            (holder.end)(reason);
        }
        self.close(&mut state);
    }

    fn close(&self, state: &mut State) {
        state.closed = true;
        state.channel = None;
        state.sent.clear();
        state.running = None;
        state.grace = None;
        self.room.notify_waiters();
    }

    fn resume(&self, screen: &Arc<Screen>, applied: i64) -> bool {
        let mut state = self.state.lock();
        if !state.can_resume(applied) {
            return false;
        }
        state.grace = None;
        state.channel = Some(screen.clone());
        self.forget_through(&mut state, applied);
        for message in &state.sent {
            (screen.send)(message.clone());
        }
        true
    }

    fn forget_through(&self, state: &mut State, applied: i64) {
        let applied = state.sent.iter().take_while(|m| m.n <= applied).count();
        let forgotten: usize = state.sent.drain(..applied).map(|m| m.deflated.len()).sum();
        state.unacked -= forgotten;
        self.room.notify_waiters();
    }

    async fn run(self: Arc<Self>, ctx: CancelCtx, mut source: Source) {
        let mut deflater = Deflater::default();
        loop {
            if ctx.wait(self.has_room()).await.is_err() {
                return;
            }
            let load = source(ctx.clone()).await;
            if ctx.err().is_some() {
                return;
            }
            match load {
                Ok(load) => {
                    let deflated = deflater.deflate(&load.bytes, load.fresh);
                    self.deliver(deflated.into(), load.fresh);
                }
                Err(reason) => {
                    self.end(&reason);
                    return;
                }
            }
        }
    }

    async fn has_room(&self) {
        loop {
            let changed = self.room.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let state = self.state.lock();
                if state.closed || state.has_room() {
                    return;
                }
            }
            changed.await;
        }
    }

    fn deliver(&self, deflated: Arc<[u8]>, fresh: bool) {
        let mut state = self.state.lock();
        if state.closed {
            return;
        }
        state.next += 1;
        if fresh {
            state.sent.clear();
            state.unacked = 0;
        }
        state.unacked += deflated.len();
        let message = Message {
            n: state.next,
            fresh,
            deflated,
        };
        state.sent.push(message.clone());
        if let Some(screen) = &state.channel {
            (screen.send)(message);
        }
    }
}
