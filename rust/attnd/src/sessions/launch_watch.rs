//! Who waits for the first turn of an agent that was just started.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::SystemTime;

use attn_session_monitor::Exit;
use attn_store::SessionExitScreen;
use parking_lot::Mutex;
use tokio::sync::watch;

use crate::daemon::{Daemon, Features, Step};

/// How a start that somebody waits for went.
#[expect(dead_code, reason = "no delegation waits for a launch yet")]
#[derive(Clone, Debug)]
pub enum LaunchOutcome {
    Started(SystemTime),
    Exited(SessionExitScreen),
    /// The agent's terminal could not be started again.
    RelaunchFailed {
        exit: SessionExitScreen,
        why: String,
    },
    /// The agent is up, but said nothing.
    Unconfirmed(String),
}

type Settled = watch::Sender<Option<LaunchOutcome>>;

pub struct LaunchWatch(Arc<Settled>);

impl LaunchWatch {
    pub fn settle(&self, outcome: LaunchOutcome) {
        self.0.send_replace(Some(outcome));
    }

    #[expect(dead_code, reason = "no delegation waits for a launch yet")]
    pub fn outcome(&self) -> Option<LaunchOutcome> {
        self.0.borrow().clone()
    }

    #[expect(dead_code, reason = "no delegation waits for a launch yet")]
    pub async fn settled(&self) -> LaunchOutcome {
        let mut outcome = self.0.subscribe();
        let settled = outcome.wait_for(Option::is_some).await;
        let settled = settled.expect("the watch holds the sender").clone();
        settled.expect("the outcome was waited for")
    }
}

#[derive(Default)]
pub struct LaunchWatches {
    waiting: Mutex<HashMap<String, Arc<Settled>>>,
    recovered: Mutex<HashMap<String, LaunchWatch>>,
}

impl LaunchWatches {
    pub fn watch(&self, session: &str) -> LaunchWatch {
        let settled = Arc::new(watch::Sender::new(None));
        self.waiting.lock().insert(session.into(), settled.clone());
        LaunchWatch(settled)
    }

    #[expect(dead_code, reason = "no delegation waits for a launch yet")]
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

    pub fn keep_recovered(&self, session: &str) {
        let watch = self.watch(session);
        self.recovered.lock().insert(session.into(), watch);
    }

    #[expect(dead_code, reason = "no delegation waits for a launch yet")]
    pub fn take_recovered(&self, session: &str) -> Option<LaunchWatch> {
        self.recovered.lock().remove(session)
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::WatchRecoveredLaunches, |d, _| async move {
        d.watch_recovered_launches().await;
        Ok(())
    });
}

impl Daemon {
    pub fn note_launch_started(&self, session: &str) {
        let started = LaunchOutcome::Started(self.clock.wall());
        self.sessions.launch_watches().resolve(session, started);
    }

    pub async fn note_launch_exited(&self, session: &str, exit: &Exit) {
        let exited = self.launch_exit(session, exit).await;
        self.sessions.launch_watches().resolve(session, exited);
    }

    pub async fn launch_exit(&self, session: &str, exit: &Exit) -> LaunchOutcome {
        let saved = self.store.session_exit_screen(session).await;
        let bare = || SessionExitScreen {
            session_id: session.into(),
            exit_code: exit.code,
            exit_signal: exit.signal.clone(),
            ..SessionExitScreen::default()
        };
        LaunchOutcome::Exited(saved.unwrap_or_else(bare))
    }

    #[expect(dead_code, reason = "no terminal is started again in place yet")]
    pub fn note_relaunch_failed(&self, session: &str, cause: &str) {
        let failed = LaunchOutcome::RelaunchFailed {
            exit: SessionExitScreen {
                session_id: session.into(),
                exit_code: 1,
                ..SessionExitScreen::default()
            },
            why: format!("could not relaunch the agent's terminal: {cause}"),
        };
        self.sessions.launch_watches().resolve(session, failed);
    }

    pub fn launch_unconfirmed(&self, session: &str, reason: &str) {
        let unconfirmed = LaunchOutcome::Unconfirmed(reason.into());
        self.sessions.launch_watches().resolve(session, unconfirmed);
    }

    /// Lets who waited for a delegate's first turn before a restart go on waiting.
    pub async fn watch_recovered_launches(&self) {
        let pending = match self.store.pending_delegation_operations().await {
            Ok(pending) => pending,
            Err(err) => return self.logf(&format!("load pending delegation launches: {err}")),
        };
        for record in pending {
            let session = record.operation.session_id;
            if self.store.session(&session).await.is_some() {
                self.sessions.launch_watches().keep_recovered(&session);
            }
        }
    }
}
