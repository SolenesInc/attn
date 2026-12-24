use std::time::{Duration, SystemTime};

use attn_harness::harness::TerminalID;
use attn_rt::{CancelCtx, CancelGuard, CtxError};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use super::last_line;

/// What a server runs: its program, the program's version, and a digest of its configuration. An empty part is not known.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    pub binary: String,
    pub version: String,
    pub config_hash: String,
}

impl Spec {
    pub fn drifted(&self, desired: &Spec) -> bool {
        let differs = |applied: &str, desired: &str| {
            !applied.is_empty() && !desired.is_empty() && applied != desired
        };
        differs(&self.config_hash, &desired.config_hash)
            || differs(&self.binary, &desired.binary)
            || differs(&self.version, &desired.version)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RestartState {
    pub requested: bool,
    pub swapping: bool,
    /// When a restart that does not wait kills what still runs.
    pub force_at: Option<SystemTime>,
    /// Why the last restart did not happen, and what it was asked for.
    pub refusal: String,
    pub refused_on: String,
}

/// The server of one profile.
pub struct Instance<S> {
    pub profile: String,
    pub terminal: TerminalID,
    pub state: S,
    /// Held while the server starts, stops or is replaced.
    pub ensuring: tokio::sync::Mutex<()>,
    seen: Mutex<Seen>,
}

#[derive(Default)]
struct Seen {
    generation: u64,
    following: Option<CancelGuard>,
    leases: usize,
    /// Fires when the drain under way ends.
    draining: Option<CancellationToken>,
    connected: bool,
    applied: Spec,
    exited: Option<CancellationToken>,
    failed: Option<(Duration, String)>,
    restart: RestartState,
    force_now: bool,
}

/// What a decision about a restart rests on, all of one moment.
#[derive(Clone, PartialEq)]
pub(super) struct Observed {
    pub connected: bool,
    pub leased: bool,
    pub draining: bool,
    pub applied: Spec,
    pub restart: RestartState,
}

pub(super) enum Drain<'a, S> {
    Acquired(Draining<'a, S>),
    /// A session took a lease.
    Leased,
    Disconnected,
    /// The server changed since it was looked at.
    Changed,
}

/// No session takes a lease until it is dropped.
pub(super) struct Draining<'a, S>(&'a Instance<S>);

impl<S> Drop for Draining<'_, S> {
    fn drop(&mut self) {
        let done = self.0.seen.lock().draining.take();
        if let Some(done) = done {
            done.cancel();
        }
    }
}

impl Seen {
    fn stop_following(&mut self, cause: CtxError) {
        if let Some(following) = self.following.take() {
            following.cancel_cause(cause);
        }
    }

    fn advance(&mut self, cause: CtxError, applied: Spec) -> u64 {
        self.stop_following(cause);
        self.generation += 1;
        self.connected = true;
        self.applied = applied;
        self.failed = None;
        self.generation
    }
}

impl<S> Instance<S> {
    pub(super) fn new(profile: &str, terminal: TerminalID, state: S) -> Instance<S> {
        Instance {
            profile: profile.into(),
            terminal,
            state,
            ensuring: tokio::sync::Mutex::default(),
            seen: Mutex::default(),
        }
    }

    /// Begins a generation that nothing follows, and gives its number.
    pub fn connect(&self, cause: CtxError, applied: Spec) -> u64 {
        self.seen.lock().advance(cause, applied)
    }

    /// Begins a generation, with a context that ends with it, and ends the one before for that cause.
    pub fn advance(&self, parent: &CancelCtx, cause: CtxError, applied: Spec) -> (u64, CancelCtx) {
        let mut seen = self.seen.lock();
        let generation = seen.advance(cause, applied);
        let (ctx, following) = parent.with_cancel();
        seen.following = Some(following);
        (generation, ctx)
    }

    pub fn cancel_generation(&self, cause: CtxError) {
        self.seen.lock().stop_following(cause);
    }

    /// The server is gone.
    pub fn clear(&self, cause: CtxError) {
        let mut seen = self.seen.lock();
        seen.connected = false;
        seen.applied = Spec::default();
        seen.stop_following(cause);
    }

    pub fn generation(&self) -> u64 {
        self.seen.lock().generation
    }

    pub fn is_generation(&self, generation: u64) -> bool {
        self.generation() == generation
    }

    pub fn connected(&self) -> bool {
        self.seen.lock().connected
    }

    pub fn applied(&self) -> Spec {
        self.seen.lock().applied.clone()
    }

    pub fn set_applied(&self, applied: Spec) {
        self.seen.lock().applied = applied;
    }

    pub fn update_applied(&self, update: impl FnOnce(&mut Spec)) {
        update(&mut self.seen.lock().applied);
    }

    /// Counts a lease, once no drain is under way.
    pub(super) async fn begin_lease(&self) {
        loop {
            let drained = {
                let mut seen = self.seen.lock();
                match &seen.draining {
                    Some(draining) => draining.clone(),
                    None => {
                        seen.leases += 1;
                        return;
                    }
                }
            };
            drained.cancelled().await;
        }
    }

    /// Says whether it was the last lease.
    pub(super) fn end_lease(&self) -> bool {
        let mut seen = self.seen.lock();
        seen.leases -= 1;
        seen.leases == 0
    }

    pub fn has_leases(&self) -> bool {
        self.seen.lock().leases > 0
    }

    pub(super) fn look(&self) -> Observed {
        self.seen.lock().observed()
    }

    pub(super) fn begin_swap_drain(
        &self,
        now: bool,
        applied: &Spec,
        restart: &RestartState,
    ) -> Drain<'_, S> {
        let mut seen = self.seen.lock();
        if !seen.connected {
            return Drain::Disconnected;
        }
        if !now && seen.leases > 0 {
            return Drain::Leased;
        }
        if seen.applied != *applied || seen.restart != *restart {
            return Drain::Changed;
        }
        seen.draining = Some(CancellationToken::new());
        Drain::Acquired(Draining(self))
    }

    /// None while a session holds a lease or another drain is under way.
    pub(super) fn begin_idle_drain(&self) -> Option<Draining<'_, S>> {
        let mut seen = self.seen.lock();
        if seen.leases > 0 || seen.draining.is_some() {
            return None;
        }
        seen.draining = Some(CancellationToken::new());
        Some(Draining(self))
    }

    /// Marks a swap as under way, unless the server is no longer as it was observed or cannot be replaced now.
    pub(super) fn claim_swap(&self, observed: &Observed) -> Claim {
        let mut seen = self.seen.lock();
        let now = seen.observed();
        if !now.replaceable() {
            return Claim::NotNow;
        }
        if now.applied != observed.applied || now.restart != observed.restart {
            return Claim::Changed;
        }
        seen.restart.swapping = true;
        Claim::Claimed
    }

    /// Asks for a restart. None when no server is connected.
    pub(super) fn ask_restart(&self, now: bool) -> Option<Asked> {
        let mut seen = self.seen.lock();
        if !seen.connected {
            return None;
        }
        seen.restart.requested = true;
        seen.restart.refusal.clear();
        seen.restart.refused_on.clear();
        if !now {
            return Some(Asked::WhenQuiet);
        }
        if seen.restart.swapping {
            seen.force_now = true;
            return Some(Asked::AfterThisSwap);
        }
        seen.restart.swapping = true;
        Some(Asked::Now)
    }

    pub(super) fn abandon_swap(&self) {
        let mut seen = self.seen.lock();
        seen.restart.swapping = false;
        seen.force_now = false;
    }

    /// Leaves a restart that was asked for since to the next swap.
    pub(super) fn unmark_swap(&self) {
        self.seen.lock().restart.swapping = false;
    }

    pub(super) fn end_swap(&self, deferred: bool) -> Next {
        let mut seen = self.seen.lock();
        let force = std::mem::take(&mut seen.force_now) && seen.connected;
        seen.restart.force_at = None;
        seen.restart.swapping = force;
        if force {
            Next::Force
        } else if deferred && seen.leases == 0 && seen.connected {
            Next::Recheck
        } else {
            Next::Nothing
        }
    }

    /// How long ago the server failed to start and why, while that is less than `limit` ago.
    pub(super) fn cooled_down(&self, limit: Duration, now: Duration) -> Option<(Duration, String)> {
        let seen = self.seen.lock();
        let (at, failure) = seen.failed.as_ref()?;
        let elapsed = now.saturating_sub(*at);
        (elapsed < limit).then(|| (elapsed, failure.clone()))
    }

    pub(super) fn fail_start(&self, now: Duration, failure: &str) {
        self.seen.lock().failed = Some((now, failure.into()));
    }

    /// Fires when the server that runs now exits.
    pub fn exit_signal(&self) -> CancellationToken {
        let mut seen = self.seen.lock();
        seen.exited.get_or_insert_default().clone()
    }

    pub fn mark_exited(&self) {
        let exited = self.seen.lock().exited.take();
        if let Some(exited) = exited {
            exited.cancel();
        }
    }

    pub fn restart(&self) -> RestartState {
        self.seen.lock().restart.clone()
    }

    /// What runs and how its restart stands, at one moment.
    pub fn observed(&self) -> (Spec, RestartState) {
        let observed = self.look();
        (observed.applied, observed.restart)
    }

    pub fn set_force_at(&self, at: SystemTime) {
        self.seen.lock().restart.force_at = Some(at);
    }

    pub fn clear_requested(&self) {
        self.seen.lock().restart.requested = false;
    }

    pub fn record_refusal(&self, refused_on: &str, refusal: &str) {
        let mut seen = self.seen.lock();
        seen.restart.refusal = last_line(refusal).into();
        seen.restart.refused_on = refused_on.into();
        seen.restart.requested = false;
    }

    /// Clears the refusal of what was asked for, or any refusal when that is empty.
    pub fn clear_refusal(&self, refused_on: &str) {
        let mut seen = self.seen.lock();
        if refused_on.is_empty() || seen.restart.refused_on == refused_on {
            seen.restart.refusal.clear();
            seen.restart.refused_on.clear();
        }
    }
}

impl Seen {
    fn observed(&self) -> Observed {
        Observed {
            connected: self.connected,
            leased: self.leases > 0,
            draining: self.draining.is_some(),
            applied: self.applied.clone(),
            restart: self.restart.clone(),
        }
    }
}

impl Observed {
    pub fn replaceable(&self) -> bool {
        self.connected && !self.leased && !self.draining && !self.restart.swapping
    }
}

pub(super) enum Claim {
    Claimed,
    NotNow,
    Changed,
}

pub(super) enum Asked {
    Now,
    AfterThisSwap,
    WhenQuiet,
}

pub(super) enum Next {
    /// Another restart was asked for that does not wait. It is marked as under way.
    Force,
    /// What the swap waited for may have ended while it was given up.
    Recheck,
    Nothing,
}
