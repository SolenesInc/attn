use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::SessionID;
use attn_session_monitor::{Monitor, View};

use crate::garden::parties::ViewLiveness;
use attnd_macros::methods;
use attnd_state::machines::bridge_session::BridgeSession;
use attnd_state::monitor::index::{Binding, Bound, Index};

#[methods]
impl Bound {
    pub fn new(monitor: Option<Arc<Monitor>>, initial: View, copied: bool) -> Bound {
        Bound {
            binding: Arc::new(Binding {
                copied,
                monitor,
                committed: tokio::sync::Mutex::new(initial),
            }),
            replaced: Vec::new(),
        }
    }
}

/// Names a run that is being replaced, until it is dropped.
pub struct ReplacingRun<'a> {
    pub index: &'a Index,
    pub session: SessionID,
    pub binding: Arc<Binding>,
    pub run: String,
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
            .with_bound(self.session.as_str(), &self.binding, |bound| {
                bound.replaced.retain(|held| *held != self.run);
            });
    }
}

#[methods]
impl Index {
    /// Binds the views that another machine sends of a session, unless something bound it meanwhile.
    pub fn bind_if_absent(&self, id: &str, stored: View) {
        let mut sessions = self.sessions.lock();
        if sessions.contains_key(id) {
            return;
        }
        sessions.insert(SessionID::new(id), Bound::new(None, stored.clone(), false));
        let mut snapshots = self.snapshots.write();
        snapshots.entry(SessionID::new(id)).or_insert(stored);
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
            let state = view.record.core.state;
            Some((id, ViewLiveness { live, state }))
        });
        views.collect()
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

    pub fn copied(&self, id: &str) -> bool {
        self.binding(id).is_some_and(|binding| binding.copied)
    }

    pub fn each(&self) -> Vec<(SessionID, Arc<Monitor>)> {
        let sessions = self.sessions.lock();
        let monitors = sessions
            .iter()
            .filter_map(|(id, bound)| Some((id.clone(), bound.binding.monitor.clone()?)));
        monitors.collect()
    }
}

/// Whose view is committed.
pub struct Committing<'a> {
    pub session: SessionID,
    pub monitor: Option<Arc<Monitor>>,
    /// The connection that the view came over.
    pub bridge: Option<&'a BridgeSession>,
}

impl Committing<'_> {
    /// The session's binding, when it is still the committing monitor's.
    pub fn binding(&self, index: &Index) -> Option<Arc<Binding>> {
        let binding = index.binding(self.session.as_str())?;
        let same = match (&binding.monitor, &self.monitor) {
            (Some(bound), Some(applied)) => Arc::ptr_eq(bound, applied),
            (None, None) => true,
            _ => false,
        };
        same.then_some(binding)
    }
}
