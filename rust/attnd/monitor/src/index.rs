use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use attn_harness::harness::Kind;
use attn_rt::bus::{BusHold, Event};
use attn_session_monitor::{Monitor, View};

use crate::prelude::*;
use attnd_base::monitor::index::ReplacingRun;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::index::{Binding, Bound, CommittedFacts, Index};

#[methods]
impl Bound {
    pub fn stop_catch_up(&mut self) {
        self.catch_up = None;
        self.retry_delay = Duration::ZERO;
    }
}

/// The facts that were saved with a view, by the time the view is applied.
#[derive(Default)]
pub(crate) struct Taken {
    pub names: Vec<String>,
    pub holds: Vec<BusHold>,
}

#[methods]
impl Index {
    pub fn bind(&self, id: &str, monitor: Option<Arc<Monitor>>, initial: View, copied: bool) {
        let bound = Bound::new(monitor, initial.clone(), copied);
        let _replaced = self.sessions.lock().insert(id.into(), bound);
        self.snapshots.write().insert(id.into(), initial);
    }

    /// Lets go of a session whose monitor went on as another one's.
    pub fn unbind_moved(&self, id: &str, monitor: &Arc<Monitor>) -> Vec<BusHold> {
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

    pub fn unbind(&self, id: &str) -> (Option<Arc<Binding>>, Vec<BusHold>) {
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

    pub fn monitor(&self, id: &str) -> Option<Arc<Monitor>> {
        self.binding(id)?.monitor.clone()
    }

    pub fn snapshot(&self, id: &str) -> Option<View> {
        self.snapshots.read().get(id).cloned()
    }

    pub fn commit_snapshot(&self, id: &str, view: &View) {
        let mut snapshots = self.snapshots.write();
        let Some(current) = snapshots.get_mut(id) else {
            return;
        };
        let (cur, next) = (&current.record.core, &view.record.core);
        if cur.epoch != next.epoch || next.revision >= cur.revision {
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
        hold: Option<BusHold>,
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

    fn take_every_hold(&self, id: &str) -> Vec<BusHold> {
        let entries = self.committed_facts.lock().remove(id);
        let entries = entries.into_iter().flatten();
        entries.filter_map(|entry| entry.hold).collect()
    }

    /// The names stay for the view that is still to be applied.
    pub fn release_holds(&self, id: &str) -> Vec<BusHold> {
        self.release_holds_where(id, |_| true)
    }

    pub fn release_holds_up_to(&self, id: &str, epoch: &str, revision: u64) -> Vec<BusHold> {
        self.release_holds_where(id, |entry| {
            entry.epoch == epoch && entry.revision <= revision
        })
    }

    fn release_holds_where(
        &self,
        id: &str,
        which: impl Fn(&CommittedFacts) -> bool,
    ) -> Vec<BusHold> {
        let mut facts = self.committed_facts.lock();
        let entries = facts.get_mut(id).into_iter().flatten();
        let released = entries.filter(|entry| which(entry));
        released.filter_map(|entry| entry.hold.take()).collect()
    }
}

#[methods]
impl Daemon {
    pub(crate) fn session_monitor(&self, session: &str) -> Option<Arc<Monitor>> {
        self.monitors.index.monitor(session)
    }

    pub(super) fn release_monitor_holds(&self, holds: Vec<BusHold>) -> bool {
        let released = holds.into_iter().map(BusHold::release);
        released.fold(false, |any, released| any | released)
    }

    pub(super) async fn release_and_announce(&self, holds: Vec<BusHold>) {
        if self.release_monitor_holds(holds) {
            self.announce_committed().await;
        }
    }
}

pub(super) fn names(facts: &[Event]) -> Vec<String> {
    facts.iter().map(|fact| fact.name.clone()).collect()
}
