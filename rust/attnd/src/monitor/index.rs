use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use attn_harness::harness::Kind;
use attn_protocol::SessionID;
use attn_rt::bus::{Event, HoldToken};
use attn_rt::clock::FuncTimer;
use attn_session_monitor::{Monitor, Registry, View};
use parking_lot::{Mutex, RwLock};
use tokio::sync::watch;

use crate::daemon::Daemon;
use crate::garden::ViewLiveness;
use crate::machines::bridge_session::BridgeSession;

/// A session's monitor, or the views of one on another machine, and what the home applied and saved of them.
pub(crate) struct Binding {
    pub copied: bool,
    pub monitor: Option<Arc<Monitor>>,
    /// Go's commitGate, with what it orders.
    pub committed: tokio::sync::Mutex<Committed>,
}

pub(crate) struct Committed {
    pub applied: View,
    pub saved: View,
}

/// What Go keeps of a binding under the index's lock.
pub(crate) struct Bound {
    pub binding: Arc<Binding>,
    pub catch_up: Option<(u64, FuncTimer)>,
    pub retry_delay: Duration,
    replaced: Vec<String>,
}

impl Bound {
    pub fn new(monitor: Option<Arc<Monitor>>, initial: View, copied: bool) -> Bound {
        Bound {
            binding: Arc::new(Binding {
                copied,
                monitor,
                committed: tokio::sync::Mutex::new(Committed {
                    applied: initial.clone(),
                    saved: initial,
                }),
            }),
            catch_up: None,
            retry_delay: Duration::ZERO,
            replaced: Vec::new(),
        }
    }

    pub fn stop_catch_up(&mut self) {
        self.catch_up = None;
        self.retry_delay = Duration::ZERO;
    }
}

struct CommittedFacts {
    epoch: String,
    revision: u64,
    names: Vec<String>,
    hold: Option<HoldToken>,
}

/// The facts that were saved with a view, by the time the view is applied.
#[derive(Default)]
pub(crate) struct Taken {
    pub names: Vec<String>,
    pub holds: Vec<HoldToken>,
}

/// Go's monitorIndex. None of its parking_lot locks is held while a monitor's is asked for.
pub(crate) struct Index {
    /// Go's policyMu. Held while a monitor starts, so that it gets the policy of the settings as they are.
    pub policy: tokio::sync::Mutex<()>,
    /// Held to read while a view from another machine is applied, and to write when its connection is given up.
    pub outpost_apply: tokio::sync::RwLock<()>,
    pub registry: OnceLock<Arc<Registry>>,
    pub views_changed: watch::Sender<()>,
    sessions: Mutex<HashMap<SessionID, Bound>>,
    committed_facts: Mutex<HashMap<SessionID, Vec<CommittedFacts>>>,
    snapshots: RwLock<HashMap<SessionID, View>>,
    /// What a monitor's host answers from under the monitor's lock, where Go reads the store.
    kinds: Mutex<HashMap<SessionID, Kind>>,
    timers: AtomicU64,
}

impl Default for Index {
    fn default() -> Index {
        Index {
            policy: tokio::sync::Mutex::default(),
            outpost_apply: tokio::sync::RwLock::default(),
            registry: OnceLock::new(),
            views_changed: watch::Sender::new(()),
            sessions: Mutex::default(),
            committed_facts: Mutex::default(),
            snapshots: RwLock::default(),
            kinds: Mutex::default(),
            timers: AtomicU64::new(0),
        }
    }
}

/// Names a run that is being replaced, until it is dropped.
pub(crate) struct ReplacingRun<'a> {
    index: &'a Index,
    session: SessionID,
    binding: Arc<Binding>,
    run: String,
}

impl ReplacingRun<'_> {
    /// The run has ended, so nothing it still says counts.
    pub fn replaced(mut self) {
        self.run.clear();
    }
}

impl Drop for ReplacingRun<'_> {
    fn drop(&mut self) {
        self.index
            .with_bound(&self.session, &self.binding, |bound| {
                bound.replaced.retain(|held| *held != self.run);
            });
    }
}

impl Index {
    pub fn bind(&self, id: &str, monitor: Option<Arc<Monitor>>, initial: View, copied: bool) {
        let bound = Bound::new(monitor, initial.clone(), copied);
        let _replaced = self.sessions.lock().insert(id.into(), bound);
        self.snapshots.write().insert(id.into(), initial);
    }

    /// Binds the views that another machine sends of a session, unless something bound it meanwhile.
    #[expect(dead_code, reason = "machines asks it for the views of an outpost")]
    pub fn bind_if_absent(&self, id: &str, stored: View) {
        let mut sessions = self.sessions.lock();
        if sessions.contains_key(id) {
            return;
        }
        sessions.insert(id.into(), Bound::new(None, stored.clone(), false));
        let mut snapshots = self.snapshots.write();
        snapshots.entry(id.into()).or_insert(stored);
    }

    /// Lets go of a session whose monitor went on as another one's.
    pub fn unbind_moved(&self, id: &str, monitor: &Arc<Monitor>) -> Vec<HoldToken> {
        let moved = {
            let mut sessions = self.sessions.lock();
            let bound = sessions.get(id);
            let bound = bound.and_then(|bound| bound.binding.monitor.as_ref());
            let same = bound.is_some_and(|bound| Arc::ptr_eq(bound, monitor));
            same.then(|| sessions.remove(id))
        };
        if moved.is_none() {
            return Vec::new();
        }
        self.snapshots.write().remove(id);
        self.kinds.lock().remove(id);
        self.take_every_hold(id)
    }

    pub fn unbind(&self, id: &str) -> (Option<Arc<Binding>>, Vec<HoldToken>) {
        let (bound, holds) = {
            let mut sessions = self.sessions.lock();
            (sessions.remove(id), self.take_every_hold(id))
        };
        self.snapshots.write().remove(id);
        self.kinds.lock().remove(id);
        (bound.map(|bound| bound.binding), holds)
    }

    pub fn next_timer(&self) -> u64 {
        self.timers.fetch_add(1, Ordering::Relaxed)
    }

    pub fn live_views(&self) -> HashMap<String, ViewLiveness> {
        let bound: Vec<_> = {
            let sessions = self.sessions.lock();
            let bound = sessions.iter();
            let bound = bound.map(|(id, bound)| (id.to_string(), bound.binding.monitor.clone()));
            bound.collect()
        };
        let views = bound.into_iter().filter_map(|(id, monitor)| {
            let (view, live) = monitor?.live_view(&id);
            let state = view.state.state;
            Some((id, ViewLiveness { live, state }))
        });
        views.collect()
    }

    #[expect(dead_code, reason = "machines asks it for the views of an outpost")]
    pub fn has(&self, id: &str) -> bool {
        self.sessions.lock().contains_key(id)
    }

    pub fn binding(&self, id: &str) -> Option<Arc<Binding>> {
        let sessions = self.sessions.lock();
        sessions.get(id).map(|bound| bound.binding.clone())
    }

    /// Changes what the index keeps of the binding, if the session still has it.
    pub fn with_bound<T>(
        &self,
        id: &str,
        binding: &Arc<Binding>,
        change: impl FnOnce(&mut Bound) -> T,
    ) -> Option<T> {
        let mut sessions = self.sessions.lock();
        let bound = sessions.get_mut(id);
        let bound = bound.filter(|bound| Arc::ptr_eq(&bound.binding, binding));
        bound.map(change)
    }

    /// Go's replacingRun.
    pub fn replacing_run(&self, id: &str, run: &str) -> Option<ReplacingRun<'_>> {
        if run.is_empty() {
            return None;
        }
        let binding = {
            let mut sessions = self.sessions.lock();
            let bound = sessions.get_mut(id)?;
            bound.replaced.push(run.into());
            bound.binding.clone()
        };
        Some(ReplacingRun {
            index: self,
            session: id.into(),
            binding,
            run: run.into(),
        })
    }

    pub fn run_replaced(&self, id: &str, run: &str) -> bool {
        let sessions = self.sessions.lock();
        let bound = sessions.get(id);
        bound.is_some_and(|bound| bound.replaced.iter().any(|held| held == run))
    }

    pub fn copied(&self, id: &str) -> bool {
        self.binding(id).is_some_and(|binding| binding.copied)
    }

    pub fn monitor(&self, id: &str) -> Option<Arc<Monitor>> {
        self.binding(id)?.monitor.clone()
    }

    pub fn each(&self) -> Vec<(SessionID, Arc<Monitor>)> {
        let sessions = self.sessions.lock();
        let monitors = sessions
            .iter()
            .filter_map(|(id, bound)| Some((id.clone(), bound.binding.monitor.clone()?)));
        monitors.collect()
    }

    pub fn snapshot(&self, id: &str) -> Option<View> {
        self.snapshots.read().get(id).cloned()
    }

    pub fn commit_snapshot(&self, id: &str, view: &View) {
        let mut snapshots = self.snapshots.write();
        let Some(current) = snapshots.get_mut(id) else {
            return;
        };
        if current.epoch != view.epoch || view.revision >= current.revision {
            *current = view.clone();
        }
    }

    pub fn note_kind(&self, id: &str, kind: &str) {
        let kind = Kind::read(kind).unwrap_or(Kind::Terminal);
        self.kinds.lock().insert(id.into(), kind);
    }

    pub fn kind(&self, id: &str) -> Kind {
        let kinds = self.kinds.lock();
        kinds.get(id).copied().unwrap_or(Kind::Terminal)
    }

    pub fn note_committed_facts(
        &self,
        id: &str,
        (epoch, revision): (&str, u64),
        names: Vec<String>,
        hold: Option<HoldToken>,
    ) {
        if names.is_empty() && hold.is_none() {
            return;
        }
        let mut facts = self.committed_facts.lock();
        facts.entry(id.into()).or_default().push(CommittedFacts {
            epoch: epoch.into(),
            revision,
            names,
            hold,
        });
    }

    /// Takes the facts of the views up to the revision, and of every earlier epoch.
    pub fn take_committed_facts(&self, id: &str, epoch: &str, revision: u64) -> Taken {
        let mut taken = Taken::default();
        let mut facts = self.committed_facts.lock();
        let Some(entries) = facts.get_mut(id) else {
            return taken;
        };
        for entry in entries.extract_if(.., |entry| {
            entry.epoch != epoch || entry.revision <= revision
        }) {
            taken.names.extend(entry.names);
            taken.holds.extend(entry.hold);
        }
        if entries.is_empty() {
            facts.remove(id);
        }
        taken
    }

    fn take_every_hold(&self, id: &str) -> Vec<HoldToken> {
        let entries = self.committed_facts.lock().remove(id);
        let entries = entries.into_iter().flatten();
        entries.filter_map(|entry| entry.hold).collect()
    }

    /// The names stay for the view that is still to be applied.
    pub fn release_holds(&self, id: &str) -> Vec<HoldToken> {
        self.release_holds_where(id, |_| true)
    }

    pub fn release_holds_up_to(&self, id: &str, epoch: &str, revision: u64) -> Vec<HoldToken> {
        self.release_holds_where(id, |entry| {
            entry.epoch == epoch && entry.revision <= revision
        })
    }

    fn release_holds_where(
        &self,
        id: &str,
        which: impl Fn(&CommittedFacts) -> bool,
    ) -> Vec<HoldToken> {
        let mut facts = self.committed_facts.lock();
        let entries = facts.get_mut(id).into_iter().flatten();
        let released = entries.filter(|entry| which(entry));
        released.filter_map(|entry| entry.hold.take()).collect()
    }
}

/// Whose view is applied.
pub(crate) struct Applying<'a> {
    pub session: SessionID,
    pub monitor: Option<Arc<Monitor>>,
    /// The connection that the view came over.
    pub bridge: Option<&'a BridgeSession>,
    /// The view is not saved yet.
    pub save: bool,
}

impl Applying<'_> {
    /// The session's binding, when it is still the applied monitor's.
    pub fn binding(&self, index: &Index) -> Option<Arc<Binding>> {
        let binding = index.binding(&self.session)?;
        let same = match (&binding.monitor, &self.monitor) {
            (Some(bound), Some(applied)) => Arc::ptr_eq(bound, applied),
            (None, None) => true,
            _ => false,
        };
        same.then_some(binding)
    }
}

impl Daemon {
    pub(crate) fn session_monitor(&self, session: &str) -> Option<Arc<Monitor>> {
        self.monitors.index.monitor(session)
    }

    pub(super) fn release_monitor_holds(&self, holds: Vec<HoldToken>) -> bool {
        let released = holds.into_iter().map(|token| self.bus.release(token));
        released.fold(false, |any, released| any | released)
    }

    pub(super) async fn release_and_announce(&self, holds: Vec<HoldToken>) {
        if self.release_monitor_holds(holds) {
            self.announce_committed().await;
        }
    }
}

pub(super) fn names(facts: &[Event]) -> Vec<String> {
    facts.iter().map(|fact| fact.name.clone()).collect()
}
