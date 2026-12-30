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
        let core = &view.record.core;
        let mut locked = self.lock();
        if locked.reacted.revision >= core.revision {
            return;
        }
        let changed = core.state_sequence != locked.reacted.state_sequence;
        locked.reacted = Reacted {
            revision: core.revision,
            state_sequence: core.state_sequence,
        };
        if changed && !core.quiet && view.state_resolve {
            locked.resolve_soon();
        }
    }
}
