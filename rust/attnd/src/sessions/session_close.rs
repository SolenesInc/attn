use std::sync::Arc;

use attn_foundation::who::{Actor, Party};
use attn_protocol::{KillSessionMessage, Session, UnregisterMessage};
use attn_rt::receive::{From, Holds, Recovery, Refusal, Rules, within_profile};
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{AgentDriverReportCursor, SessionClose, default_session_label};
use serde_json::json;

use super::session_lifecycle::{BeginClosing, SessionLease};
use crate::daemon::facts::*;
use crate::daemon::websocket::WsClient;
use crate::daemon::{Daemon, Features};
use crate::pausepoints;
use attn_terminals::ptybackend::{Error, Kind};
use tokio_util::sync::CancellationToken;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::kill_session,
        Holds,
        within_profile(|d: &Daemon, profile, m: &KillSessionMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules::default(),
    );
    f.commands.app(
        Daemon::unregister,
        Holds,
        within_profile(|d: &Daemon, profile, m: &UnregisterMessage| {
            Box::pin(d.require_session_in_profile(profile, &m.id))
        }),
        Recovery::Refused,
        Rules {
            refuses: Some(Daemon::refuse_unregister),
            ..Rules::default()
        },
    );
}

pub struct SessionTeardown {
    id: String,
    terminals: Vec<String>,
    lease: SessionLease,
}

impl Daemon {
    fn refuse_unregister(&self, client: &Arc<WsClient>, m: &UnregisterMessage, refusal: &Refusal) {
        let answered = matches!(refusal, Refusal::Denied(_))
            && self.answer_command(client, m.request_id.as_deref(), Err(refusal.reason()));
        if !answered {
            self.send_command_error(client, "unregister", refusal.reason());
        }
        self.answer_session_close(client, &m.id, Some(refusal.reason()));
    }

    pub fn answer_session_close(&self, client: &Arc<WsClient>, id: &str, refusal: Option<&str>) {
        let mut answer = json!({"event": "session_close_result", "session_id": id, "accepted": refusal.is_none()});
        if let Some(refusal) = refusal {
            answer["error"] = json!(refusal);
        }
        self.send_to_client(client, &answer);
    }

    pub async fn unregister(self: Arc<Self>, from: From<Self>, m: UnregisterMessage) {
        let (client, id) = (&from.client, m.id.trim());
        self.logf(&format!("Unregistering session {id} via WebSocket"));
        let by = match m.closed_by.as_deref().unwrap_or_default().trim() {
            "" | "user" => Actor::USER,
            session => Party::session(session).actor(),
        };
        let closed = SessionClose {
            by: Some(by),
            reason: m.close_reason.unwrap_or_default().trim().to_string(),
            ..SessionClose::default()
        };
        let teardown = self.begin_session_close_as_user(id, closed, Some(client));
        match teardown.await {
            Ok(teardown) => {
                self.answer_session_close(client, id, None);
                self.answer_command(client, m.request_id.as_deref(), Ok(()));
                self.finish_session_close(teardown).await;
            }
            Err(err) => {
                if !self.answer_command(client, m.request_id.as_deref(), Err(&err)) {
                    self.send_command_error(client, "unregister", &err);
                }
                self.answer_session_close(client, id, Some(&err));
            }
        }
    }

    pub async fn finish_session_close(self: &Arc<Self>, teardown: Option<SessionTeardown>) {
        if let Some(teardown) = teardown {
            self.terminate_session_async(teardown).await;
        }
    }

    /// None when nothing is left to end.
    pub async fn begin_session_close(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<Option<SessionTeardown>, String> {
        let Some(lease) = self.acquire_session_close_lock(id).await else {
            return Ok(None);
        };
        if self.store.session(id).await.is_none() {
            return Ok(None);
        }
        let teardown = self.prepare_session_teardown_locked(id, lease).await?;
        self.commit_or_cancel_teardown(&teardown, closed, client)
            .await?;
        Ok(Some(teardown))
    }

    /// Refuses a session that is launching or closing, where a close by the user ends the launch.
    pub async fn prepare_session_teardown(&self, id: &str) -> Result<SessionTeardown, String> {
        let lease = self.acquire_session_teardown_lock(id).await?;
        self.prepare_session_teardown_locked(id, lease).await
    }

    pub async fn commit_or_cancel_teardown(
        self: &Arc<Self>,
        teardown: &SessionTeardown,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<(), String> {
        let committed = self.commit_session_close(teardown, closed, client).await;
        if committed.is_err() {
            let id = &teardown.id;
            if let Err(err) = self.store.cancel_session_teardown(id).await {
                self.logf(&format!("cancel session teardown failed for {id}: {err}"));
            }
        }
        committed
    }

    async fn profile_placed_in(&self, id: &str) -> Option<String> {
        let placement = self.store.session_placement(id).await.ok().flatten()?;
        Some(placement.profile_id)
    }

    /// Tells of the profile whose desktop the session was on, once the session is on none.
    async fn announce_unplacement(&self, id: &str, profile: Option<String>) {
        let Some(profile) = profile else { return };
        if let Ok(None) = self.store.session_placement(id).await {
            self.publish_fact(PROFILE_ARRANGEMENT_CHANGED, &profile)
                .await;
        }
    }

    pub async fn discard_spawn_session(&self, id: &str) {
        self.store.remove_session(id, "").await;
        self.monitors.forget(id).await;
        self.mark_session_closed(id);
    }

    /// A session whose terminal never started leaves no closed session behind.
    pub async fn drop_launch_session(&self, id: &str) {
        let Some(session) = self.store.session(id).await else {
            return;
        };
        let session = self.session_for_broadcast(session).await;
        let placed_in = self.profile_placed_in(id).await;
        self.discard_spawn_session(id).await;
        self.announce_unplacement(id, placed_in).await;
        self.publish_fact_with(SESSION_UNREGISTERED, id, &session)
            .await;
    }

    async fn prepare_session_teardown_locked(
        &self,
        id: &str,
        lease: SessionLease,
    ) -> Result<SessionTeardown, String> {
        if let Some(session) = self.store.session(id).await {
            self.keep_execution(&session, "session removal").await;
        }
        let terminals = self.terminals.of(id);
        let terminal = terminals.first().map_or("", String::as_str);
        let no_run = AgentDriverReportCursor::default();
        self.store
            .prepare_session_teardown(id, terminal, no_run, self.clock.wall())
            .await
            .map_err(|err| err.to_string())?;
        pausepoint::at(pausepoints::SESSION_TEARDOWN_PREPARED).await;
        Ok(SessionTeardown {
            id: id.into(),
            terminals,
            lease,
        })
    }

    /// Saves for the garden where the session worked, before that is gone.
    async fn keep_execution(&self, session: &Session, before: &str) {
        if let Err(err) = self.capture_session_snapshot(session).await {
            self.logf(&format!(
                "garden: preserving execution {} before {before}: {err}",
                session.id
            ));
        }
    }

    async fn commit_session_close(
        self: &Arc<Self>,
        teardown: &SessionTeardown,
        mut closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<(), String> {
        let id = &teardown.id;
        let session = self
            .store
            .session(id)
            .await
            .ok_or_else(|| format!("session {id} is not open"))?;
        closed.bot_removed = BOT_CHANGED.into();
        if session.agent == "shell" {
            closed.fallback_label = default_session_label(&session.directory, id);
        }
        let placed_in = self.profile_placed_in(id).await;
        self.keep_execution(&session, "closing it").await;
        let session = self.session_for_broadcast(session).await;
        let closing = self
            .store
            .close_session(id, closed, self.clock.wall(), ASK_CLOSED)
            .await;
        let closure = closing.map_err(|err| {
            self.logf(&format!("close session {id}: {err}"));
            err.to_string()
        })?;
        self.forget_session_pictures(&session).await;
        self.monitors.forget(id).await;
        if let Some(closure) = closure {
            self.announce_closed_asks(&closure.asks).await;
            for terminal in &teardown.terminals {
                self.terminals.forget_title(terminal);
            }
            self.queue_conversation_keep_for(&session.profile_id).await;
            self.invalidate_garden_seed_parties("session close").await;
            if let Some(entry) = self.store.session_ledger_entry(id).await {
                self.publish_fact_with(SESSION_CLOSED, id, &entry).await;
            }
        }
        self.publish_fact_with(SESSION_UNREGISTERED, id, &session)
            .await;
        self.release_crew_binding_if_session(id).await;
        self.close_session_surfaces(id).await;
        self.announce_unplacement(id, placed_in).await;
        if let Some(client) = client {
            for terminal in &teardown.terminals {
                self.detach_session(client, terminal).await;
            }
        }
        self.publish_fact(SESSION_TERMINATED, id).await;
        Ok(())
    }

    pub async fn terminate_session_async(self: &Arc<Self>, teardown: SessionTeardown) {
        self.start_teardown(teardown).await;
    }

    /// Ends the terminals of a closed session. The token fires once they have ended.
    pub async fn start_teardown(self: &Arc<Self>, teardown: SessionTeardown) -> CancellationToken {
        let SessionTeardown {
            id,
            terminals,
            lease,
        } = teardown;
        let closing = self.sessions.lifecycles().begin_closing(&id);
        drop(lease);
        let closing = match closing {
            Ok(BeginClosing::Begun(closing)) => closing,
            Ok(BeginClosing::Already(done)) => return done,
            Err(err) => {
                self.logf(&format!("session teardown begin closing {id}: {err}"));
                let nothing_to_end = CancellationToken::new();
                nothing_to_end.cancel();
                return nothing_to_end;
            }
        };
        let done = closing.done();
        let d = self.clone();
        let terminate = async move {
            pausepoint::at(pausepoints::SESSION_TEARDOWN_KILLING).await;
            match d.terminate_session_runtime_checked(&id, &terminals).await {
                Ok(()) => d.store.clear_session_intentional_close(&id).await,
                Err(err) => {
                    d.logf(&format!(
                        "session teardown failed for {id}: requested=SIGTERM error={err}"
                    ));
                    for terminal in &terminals {
                        d.remove_retrying(terminal, "").await;
                    }
                }
            }
            drop(closing);
            pausepoint::at(pausepoints::SESSION_TEARDOWN_FINISHED).await;
        };
        if let Err(refused) = self
            .life
            .go_or_hand_back("terminateSessionAsync", terminate)
        {
            refused.await;
        }
        done
    }

    pub async fn terminate_session_runtime_checked(
        &self,
        id: &str,
        terminals: &[String],
    ) -> Result<(), Error> {
        let ctx = CancelCtx::background();
        for terminal in terminals {
            self.terminals.note_ending(terminal, id);
            match self.backend.kill(&ctx, terminal, libc::SIGTERM).await {
                Err(err) if !err.is(Kind::SessionNotFound) => {
                    self.terminals.forget_ending(terminal);
                    return Err(err);
                }
                _ => {}
            }
        }
        for terminal in terminals {
            match self.backend.remove(&ctx, terminal).await {
                Err(err) if !err.gone() => return Err(err),
                _ => {}
            }
        }
        Ok(())
    }
}
