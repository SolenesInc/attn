//! What a host can limit per script beyond the watchdog's default budget: each entry's budget
//! ([`Script::set_time_limit`]) and the nodes it builds in one frame ([`ScriptOptions::node_limit`]).

use std::cell::Cell;
use std::time::Duration;

use crate::Script;
#[cfg(doc)]
use crate::ScriptOptions;

impl Script {
    /// The budget of each entry from now on, in place of [`ScriptOptions::time_limit`]: a host
    /// that accounts a script's time per frame hands each entry what is left.
    pub fn set_time_limit(&self, limit: Duration) {
        self.inner.limit.set(limit);
    }

    /// Starts a new count of built nodes ([`ScriptOptions::node_limit`]): call it once a frame.
    pub fn begin_frame(&self) {
        self.inner.built.set(0);
    }

    /// Nodes built since [`Script::begin_frame`].
    pub fn built(&self) -> usize {
        self.inner.built.get()
    }
}

pub(crate) fn count_node(built: &Cell<usize>, limit: usize) -> Result<(), String> {
    let n = built.get() + 1;
    built.set(n);
    if n > limit {
        return Err(format!("more than {limit} nodes in one frame (node limit)"));
    }
    Ok(())
}
