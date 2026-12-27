use std::sync::Arc;

use tokio::sync::watch;

use attnd_macros::methods;
use attnd_state::sessions::launch_watch::{LaunchOutcome, LaunchWatch, LaunchWatches, Settled};

#[methods]
impl LaunchWatch {
    pub fn settle(&self, outcome: LaunchOutcome) {
        self.0.send_replace(Some(outcome));
    }

    pub fn outcome(&self) -> Option<LaunchOutcome> {
        self.0.borrow().clone()
    }

    pub async fn settled(&self) -> LaunchOutcome {
        let mut outcome = self.0.subscribe();
        let settled = outcome.wait_for(Option::is_some).await;
        let settled = settled.expect("the watch holds the sender").clone();
        settled.expect("the outcome was waited for")
    }
}

#[methods]
impl LaunchWatches {
    pub fn watch(&self, session: &str) -> LaunchWatch {
        let settled = Arc::new(watch::Sender::new(None));
        self.waiting.lock().insert(session.into(), settled.clone());
        LaunchWatch(settled)
    }

    pub fn forget(&self, session: &str, watch: &LaunchWatch) {
        let mut waiting = self.waiting.lock();
        let ours = |settled: &Arc<Settled>| Arc::ptr_eq(settled, &watch.0);
        if waiting.get(session).is_some_and(ours) {
            waiting.remove(session);
        }
    }

    pub fn claim(&self, session: &str) -> Option<LaunchWatch> {
        self.waiting.lock().remove(session).map(LaunchWatch)
    }

    pub fn resolve(&self, session: &str, outcome: LaunchOutcome) {
        if let Some(watch) = self.claim(session) {
            watch.settle(outcome);
        }
    }

    pub fn take_recovered(&self, session: &str) -> Option<LaunchWatch> {
        self.recovered.lock().remove(session)
    }
}
