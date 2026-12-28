//! Which phase each session is in, and who starts or ends it.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use attn_rt::{CancelCtx, CancelGuard, KeyedGuard, KeyedLocks, pausepoint};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::pausepoints;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionPhase {
    #[default]
    Closed,
    Launching,
    Live,
    Hidden,
    Recoverable,
    Closing,
}

use SessionPhase::*;

impl std::fmt::Display for SessionPhase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Closed => "closed",
            Launching => "launching",
            Live => "live",
            Hidden => "hidden",
            Recoverable => "recoverable",
            Closing => "closing",
        })
    }
}

impl SessionPhase {
    fn can_become(self, to: SessionPhase) -> bool {
        let reached: &[SessionPhase] = match self {
            Closed => &[Launching, Live, Closing],
            Launching => &[Live, Recoverable, Closing, Closed],
            Live => &[Hidden, Recoverable, Closing, Closed],
            Hidden => &[Live, Recoverable, Closing, Closed],
            Recoverable => &[Launching, Live, Hidden, Closing, Closed],
            Closing => &[Closed],
        };
        reached.contains(&to)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IllegalSessionTransition {
    session: String,
    from: SessionPhase,
    to: SessionPhase,
}

impl std::fmt::Display for IllegalSessionTransition {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let IllegalSessionTransition { session, from, to } = self;
        write!(f, "session {session} cannot transition from {from} to {to}")
    }
}

#[derive(Default)]
struct Entry {
    phase: SessionPhase,
    phase_known: bool,
    launch: Option<Launch>,
    closes: UnderWay,
    tearing_down: Option<CancellationToken>,
    releases: UnderWay,
}

/// How many of one kind of work the session has under way, and the token that says when the last has ended.
#[derive(Default)]
struct UnderWay {
    count: usize,
    settled: CancellationToken,
}

impl UnderWay {
    /// The token to cancel when the last has ended.
    fn end_one(&mut self) -> Option<CancellationToken> {
        self.count -= 1;
        (self.count == 0).then(|| std::mem::take(&mut self.settled))
    }

    fn settling(&self) -> Option<CancellationToken> {
        (self.count > 0).then(|| self.settled.clone())
    }
}

struct Launch {
    run: u64,
    cancel: Option<CancelGuard>,
    done: CancellationToken,
    closing: bool,
    attached: bool,
}

impl Entry {
    fn idle(&self) -> bool {
        self.launch.is_none()
            && self.closes.count == 0
            && self.tearing_down.is_none()
            && self.releases.count == 0
            && self.phase == Closed
    }

    fn closing(&self) -> bool {
        self.closes.count > 0 || self.tearing_down.is_some()
    }

    fn launches(&self) -> bool {
        self.launch.as_ref().is_some_and(|launch| !launch.attached)
    }
}

#[derive(Default)]
struct Entries {
    by_id: HashMap<String, Entry>,
    runs: u64,
}

impl Entries {
    /// Changes what is known of the session, and forgets it once nothing is.
    fn change<T>(&mut self, id: &str, change: impl FnOnce(&mut Entry) -> T) -> T {
        let entry = self.by_id.entry(id.to_string()).or_default();
        let changed = change(entry);
        if entry.idle() {
            self.by_id.remove(id);
        }
        changed
    }
}

fn illegal(id: &str, from: SessionPhase, to: SessionPhase) -> IllegalSessionTransition {
    IllegalSessionTransition {
        session: id.into(),
        from,
        to,
    }
}

fn transition(
    id: &str,
    entry: &mut Entry,
    to: SessionPhase,
) -> Result<(), IllegalSessionTransition> {
    if !entry.phase.can_become(to) {
        return Err(illegal(id, entry.phase, to));
    }
    (entry.phase, entry.phase_known) = (to, true);
    Ok(())
}

#[derive(Default)]
pub struct SessionLifecycles {
    gates: KeyedLocks<String>,
    entries: Arc<Mutex<Entries>>,
}

/// Held by whoever changes a session's launch, terminals or end. Dropping it lets the next one in.
pub struct SessionLease {
    _gate: KeyedGuard<String>,
    _close: Option<CloseUnderWay>,
}

impl SessionLease {
    /// The lease of a caller that closes the session.
    pub fn closing(self, close: CloseUnderWay) -> SessionLease {
        SessionLease {
            _close: Some(close),
            ..self
        }
    }
}

/// One run of a launch. Dropping it ends it.
pub struct LaunchRun {
    entries: Arc<Mutex<Entries>>,
    id: String,
    run: u64,
    done: CancellationToken,
    pub ctx: CancelCtx,
}

impl LaunchRun {
    pub fn end(&self) {
        let ended = self.entries.lock().change(&self.id, |entry| {
            entry.launch.take_if(|launch| launch.run == self.run)
        });
        drop(ended);
        self.done.cancel();
    }
}

impl Drop for LaunchRun {
    fn drop(&mut self) {
        self.end();
    }
}

/// The end of a session that this caller brings about. Dropping it says that the session has ended.
pub struct Teardown {
    entries: Arc<Mutex<Entries>>,
    id: String,
    done: CancellationToken,
}

impl Teardown {
    pub fn done(&self) -> CancellationToken {
        self.done.clone()
    }
}

impl Drop for Teardown {
    fn drop(&mut self) {
        self.entries.lock().change(&self.id, |entry| {
            entry.tearing_down = None;
            (entry.phase, entry.phase_known) = (Closed, false);
        });
        self.done.cancel();
    }
}

pub enum BeginClosing {
    Begun(Teardown),
    /// Somebody else ends it. The token says when they have.
    Already(CancellationToken),
}

/// Held while the conversation of a closed session is given back to its harness.
pub struct Releasing {
    entries: Arc<Mutex<Entries>>,
    id: String,
}

impl Drop for Releasing {
    fn drop(&mut self) {
        let settled = self
            .entries
            .lock()
            .change(&self.id, |entry| entry.releases.end_one());
        if let Some(settled) = settled {
            settled.cancel();
        }
    }
}

/// Held by a close from before it has the session until its record is closed. No launch begins meanwhile.
pub struct CloseUnderWay {
    entries: Arc<Mutex<Entries>>,
    id: String,
}

impl Drop for CloseUnderWay {
    fn drop(&mut self) {
        let settled = self
            .entries
            .lock()
            .change(&self.id, |entry| entry.closes.end_one());
        if let Some(settled) = settled {
            settled.cancel();
        }
    }
}

impl SessionLifecycles {
    pub fn phase_of(&self, id: &str) -> (SessionPhase, bool) {
        let entries = self.entries.lock();
        let entry = entries.by_id.get(id);
        entry.map_or((Closed, false), |entry| (entry.phase, entry.phase_known))
    }

    pub fn seed_phase(&self, id: &str, phase: SessionPhase) {
        if phase == Closed {
            return;
        }
        self.entries.lock().change(id, |entry| {
            if !entry.phase_known {
                (entry.phase, entry.phase_known) = (phase, true);
            }
        });
    }

    /// Takes over the phase that the session's runtime shows, unless something under way decides it.
    pub fn observe_runtime_phase(&self, id: &str, observed: SessionPhase) -> SessionPhase {
        self.entries.lock().change(id, |entry| {
            if entry.tearing_down.is_some() || entry.phase == Closing {
                return Closing;
            }
            if entry.phase == Launching || entry.launches() {
                return Launching;
            }
            if observed == Closed {
                (entry.phase, entry.phase_known) = (Closed, false);
                return Closed;
            }
            if !entry.phase_known || entry.phase.can_become(observed) {
                (entry.phase, entry.phase_known) = (observed, true);
            }
            entry.phase
        })
    }

    pub fn sync_monitor_liveness(&self, id: &str, recoverable: bool, hidden: bool) {
        let mut entries = self.entries.lock();
        let Some(entry) = entries.by_id.get_mut(id) else {
            return;
        };
        if !entry.phase_known
            || entry.tearing_down.is_some()
            || entry.phase == Launching
            || entry.launches()
        {
            return;
        }
        match entry.phase {
            Live | Hidden if recoverable => entry.phase = Recoverable,
            Recoverable if !recoverable => entry.phase = if hidden { Hidden } else { Live },
            _ => {}
        }
    }

    pub fn mark(&self, id: &str, to: SessionPhase) -> Result<(), IllegalSessionTransition> {
        self.entries.lock().change(id, |entry| {
            if entry.tearing_down.is_some() || (entry.phase == Closing && to != Closed) {
                return Err(illegal(id, Closing, to));
            }
            if to == Closed {
                (entry.phase, entry.phase_known) = (Closed, false);
                return Ok(());
            }
            if entry.phase_known && entry.phase == to {
                return Ok(());
            }
            transition(id, entry, to)
        })
    }

    pub async fn lock(&self, id: &str) -> SessionLease {
        SessionLease {
            _gate: self.gates.lock(id.to_string()).await,
            _close: None,
        }
    }

    /// Each session once, in the order of the ids, so that two callers never wait for each other.
    pub async fn lock_many<'a>(&self, ids: impl IntoIterator<Item = &'a str>) -> Vec<SessionLease> {
        let ids: BTreeSet<&str> = ids.into_iter().filter(|id| !id.is_empty()).collect();
        let mut leases = Vec::with_capacity(ids.len());
        for id in ids {
            leases.push(self.lock(id).await);
        }
        leases
    }

    fn run(
        &self,
        entries: &mut Entries,
        parent: &CancelCtx,
        id: &str,
        attached: bool,
    ) -> LaunchRun {
        let (ctx, cancel) = parent.with_cancel();
        let done = CancellationToken::new();
        entries.runs += 1;
        let run = entries.runs;
        let launch = Launch {
            run,
            cancel: Some(cancel),
            done: done.clone(),
            closing: false,
            attached,
        };
        entries.change(id, |entry| entry.launch = Some(launch));
        LaunchRun {
            entries: self.entries.clone(),
            id: id.into(),
            run,
            done,
            ctx,
        }
    }

    pub fn begin_launch(
        &self,
        parent: &CancelCtx,
        id: &str,
    ) -> Result<LaunchRun, IllegalSessionTransition> {
        let mut entries = self.entries.lock();
        entries.change(id, |entry| {
            if entry.closing() {
                return Err(illegal(id, Closing, Launching));
            }
            if entry.launch.is_some() {
                return Err(illegal(id, entry.phase, Launching));
            }
            transition(id, entry, Launching)
        })?;
        Ok(self.run(&mut entries, parent, id, false))
    }

    /// Takes up a launch that is stored and that nobody runs.
    pub fn try_resume_launch(&self, parent: &CancelCtx, id: &str) -> Option<LaunchRun> {
        let mut entries = self.entries.lock();
        let entry = entries.by_id.get(id)?;
        if entry.launch.is_some() || entry.closing() || entry.phase != Launching {
            return None;
        }
        Some(self.run(&mut entries, parent, id, false))
    }

    /// A launch into a session that runs already, which stays as it is meanwhile.
    pub fn begin_attached_run(&self, parent: &CancelCtx, id: &str) -> Result<LaunchRun, String> {
        let mut entries = self.entries.lock();
        entries.change(id, |entry| {
            if entry.closing() {
                return Err(format!("session {id} is closing"));
            }
            if entry.launch.is_some() || !matches!(entry.phase, Live | Hidden) {
                return Err(format!("session {id} is {}", entry.phase));
            }
            Ok(())
        })?;
        Ok(self.run(&mut entries, parent, id, true))
    }

    pub fn launch_active(&self, id: &str) -> bool {
        let entries = self.entries.lock();
        let entry = entries.by_id.get(id);
        entry.is_some_and(|entry| entry.launch.is_some())
    }

    pub fn launch_closing(&self, id: &str) -> bool {
        let entries = self.entries.lock();
        let launch = entries
            .by_id
            .get(id)
            .and_then(|entry| entry.launch.as_ref());
        launch.is_some_and(|launch| launch.closing)
    }

    pub async fn cancel_and_wait_launch(&self, id: &str) {
        let running = {
            let mut entries = self.entries.lock();
            let launch = entries
                .by_id
                .get_mut(id)
                .and_then(|entry| entry.launch.as_mut());
            launch.map(|launch| {
                launch.closing = true;
                (launch.cancel.take(), launch.done.clone())
            })
        };
        let Some((cancel, done)) = running else {
            return;
        };
        drop(cancel);
        pausepoint::at(pausepoints::LAUNCH_CLOSE_WAITING).await;
        done.cancelled().await;
    }

    /// The lease of a session that neither starts nor ends.
    pub async fn acquire_teardown_lock(&self, id: &str) -> Result<SessionLease, String> {
        let lease = self.lock(id).await;
        let entries = self.entries.lock();
        if let Some(entry) = entries.by_id.get(id) {
            if entry.tearing_down.is_some() || entry.phase == Closing {
                return Err("session is closing".into());
            }
            if entry.launches() || entry.phase == Launching {
                return Err("session is launching".into());
            }
        }
        drop(entries);
        Ok(lease.closing(self.announce_close(id)))
    }

    pub fn announce_close(&self, id: &str) -> CloseUnderWay {
        self.entries
            .lock()
            .change(id, |entry| entry.closes.count += 1);
        CloseUnderWay {
            entries: self.entries.clone(),
            id: id.into(),
        }
    }

    /// Says when the record of a session that is closing is closed, or stays open. None when no close is under way.
    pub fn close_under_way(&self, id: &str) -> Option<CancellationToken> {
        let entries = self.entries.lock();
        entries.by_id.get(id)?.closes.settling()
    }

    /// The caller holds the session's lease.
    pub fn begin_closing(&self, id: &str) -> Result<BeginClosing, IllegalSessionTransition> {
        let done = CancellationToken::new();
        let mut entries = self.entries.lock();
        let cancelled = entries.change(id, |entry| {
            if let Some(done) = &entry.tearing_down {
                return Ok(Err(done.clone()));
            }
            transition(id, entry, Closing)?;
            entry.tearing_down = Some(done.clone());
            Ok(Ok(entry.launch.as_mut().and_then(|launch| {
                launch.closing = true;
                launch.cancel.take()
            })))
        })?;
        drop(entries);
        match cancelled {
            Err(done) => Ok(BeginClosing::Already(done)),
            Ok(cancel) => {
                drop(cancel);
                Ok(BeginClosing::Begun(Teardown {
                    entries: self.entries.clone(),
                    id: id.into(),
                    done,
                }))
            }
        }
    }

    pub fn teardown_in_flight(&self, id: &str) -> bool {
        self.teardown(id).is_some()
    }

    fn teardown(&self, id: &str) -> Option<CancellationToken> {
        self.entries.lock().by_id.get(id)?.tearing_down.clone()
    }

    pub fn tearing_down_set(&self) -> HashSet<String> {
        self.ids_where(|entry| entry.tearing_down.is_some())
    }

    pub fn launching_set(&self) -> HashSet<String> {
        self.ids_where(|entry| entry.phase == Launching)
    }

    fn ids_where(&self, holds: impl Fn(&Entry) -> bool) -> HashSet<String> {
        let entries = self.entries.lock();
        let held = entries.by_id.iter().filter(|(_, entry)| holds(entry));
        held.map(|(id, _)| id.clone()).collect()
    }

    pub async fn wait_for_teardown(&self, id: &str) {
        let done = self.teardown(id);
        if let Some(done) = done {
            done.cancelled().await;
        }
    }

    pub fn begin_release(&self, id: &str) -> Releasing {
        self.entries
            .lock()
            .change(id, |entry| entry.releases.count += 1);
        Releasing {
            entries: self.entries.clone(),
            id: id.into(),
        }
    }

    /// Says when the conversation of a closed session is given back. None when that is not under way.
    pub fn release_under_way(&self, id: &str) -> Option<CancellationToken> {
        let entries = self.entries.lock();
        entries.by_id.get(id)?.releases.settling()
    }
}

#[cfg(test)]
mod tests {
    use attn_rt::CancelCtx;

    use super::{BeginClosing, Closed, Launching, Live, SessionLifecycles};

    #[tokio::test]
    async fn a_close_ends_the_launch_and_keeps_others_out() {
        let lifecycles = SessionLifecycles::default();
        let life = CancelCtx::background();
        let run = lifecycles.begin_launch(&life, "s").unwrap();
        let closing = lifecycles.announce_close("s");
        let launch = async {
            run.ctx.done().await;
            assert!(lifecycles.launch_closing("s"));
            drop(run);
        };
        tokio::join!(lifecycles.cancel_and_wait_launch("s"), launch);
        assert!(!lifecycles.launch_active("s"));
        let refused = lifecycles.begin_launch(&life, "s").err().unwrap();
        assert_eq!(
            refused.to_string(),
            "session s cannot transition from closing to launching"
        );
        lifecycles.mark("s", Closed).unwrap();
        drop(closing);
        assert!(lifecycles.begin_launch(&life, "s").is_ok());
        assert_eq!(lifecycles.phase_of("s"), (Launching, true));
    }

    #[tokio::test]
    async fn the_second_to_end_a_session_waits_for_the_first() {
        let lifecycles = SessionLifecycles::default();
        lifecycles.seed_phase("s", Live);
        let Ok(BeginClosing::Begun(teardown)) = lifecycles.begin_closing("s") else {
            panic!("the first does not end it");
        };
        let Ok(BeginClosing::Already(ended)) = lifecycles.begin_closing("s") else {
            panic!("the second ends it too");
        };
        assert!(lifecycles.mark("s", Live).is_err());
        assert!(!ended.is_cancelled());
        drop(teardown);
        assert!(ended.is_cancelled());
        assert_eq!(lifecycles.phase_of("s"), (Closed, false));
    }
}
