use std::sync::Arc;
use std::time::Duration;

use attn_rt::bus::Event;
use attn_rt::{CancelCtx, pausepoint};

use super::Daemon;
use super::projections::*;
use super::websocket::WsClient;
use crate::pausepoints;
use crate::pty::Observation;
use crate::store::SessionClose;

// Go's own numbers, unmeasured there too.
const RECOVERY_TIMEOUT: Duration = Duration::from_secs(10);
const RECOVERY_RETRY_TIMEOUT: Duration = Duration::from_secs(5);
const RECOVERY_RETRIES: usize = 2;
const RECOVERY_RETRY_DELAY: Duration = Duration::from_millis(500);
const SHARED_HOST_PROBE_TIMEOUT: Duration = Duration::from_secs(20);

pub struct Recovery {
    recovering: bool,
    pub waiting: Vec<Arc<WsClient>>,
}

impl Recovery {
    pub fn pending() -> Recovery {
        Recovery {
            recovering: true,
            waiting: Vec::new(),
        }
    }

    pub fn holds_back(&mut self, client: &Arc<WsClient>) -> bool {
        if self.recovering {
            self.waiting.push(client.clone());
        }
        self.recovering
    }
}

impl Daemon {
    pub fn is_recovering(&self) -> bool {
        self.recovery.lock().recovering
    }

    pub async fn startup_recovery(self: &Arc<Self>) {
        pausepoint::at(pausepoints::DAEMON_STARTUP_RECOVERY).await;
        if self.stopping() {
            return self.logf(
                "startup recovery skipped: the daemon is stopping; the next daemon recovers",
            );
        }
        self.recover_sessions().await;
        let waiting = {
            let mut recovery = self.recovery.lock();
            recovery.recovering = false;
            std::mem::take(&mut recovery.waiting)
        };
        for client in waiting {
            self.send_initial_state(&client).await;
        }
        let d = self.clone();
        self.life
            .go("validateSharedPTYHostAfterRecovery", async move {
                let (ctx, _done) = d.life.ctx().with_timeout(SHARED_HOST_PROBE_TIMEOUT);
                if let Err(err) = d.backend.probe(&ctx).await {
                    d.logf(&format!("terminal host: {err}"));
                }
            });
    }

    /// A stop does not cancel it: a cancelled probe would read as a terminal that cannot be recovered.
    async fn recover_pty_backend(&self, limit: Duration) -> bool {
        let (ctx, _done) = CancelCtx::background().with_timeout(limit);
        match self.backend.recover(&ctx).await {
            Ok(report) => {
                self.logf(&format!(
                    "PTY recovery: recovered={} pruned={} missing={} failed={}",
                    report.recovered, report.pruned, report.missing, report.failed
                ));
                report.missing == 0 && report.failed == 0
            }
            Err(err) => {
                self.logf(&format!("PTY recovery failed: {err}"));
                false
            }
        }
    }

    async fn recover_sessions(self: &Arc<Self>) {
        let ctx = CancelCtx::background();
        let mut complete = self.recover_pty_backend(RECOVERY_TIMEOUT).await;
        for attempt in 1..=RECOVERY_RETRIES {
            if complete || self.stopping() {
                break;
            }
            if attempt > 1 {
                tokio::time::sleep(RECOVERY_RETRY_DELAY).await;
            }
            complete = self.recover_pty_backend(RECOVERY_RETRY_TIMEOUT).await;
        }
        if self.stopping() {
            return;
        }
        let teardowns = self.store.session_teardowns().await.unwrap_or_default();
        let mut closing: Vec<String> = teardowns
            .iter()
            .map(|(session, _)| session.clone())
            .collect();
        let live = self.backend.terminal_ids();
        for terminal in &live {
            let session = self.terminals.showing(terminal).or_else(|| {
                teardowns
                    .iter()
                    .find(|(_, driven)| driven == terminal)
                    .map(|(session, _)| session.clone())
            });
            match session {
                Some(session) if !closing.contains(&session) => {
                    self.recover_live_terminal(&ctx, &session, terminal).await
                }
                Some(session) => {
                    self.terminals.note_ending(terminal, &session);
                }
                None => {
                    self.logf(&format!("worker reconciliation stopped terminal {terminal}: no open session shows it"));
                    let _ = self
                        .terminate_session_runtime_checked("", std::slice::from_ref(terminal))
                        .await;
                }
            }
        }
        closing.sort();
        for session in &closing {
            self.finish_interrupted_close(session, &teardowns).await;
        }
        for session in self.store.list().await.unwrap_or_default() {
            let shown = self.terminals.of(&session.id);
            if shown.iter().any(|terminal| live.contains(terminal))
                || closing.contains(&session.id)
                || self.may_still_run(&ctx, &session.id, &shown).await
                || !complete
            {
                continue;
            }
            if session.exit.is_none() && session.state != "recoverable" {
                self.logf(&format!(
                    "worker reconciliation: session {} has no live terminal",
                    session.id
                ));
                let fact = Event::new(SESSION_STATE_CHANGED, &session.id);
                self.recover_runtime(&session.id, "recoverable", false, fact)
                    .await;
            }
        }
    }

    async fn recover_runtime(&self, session: &str, state: &str, live: bool, fact: Event) {
        let saved = self
            .store
            .save_session_runtime(session, state, live, None, vec![fact])
            .await;
        match saved {
            Ok(true) => self.announce_committed().await,
            Ok(false) => {}
            Err(err) => self.logf(&format!("worker reconciliation: session {session}: {err}")),
        }
    }

    async fn may_still_run(&self, ctx: &CancelCtx, session: &str, terminals: &[String]) -> bool {
        let Some(terminal) = terminals.first() else {
            return false;
        };
        self.backend
            .session_likely_alive(ctx, terminal)
            .await
            .unwrap_or_else(|err| {
                self.logf(&format!(
                    "worker liveness probe failed for session {session}: {err}"
                ));
                true
            })
    }

    async fn recover_live_terminal(&self, ctx: &CancelCtx, session: &str, terminal: &str) {
        match self.backend.session_info(ctx, terminal).await {
            Ok(info) => {
                self.terminals.set_title(terminal, info.title);
                if let Ok(Some(known)) = self.store.get(session).await
                    && info.running
                    && !known.live
                {
                    let fact = Event::new(SESSION_LIVE_CHANGED, session);
                    self.recover_runtime(session, &known.state, true, fact)
                        .await;
                }
                let claim = Observation {
                    source: info.last_signal_source,
                    claim: info.last_signal_claim,
                    at: attn_rt::golang::parse_rfc3339(&info.last_signal_at),
                };
                self.handle_pty_state(terminal, &claim).await;
            }
            Err(err) => self.logf(&format!(
                "worker reconciliation: terminal {terminal}: {err}"
            )),
        }
    }

    async fn finish_interrupted_close(
        self: &Arc<Self>,
        session: &str,
        teardowns: &[(String, String)],
    ) {
        if matches!(self.store.get(session).await, Ok(Some(_))) {
            let closed = SessionClose {
                by: "user".into(),
                reason: String::new(),
                fallback_label: String::new(),
            };
            return match self.begin_session_close(session, closed, None).await {
                Ok(teardown) => self.terminate_session_async(teardown).await,
                Err(err) => self.logf(&format!("finishing the close of session {session}: {err}")),
            };
        }
        let terminals: Vec<String> = teardowns
            .iter()
            .filter(|(id, terminal)| id == session && !terminal.is_empty())
            .map(|(_, terminal)| terminal.clone())
            .collect();
        match self
            .terminate_session_runtime_checked(session, &terminals)
            .await
        {
            Ok(()) => {
                let _ = self.store.clear_session_teardown(session).await;
            }
            Err(err) => self.logf(&format!("finishing the close of session {session}: {err}")),
        }
    }
}
