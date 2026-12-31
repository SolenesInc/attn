use std::sync::Arc;

use attn_protocol::{Session, SessionKind, SessionState};
use attn_rt::pausepoint;
use attn_session_monitor::session_lifecycle::SessionPhase::*;
use attn_session_monitor::session_lifecycle::*;
use attn_session_monitor::{Cause, Change};
use attn_store::SessionClose;

use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub fn register(f: &mut Features) {
    f.step(Step::SeedSessionLifecycles, |d, _| async move {
        d.seed_session_lifecycles().await;
        Ok(())
    });
}

#[methods]
impl Daemon {
    async fn seed_session_lifecycles(&self) {
        let launches = self.store.session_launches().await;
        for session in self
            .store
            .across_profiles("seed session lifecycles at daemon startup")
            .sessions("")
            .await
        {
            let launching = launches.contains_key(&session.id);
            let phase = self.stored_phase(&session, launching).await;
            self.sessions
                .lifecycles()
                .seed_phase(session.id.as_str(), phase);
        }
    }

    async fn stored_phase(&self, session: &Session, launching: bool) -> SessionPhase {
        if launching {
            Launching
        } else if session.state == SessionState::Recoverable {
            Recoverable
        } else if self.hidden(session.id.as_str()).await {
            Hidden
        } else {
            Live
        }
    }

    pub async fn has_stored_launch(&self, id: &str) -> bool {
        self.store.session_launch(id).await.is_some()
    }

    pub async fn ensure_lifecycle_seeded(&self, id: &str) {
        let (phase, known) = self.sessions.lifecycles().phase_of(id);
        if known || phase == Closing {
            return;
        }
        let Some(session) = self
            .store
            .across_profiles("seed lifecycle phase for session")
            .session(id)
            .await
        else {
            return;
        };
        let launching = self.has_stored_launch(id).await;
        let phase = self.stored_phase(&session, launching).await;
        self.sessions.lifecycles().seed_phase(id, phase);
    }

    pub fn mark_session_live(&self, id: &str) {
        self.mark_session(id, Live);
    }

    pub async fn mark_session_recoverable(&self, id: &str) {
        self.ensure_lifecycle_seeded(id).await;
        self.mark_session(id, Recoverable);
    }

    pub fn mark_session_closed(&self, id: &str) {
        self.mark_session(id, Closed);
    }

    fn mark_session(&self, id: &str, phase: SessionPhase) {
        if let Err(err) = self.sessions.lifecycles().mark(id, phase) {
            self.logf(&format!("session lifecycle: {err}"));
        }
    }

    pub async fn session_lifecycle_phase(&self, id: &str) -> SessionPhase {
        self.ensure_lifecycle_seeded(id).await;
        let (phase, _) = self.sessions.lifecycles().phase_of(id);
        if phase == Closing
            || self
                .store
                .across_profiles("check whether session is open for lifecycle phase")
                .session(id)
                .await
                .is_some()
        {
            return phase;
        }
        if phase == Launching && self.sessions.lifecycles().launch_active(id) {
            return Launching;
        }
        self.mark_session_closed(id);
        Closed
    }

    pub async fn is_session_launching(&self, id: &str) -> bool {
        self.session_lifecycle_phase(id).await == Launching
    }

    /// Called once a launch's run has ended. A launch that is still stored can be tried again.
    pub async fn settle_launch_phase_after_run(&self, id: &str) {
        if self.sessions.lifecycles().phase_of(id) != (Launching, true)
            || self.has_stored_launch(id).await
        {
            return;
        }
        if self
            .store
            .across_profiles("check whether launched session survived after run")
            .session(id)
            .await
            .is_none()
        {
            return self.mark_session_closed(id);
        }
        self.mark_session_recoverable(id).await;
        let marked = self.store.mark_session_recoverable(id, self.clock.wall());
        if let Err(err) = marked.await {
            self.logf(&format!("session lifecycle: mark recoverable {id}: {err}"));
        }
        if let Some(monitor) = self.session_monitor(id) {
            let lost = Change::new(SessionState::Recoverable, Cause::RuntimeLost);
            monitor.apply_state(lost).await;
            monitor.record_process_exit().await;
        }
    }

    pub async fn lock_session_lifecycle(&self, id: &str) -> SessionLease {
        self.sessions.lifecycles().lock(id).await
    }

    /// None when the session was one that had not started: then it is gone.
    pub async fn acquire_session_close_lock(
        self: &Arc<Self>,
        id: &str,
        closed: &SessionClose,
    ) -> Option<SessionLease> {
        let lifecycles = self.sessions.lifecycles();
        let close = lifecycles.announce_close(id);
        loop {
            lifecycles.cancel_and_wait_launch(id).await;
            let lease = lifecycles.lock(id).await;
            if lifecycles.launch_active(id) {
                continue;
            }
            if self.is_session_launching(id).await && self.has_stored_launch(id).await {
                self.end_delegation_of_closed(id, closed).await;
                Box::pin(self.drop_launch_session(id)).await;
                return None;
            }
            return Some(lease.closing(close));
        }
    }

    pub async fn acquire_session_teardown_lock(&self, id: &str) -> Result<SessionLease, String> {
        self.ensure_lifecycle_seeded(id).await;
        self.sessions.lifecycles().acquire_teardown_lock(id).await
    }

    pub async fn sync_session_monitor_liveness(&self, id: &str, recoverable: bool) {
        self.ensure_lifecycle_seeded(id).await;
        let hidden = self.hidden(id).await;
        let lifecycles = self.sessions.lifecycles();
        lifecycles.sync_monitor_liveness(id, recoverable, hidden);
    }

    pub async fn mark_session_hidden(&self, id: &str) {
        self.ensure_lifecycle_seeded(id).await;
        self.mark_session(id, Hidden);
    }

    pub async fn wait_for_session_teardown(&self, id: &str) {
        self.sessions.lifecycles().wait_for_teardown(id).await;
    }

    pub fn session_close_under_way(&self, id: &str) -> bool {
        self.sessions.lifecycles().close_under_way(id).is_some()
    }

    /// Waits until the session is either closed or open. False when it was not closing.
    pub async fn outlast_session_close(&self, id: &str) -> bool {
        let Some(settled) = self.sessions.lifecycles().close_under_way(id) else {
            return false;
        };
        pausepoint::at(pausepoints::SESSION_CLOSE_AWAITED).await;
        settled.cancelled().await;
        true
    }

    pub fn begin_session_release(&self, id: &str) -> Releasing {
        self.sessions.lifecycles().begin_release(id)
    }

    pub fn session_release_in_flight(&self, id: &str) -> bool {
        self.sessions.lifecycles().release_under_way(id).is_some()
    }

    /// The lease of a caller that opens a closed session again. A chat has first to let go of what its close ends, or that
    /// would end the chat that comes back.
    pub async fn lock_session_to_reopen(&self, id: &str) -> SessionLease {
        let entry = self
            .store
            .across_profiles("check closed session kind before reopening")
            .session_ledger_entry(id)
            .await;
        if entry.is_some_and(|entry| entry.kind == SessionKind::Chat)
            && let Some(released) = self.sessions.lifecycles().release_under_way(id)
        {
            pausepoint::at(pausepoints::SESSION_RELEASE_AWAITED).await;
            released.cancelled().await;
        }
        self.lock_session_lifecycle(id).await
    }

    pub fn session_teardown_in_flight(&self, id: &str) -> bool {
        self.sessions.lifecycles().teardown_in_flight(id)
    }
}
