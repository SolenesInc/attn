#![expect(
    dead_code,
    reason = "reload, turns and the end of an agent, which use the rest, are not converted"
)]

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_protocol::Session;
use attn_rt::{CancelCtx, CancelGuard, KeyedGuard, KeyedLocks, pausepoint};
use attn_session_monitor::{Cause, Change};
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

use crate::daemon::{Daemon, Features, Step};
use crate::pausepoints;

pub fn register(f: &mut Features) {
    f.step(Step::SeedSessionLifecycles, |d, _| async move {
        d.seed_session_lifecycles().await;
        Ok(())
    });
}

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
    close_waiting: usize,
    tearing_down: Option<CancellationToken>,
    releasing: usize,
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
            && self.close_waiting == 0
            && self.tearing_down.is_none()
            && self.releasing == 0
            && self.phase == Closed
    }

    fn closing(&self) -> bool {
        self.close_waiting > 0 || self.tearing_down.is_some()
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
        self.entries
            .lock()
            .change(&self.id, |entry| entry.releasing -= 1);
    }
}

/// Held by a close until it has the session. No launch begins meanwhile.
pub struct CloseWaiting {
    entries: Arc<Mutex<Entries>>,
    id: String,
}

impl Drop for CloseWaiting {
    fn drop(&mut self) {
        self.entries
            .lock()
            .change(&self.id, |entry| entry.close_waiting -= 1);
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
        Ok(lease)
    }

    pub fn wait_to_close(&self, id: &str) -> CloseWaiting {
        self.entries
            .lock()
            .change(id, |entry| entry.close_waiting += 1);
        CloseWaiting {
            entries: self.entries.clone(),
            id: id.into(),
        }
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

    fn those(&self, are: impl Fn(&Entry) -> bool) -> HashSet<String> {
        let entries = self.entries.lock();
        let found = entries.by_id.iter().filter(|(_, entry)| are(entry));
        found.map(|(id, _)| id.clone()).collect()
    }

    pub fn tearing_down(&self) -> HashSet<String> {
        self.those(|entry| entry.tearing_down.is_some())
    }

    pub fn launching(&self) -> HashSet<String> {
        self.those(|entry| entry.phase == Launching)
    }

    pub fn begin_release(&self, id: &str) -> Releasing {
        self.entries.lock().change(id, |entry| entry.releasing += 1);
        Releasing {
            entries: self.entries.clone(),
            id: id.into(),
        }
    }

    pub fn release_in_flight(&self, id: &str) -> bool {
        let entries = self.entries.lock();
        let entry = entries.by_id.get(id);
        entry.is_some_and(|entry| entry.releasing > 0)
    }
}

impl Daemon {
    async fn seed_session_lifecycles(&self) {
        let launches = self.store.session_launches().await;
        for session in self.store.sessions("").await {
            let launching = launches.contains_key(&session.id);
            let phase = self.stored_phase(&session, launching).await;
            self.sessions.lifecycles().seed_phase(&session.id, phase);
        }
    }

    async fn stored_phase(&self, session: &Session, launching: bool) -> SessionPhase {
        if launching {
            Launching
        } else if session.state == "recoverable" {
            Recoverable
        } else if self.hidden(&session.id).await {
            Hidden
        } else {
            Live
        }
    }

    pub async fn has_stored_launch(&self, id: &str) -> bool {
        self.store.session_launch(id).await.is_some()
    }

    pub async fn ensure_lifecycle_seeded(&self, id: &str) {
        let (phase, known) = self.sessions.lifecycles().phase_of(id);
        if known || phase == Closing {
            return;
        }
        let Some(session) = self.store.session(id).await else {
            return;
        };
        let launching = self.has_stored_launch(id).await;
        let phase = self.stored_phase(&session, launching).await;
        self.sessions.lifecycles().seed_phase(id, phase);
    }

    pub fn mark_session_live(&self, id: &str) {
        self.mark_session(id, Live);
    }

    pub async fn mark_session_recoverable(&self, id: &str) {
        self.ensure_lifecycle_seeded(id).await;
        self.mark_session(id, Recoverable);
    }

    pub fn mark_session_closed(&self, id: &str) {
        self.mark_session(id, Closed);
    }

    fn mark_session(&self, id: &str, phase: SessionPhase) {
        if let Err(err) = self.sessions.lifecycles().mark(id, phase) {
            self.logf(&format!("session lifecycle: {err}"));
        }
    }

    pub async fn session_lifecycle_phase(&self, id: &str) -> SessionPhase {
        self.ensure_lifecycle_seeded(id).await;
        let (phase, _) = self.sessions.lifecycles().phase_of(id);
        if phase == Closing || self.store.session(id).await.is_some() {
            return phase;
        }
        if phase == Launching && self.sessions.lifecycles().launch_active(id) {
            return Launching;
        }
        self.mark_session_closed(id);
        Closed
    }

    pub async fn is_session_launching(&self, id: &str) -> bool {
        self.session_lifecycle_phase(id).await == Launching
    }

    /// Called once a launch's run has ended. A launch that is still stored can be tried again.
    pub async fn settle_launch_phase_after_run(&self, id: &str) {
        if self.sessions.lifecycles().phase_of(id) != (Launching, true)
            || self.has_stored_launch(id).await
        {
            return;
        }
        if self.store.session(id).await.is_none() {
            return self.mark_session_closed(id);
        }
        self.mark_session_recoverable(id).await;
        let marked = self.store.mark_session_recoverable(id, self.clock.wall());
        if let Err(err) = marked.await {
            self.logf(&format!("session lifecycle: mark recoverable {id}: {err}"));
        }
        if let Some(monitor) = self.session_monitor(id) {
            let lost = Change::new(STATE_RECOVERABLE, Cause::RuntimeLost);
            monitor.apply_state(lost).await;
            monitor.record_process_exit().await;
        }
    }

    pub async fn lock_session_lifecycle(&self, id: &str) -> SessionLease {
        self.sessions.lifecycles().lock(id).await
    }

    /// None when the session was one that had not started: then it is gone.
    pub async fn acquire_session_close_lock(self: &Arc<Self>, id: &str) -> Option<SessionLease> {
        let lifecycles = self.sessions.lifecycles();
        let _waiting = lifecycles.wait_to_close(id);
        loop {
            lifecycles.cancel_and_wait_launch(id).await;
            let lease = lifecycles.lock(id).await;
            if lifecycles.launch_active(id) {
                continue;
            }
            if self.is_session_launching(id).await && self.has_stored_launch(id).await {
                Box::pin(self.drop_launch_session(id)).await;
                return None;
            }
            return Some(lease);
        }
    }

    pub async fn lock_session_lifecycles<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> Vec<SessionLease> {
        self.sessions.lifecycles().lock_many(ids).await
    }

    pub async fn acquire_session_teardown_lock(&self, id: &str) -> Result<SessionLease, String> {
        self.ensure_lifecycle_seeded(id).await;
        self.sessions.lifecycles().acquire_teardown_lock(id).await
    }

    pub async fn sync_session_monitor_liveness(&self, id: &str, recoverable: bool) {
        self.ensure_lifecycle_seeded(id).await;
        let hidden = self.hidden(id).await;
        let lifecycles = self.sessions.lifecycles();
        lifecycles.sync_monitor_liveness(id, recoverable, hidden);
    }

    pub async fn mark_session_hidden(&self, id: &str) {
        self.ensure_lifecycle_seeded(id).await;
        self.mark_session(id, Hidden);
    }

    pub async fn wait_for_session_teardown(&self, id: &str) {
        self.sessions.lifecycles().wait_for_teardown(id).await;
    }

    pub fn begin_session_release(&self, id: &str) -> Releasing {
        self.sessions.lifecycles().begin_release(id)
    }

    pub fn session_release_in_flight(&self, id: &str) -> bool {
        self.sessions.lifecycles().release_in_flight(id)
    }

    pub fn session_teardown_in_flight(&self, id: &str) -> bool {
        self.sessions.lifecycles().teardown_in_flight(id)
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
        let waiting = lifecycles.wait_to_close("s");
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
        drop(waiting);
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
