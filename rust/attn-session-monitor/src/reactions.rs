use std::sync::Arc;

use crate::registry::Monitor;
use crate::view::View;

/// The view that the monitor last reacted to.
#[derive(Default)]
pub(crate) struct Reacted {
    revision: u64,
    state_sequence: u64,
}

impl Monitor {
    pub(crate) fn react(self: &Arc<Self>, view: &View) {
        let state = &view.state;
        let mut locked = self.lock();
        if locked.reacted.revision >= view.revision {
            return;
        }
        let changed = state.sequence != locked.reacted.state_sequence;
        locked.reacted = Reacted {
            revision: view.revision,
            state_sequence: state.sequence,
        };
        if changed && !state.quiet && state.resolve {
            locked.resolve_soon();
        }
    }
}
