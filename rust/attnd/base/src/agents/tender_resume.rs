use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use attnd_macros::methods;
use attnd_state::agents::tender_resume::{Ledger, TenderResumes};

pub const WINDOW: Duration = Duration::from_secs(24 * 60 * 60);

#[methods]
impl Ledger {
    fn prune(&mut self, now: SystemTime) {
        let cutoff = now - WINDOW;
        self.stamps.retain(|_, stamps| {
            stamps.retain(|at| *at > cutoff);
            !stamps.is_empty()
        });
    }
}

/// Notes a reason, and says whether it is news.
pub fn note(reasons: &mut HashMap<String, String>, seed: &str, reason: &str) -> bool {
    let before = reasons.insert(seed.into(), reason.into());
    before.as_deref() != Some(reason)
}

#[methods]
impl TenderResumes {
    fn block(&self, seed: &str, reason: &str) -> bool {
        note(&mut self.0.lock().blocked, seed, reason)
    }
}
