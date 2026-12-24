use std::sync::Arc;

use attn_protocol::UnregisterMessage;
use attn_rt::bus::Event;
use attn_rt::receive::From;
use attn_rt::{CancelCtx, KeyedGuard, pausepoint};
use serde_json::{Value, json};

use super::Daemon;
use super::projections::*;
use super::websocket::WsClient;
use crate::pausepoints;
use crate::store::{Session, SessionClose};
use attn_terminals::ptybackend::{Error, Kind};

pub struct SessionTeardown {
    id: String,
    terminals: Vec<String>,
    gate: KeyedGuard<String>,
}

impl Daemon {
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
            "" | "user" => "user".to_string(),
            session => format!("session:{session}"),
        };
        let closed = SessionClose {
            by,
            reason: m.close_reason.unwrap_or_default().trim().to_string(),
            fallback_label: String::new(),
        };
        match self.begin_session_close(id, closed, Some(client)).await {
            Ok(teardown) => {
                self.answer_session_close(client, id, None);
                self.answer_command(client, m.request_id.as_deref(), Ok(()));
                self.terminate_session_async(teardown).await;
            }
            Err(err) => {
                if !self.answer_command(client, m.request_id.as_deref(), Err(&err)) {
                    self.send_command_error(client, "unregister", &err);
                }
                self.answer_session_close(client, id, Some(&err));
            }
        }
    }

    pub async fn begin_session_close(
        self: &Arc<Self>,
        id: &str,
        closed: SessionClose,
        client: Option<&Arc<WsClient>>,
    ) -> Result<SessionTeardown, String> {
        let gate = self.lifecycles.acquire_close(id).await;
        let session = self.store.get(id).await.map_err(|err| err.to_string())?;
        let launching = session
            .as_ref()
            .filter(|session| session.state == "launching" && session.launch.is_some());
        if let Some(session) = launching {
            self.discard_launch(session).await?;
        }
        if session.is_none() || launching.is_some() {
            return Ok(SessionTeardown {
                id: id.into(),
                terminals: Vec::new(),
                gate,
            });
        }
        let teardown = self.prepare_session_teardown_locked(id, gate).await?;
        if let Err(err) = self.commit_session_close(&teardown, closed, client).await {
            let _ = self.store.clear_session_teardown(id).await;
            return Err(err);
        }
        Ok(teardown)
    }

    /// A session whose terminal never started leaves no closed session behind.
    async fn discard_launch(&self, session: &Session) -> Result<(), String> {
        let facts = vec![
            Event::with_payload(
                SESSION_UNREGISTERED,
                &session.id,
                &self.session_for_broadcast(session),
            ),
            Event::new(PROFILE_ARRANGEMENT_CHANGED, &session.profile_id),
        ];
        self.store
            .discard_spawn_session(&session.id, facts)
            .await
            .map_err(|err| err.to_string())?;
        self.session_monitors.forget(&session.id).await;
        self.announce_committed().await;
        Ok(())
    }

    async fn prepare_session_teardown_locked(
        &self,
        id: &str,
        gate: KeyedGuard<String>,
    ) -> Result<SessionTeardown, String> {
        let terminals = self.terminals.of(id);
        self.store
            .prepare_session_teardown(id, terminals.first().cloned())
            .await
            .map_err(|err| err.to_string())?;
        pausepoint::at(pausepoints::SESSION_TEARDOWN_PREPARED).await;
        Ok(SessionTeardown {
            id: id.into(),
            terminals,
            gate,
        })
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
            .get(id)
            .await
            .map_err(|err| err.to_string())?
            .ok_or_else(|| format!("session {id} is not open"))?;
        closed.fallback_label = self.session_title(&session);
        let wire = self.session_for_broadcast(&session);
        let facts = move |entry: &Value| {
            vec![
                Event::with_payload(SESSION_CLOSED, &session.id, entry),
                Event::with_payload(SESSION_UNREGISTERED, &session.id, &wire),
                Event::new(PROFILE_ARRANGEMENT_CHANGED, &session.profile_id),
                Event::new(SESSION_TERMINATED, &session.id),
            ]
        };
        let still_placed = self
            .store
            .close_session(id, closed, facts)
            .await
            .map_err(|err| err.to_string())?;
        if let Some(err) = still_placed {
            self.logf(&format!(
                "closed session {id}, but its panes stay on their desktop: {err}"
            ));
        }
        self.session_monitors.forget(id).await;
        for terminal in &teardown.terminals {
            self.terminals.forget_title(terminal);
        }
        self.announce_committed().await;
        if let Some(client) = client {
            for terminal in &teardown.terminals {
                self.detach_session(client, terminal).await;
            }
        }
        Ok(())
    }

    pub async fn terminate_session_async(self: &Arc<Self>, teardown: SessionTeardown) {
        let SessionTeardown {
            id,
            terminals,
            gate,
        } = teardown;
        let closing = self.lifecycles.begin_closing(&id);
        drop(gate);
        let Some(closing) = closing else { return };
        let d = self.clone();
        let terminate = async move {
            pausepoint::at(pausepoints::SESSION_TEARDOWN_KILLING).await;
            match d.terminate_session_runtime_checked(&id, &terminals).await {
                Ok(()) => {
                    if let Err(err) = d.store.clear_session_teardown(&id).await {
                        d.logf(&format!("session teardown of {id}: {err}"));
                    }
                }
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
