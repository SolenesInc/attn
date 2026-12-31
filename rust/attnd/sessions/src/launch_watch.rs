//! Who waits for the first turn of an agent that was just started.

use attn_session_monitor::Exit;
use attn_store::SessionExitScreen;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::sessions::launch_watch::{LaunchOutcome, LaunchWatches};

#[methods]
impl LaunchWatches {
    pub fn keep_recovered(&self, session: &str) {
        let watch = self.watch(session);
        self.recovered.lock().insert(session.into(), watch);
    }
}

pub fn register(f: &mut Features) {
    f.step(Step::WatchRecoveredLaunches, |d, _| async move {
        d.watch_recovered_launches().await;
        Ok(())
    });
}

#[methods]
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
        let saved = self
            .store
            .across_profiles("read saved exit screen for exited launch")
            .session_exit_screen(session)
            .await;
        let bare = || SessionExitScreen {
            session_id: attn_protocol::SessionID::new(session),
            exit_code: exit.code,
            exit_signal: exit.signal.clone(),
            ..SessionExitScreen::default()
        };
        LaunchOutcome::Exited(saved.unwrap_or_else(bare))
    }

    pub fn note_relaunch_failed(&self, session: &str, cause: &str) {
        let failed = LaunchOutcome::RelaunchFailed {
            exit: SessionExitScreen {
                session_id: attn_protocol::SessionID::new(session),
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
        let store = self
            .store
            .across_profiles("watch recovered pending delegation launches");
        for record in pending {
            let session = record.operation.session_id;
            if store.session(session.as_str()).await.is_some() {
                self.sessions
                    .launch_watches()
                    .keep_recovered(session.as_str());
            }
        }
    }
}
