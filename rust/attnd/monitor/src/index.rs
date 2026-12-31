use std::sync::Arc;

use attn_harness::harness::Kind;
use attn_protocol::SessionID;
use attn_session_monitor::{Monitor, View};

use crate::prelude::*;
use attnd_base::monitor::index::ReplacingRun;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::index::{Binding, Bound, Index};

#[methods]
impl Index {
    pub fn bind(
        &self,
        id: &str,
        monitor: Option<Arc<Monitor>>,
        committed: View,
        snapshot: View,
        copied: bool,
    ) {
        let bound = Bound::new(monitor, committed, copied);
        let _replaced = self.sessions.lock().insert(SessionID::new(id), bound);
        self.snapshots.write().insert(SessionID::new(id), snapshot);
    }

    /// Lets go of a session whose monitor went on as another one's.
    pub fn unbind_moved(&self, id: &str, monitor: &Arc<Monitor>) {
        let moved = {
            let mut sessions = self.sessions.lock();
            let bound = sessions.get(id);
            let bound = bound.and_then(|bound| bound.binding.monitor.as_ref());
            let same = bound.is_some_and(|bound| Arc::ptr_eq(bound, monitor));
            same.then(|| sessions.remove(id))
        };
        if moved.is_none() {
            return;
        }
        self.snapshots.write().remove(id);
        self.kinds.lock().remove(id);
    }

    pub fn unbind(&self, id: &str) -> Option<Arc<Binding>> {
        let bound = self.sessions.lock().remove(id);
        self.snapshots.write().remove(id);
        self.kinds.lock().remove(id);
        bound.map(|bound| bound.binding)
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
            session: SessionID::new(id),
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
        self.kinds.lock().insert(SessionID::new(id), kind);
    }

    pub fn kind(&self, id: &str) -> Kind {
        let kinds = self.kinds.lock();
        kinds.get(id).copied().unwrap_or(Kind::Terminal)
    }
}

#[methods]
impl Daemon {
    pub(crate) fn session_monitor(&self, session: &str) -> Option<Arc<Monitor>> {
        self.monitors.index.monitor(session)
    }
}
