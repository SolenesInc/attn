use std::sync::Arc;

use attn_rt::pausepoint;
use parking_lot::Mutex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Daemon;
use super::websocket::{Outbound, WsClient};
use crate::pausepoints;
use crate::store::{BusEvent, Desktop, Profile, Session};

pub const SESSION_REGISTERED: &str = "session.registered";
pub const SESSION_CLOSED: &str = "session.closed";
pub const SESSION_UNREGISTERED: &str = "session.unregistered";
pub const SESSION_TERMINATED: &str = "session.terminated";
pub const SESSION_LAUNCH_CHANGED: &str = "session.launch.changed";
pub const SESSION_TITLE_CHANGED: &str = "session.title.changed";
pub const SESSION_TERMINAL_BUILD_CHANGED: &str = "session.terminal_build.changed";
pub const SESSION_STATE_CHANGED: &str = "session.state.changed";
pub const SESSION_LIVE_CHANGED: &str = "session.live.changed";
pub const SESSION_PTY_EXITED: &str = "session.pty.exited";
pub const SESSION_PTY_RESIZED: &str = "session.pty.resized";
pub const PROFILE_ARRANGEMENT_CHANGED: &str = "profile.arrangement.changed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Snapshot {
    Sessions,
    TerminalBindings,
    Profiles,
    Garden,
}

#[derive(Default)]
struct Pending {
    depth: usize,
    sending: bool,
    snapshots: Vec<Snapshot>,
}

#[derive(Default)]
pub struct Snapshots(Mutex<Pending>);

struct Coalescing<'a>(&'a Snapshots);

impl Drop for Coalescing<'_> {
    fn drop(&mut self) {
        self.0.0.lock().depth -= 1;
    }
}

struct Sending<'a> {
    snapshots: &'a Snapshots,
    unsent: Option<Snapshot>,
}

impl Drop for Sending<'_> {
    fn drop(&mut self) {
        let mut pending = self.snapshots.0.lock();
        pending.sending = false;
        if let Some(unsent) = self
            .unsent
            .filter(|unsent| !pending.snapshots.contains(unsent))
        {
            pending.snapshots.insert(0, unsent);
        }
    }
}

struct HoldingArrangements<'a>(&'a WsClient);

impl Drop for HoldingArrangements<'_> {
    fn drop(&mut self) {
        self.0.arrangements.lock().held -= 1;
    }
}

struct Arrangement {
    message: Value,
    seq: i64,
    print: [u8; 32],
}

fn garden_closed_counts() -> Value {
    json!({"all": {"harvested": 0, "withered": 0}, "automations": {"harvested": 0, "withered": 0}, "by_bed": [], "unassigned": {"harvested": 0, "withered": 0}})
}

impl Daemon {
    /// Go defers the send past any return; an async block cannot be deferred, so the work is passed in and the send
    /// follows it. The guard covers the depth only: a dropped caller leaves the snapshots to the next sender.
    pub async fn coalesce_snapshots<T>(&self, work: impl Future<Output = T>) -> T {
        self.snapshots.0.lock().depth += 1;
        let coalescing = Coalescing(&self.snapshots);
        let done = work.await;
        drop(coalescing);
        self.send_pending_snapshots().await;
        done
    }

    async fn send_pending_snapshots(&self) {
        loop {
            let next = {
                let mut pending = self.snapshots.0.lock();
                if pending.depth > 0 || pending.sending || pending.snapshots.is_empty() {
                    return;
                }
                pending.sending = true;
                pending.snapshots.remove(0)
            };
            let mut sending = Sending {
                snapshots: &self.snapshots,
                unsent: Some(next),
            };
            for client in self.hub.clients() {
                let message = self
                    .snapshot_message(next, &client.selected_profile())
                    .await;
                self.send_to_client(&client, &message);
            }
            sending.unsent = None;
        }
    }

    fn invalidate(&self, snapshots: &[Snapshot]) {
        let mut pending = self.snapshots.0.lock();
        for snapshot in snapshots {
            if !pending.snapshots.contains(snapshot) {
                pending.snapshots.push(*snapshot);
            }
        }
    }

    async fn snapshot_message(&self, snapshot: Snapshot, profile_id: &str) -> Value {
        match snapshot {
            Snapshot::Sessions => {
                let sessions = self.sessions_for_broadcast(profile_id).await;
                if sessions.is_empty() {
                    json!({"event": "sessions_updated"})
                } else {
                    json!({"event": "sessions_updated", "sessions": sessions})
                }
            }
            Snapshot::TerminalBindings => {
                json!({"event": "terminal_bindings_updated", "terminal_bindings": self.bindings_for(profile_id).await})
            }
            Snapshot::Profiles => {
                json!({"event": "profiles_changed", "profiles": self.store.list_profiles().await.unwrap_or_default()})
            }
            Snapshot::Garden => {
                json!({"event": "garden_seeds_changed", "closed_counts": garden_closed_counts(), "order": null, "profile_id": profile_id, "seeds": [], "total": 0})
            }
        }
    }

    async fn bindings_for(&self, _profile_id: &str) -> Vec<crate::store::TerminalBinding> {
        self.store.terminal_bindings().await.unwrap_or_default()
    }

    pub fn session_for_broadcast(&self, session: &Session) -> Value {
        let mut wire = json!({
            "agent": session.agent, "directory": session.directory, "id": session.id, "kind": session.kind, "label": session.label, "last_seen": session.last_seen,
            "profile_id": session.profile_id, "state": session.state, "state_since": session.state_since, "state_updated_at": session.state_updated_at,
        });
        if let Some(at) = session
            .last_model_request_at
            .as_ref()
            .filter(|at| !at.is_empty())
        {
            wire["last_model_request_at"] = json!(at);
        }
        if let Some(steps) = &session.launch {
            wire["launch"] = json!({"cwd": session.directory, "steps": steps});
        }
        if let Some(exit) = &session.exit {
            wire["terminal_exit"] = json!(exit);
            wire["state_reason"] = json!("process_exited");
        }
        if session.state != "launching" {
            wire["title"] = json!(self.session_title(session));
        }
        wire
    }

    pub fn session_title(&self, session: &Session) -> String {
        std::path::Path::new(&session.directory)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    async fn sessions_for_broadcast(&self, profile_id: &str) -> Vec<Value> {
        let sessions = self.store.list().await.unwrap_or_default();
        sessions
            .iter()
            .filter(|session| session.profile_id == profile_id)
            .map(|session| self.session_for_broadcast(session))
            .collect()
    }

    pub async fn project(self: &Arc<Self>, event: BusEvent) {
        self.coalesce_snapshots(self.project_fact(event)).await;
    }

    async fn project_fact(&self, event: BusEvent) {
        let payload: Value = serde_json::from_str(&event.payload).unwrap_or_default();
        match event.name.as_str() {
            SESSION_REGISTERED => {
                self.broadcast_session("session_registered", &event.subject)
                    .await;
                self.invalidate(&[
                    Snapshot::Garden,
                    Snapshot::Sessions,
                    Snapshot::TerminalBindings,
                ]);
            }
            SESSION_LAUNCH_CHANGED
            | SESSION_TITLE_CHANGED
            | SESSION_TERMINAL_BUILD_CHANGED
            | SESSION_STATE_CHANGED => {
                self.broadcast_session("session_state_changed", &event.subject)
                    .await
            }
            SESSION_LIVE_CHANGED | SESSION_TERMINATED => self.invalidate(&[Snapshot::Sessions]),
            SESSION_CLOSED => {
                self.publish_to_profile(
                    payload["profile_id"].as_str().unwrap_or_default(),
                    &json!({"event": "session_closed", "session_ledger_entry": payload}),
                );
            }
            SESSION_UNREGISTERED => {
                self.publish_to_profile(
                    payload["profile_id"].as_str().unwrap_or_default(),
                    &json!({"event": "session_unregistered", "session": payload}),
                );
                self.invalidate(&[
                    Snapshot::Sessions,
                    Snapshot::TerminalBindings,
                    Snapshot::Garden,
                ]);
            }
            SESSION_PTY_EXITED => {
                let mut exited = json!({"event": "session_exited", "id": payload["terminal"], "session_id": event.subject, "exit_code": payload["exit_code"]});
                if payload["signal"]
                    .as_str()
                    .is_some_and(|signal| !signal.is_empty())
                {
                    exited["signal"] = payload["signal"].clone();
                }
                for client in self.hub.clients() {
                    self.send_to_client(&client, &exited);
                }
                self.invalidate(&[Snapshot::Sessions]);
            }
            SESSION_PTY_RESIZED => {
                let mut resized = payload;
                resized["event"] = json!("pty_resized");
                resized["id"] = json!(event.subject);
                for client in self.hub.clients() {
                    self.send_to_client(&client, &resized);
                }
            }
            PROFILE_ARRANGEMENT_CHANGED => {
                self.invalidate(&[Snapshot::Profiles, Snapshot::TerminalBindings]);
                if let Some(arrangement) = self.arrangement_message(&event.subject).await {
                    for client in self.hub.clients() {
                        if client.selected_profile() == event.subject {
                            self.deliver_arrangement(&client, &arrangement);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    async fn broadcast_session(&self, event: &str, id: &str) {
        if let Ok(Some(session)) = self.store.get(id).await {
            self.publish_to_profile(
                &session.profile_id,
                &json!({"event": event, "session": self.session_for_broadcast(&session)}),
            );
        }
    }

    async fn arrangement_message(&self, profile_id: &str) -> Option<Arrangement> {
        let (profile, desktops, seq): (Profile, Vec<Desktop>, i64) =
            match self.store.profile_arrangement_seq(profile_id).await {
                Ok(read) => read,
                Err(err) => {
                    self.logf(&format!("arrangement: reading profile {profile_id}: {err}"));
                    return None;
                }
            };
        let message = json!({"event": "profile_arrangement_changed", "profile": profile, "desktops": desktops});
        let print = Sha256::digest(message.to_string().as_bytes()).into();
        Some(Arrangement {
            message,
            seq,
            print,
        })
    }

    fn deliver_arrangement(&self, client: &Arc<WsClient>, arrangement: &Arrangement) {
        let mut known = client.arrangements.lock();
        if known.held > 0 {
            known.missed = true;
            return;
        }
        if arrangement.seq <= known.seq {
            return;
        }
        if arrangement.print == known.print {
            known.seq = arrangement.seq;
            return;
        }
        if self.send_outbound(client, Outbound::Text(arrangement.message.to_string())) {
            (known.print, known.seq) = (arrangement.print, arrangement.seq);
        }
    }

    pub async fn send_arrangement(&self, client: &Arc<WsClient>, request_id: &str) {
        let Some(mut arrangement) = self.arrangement_message(&client.selected_profile()).await
        else {
            return;
        };
        if !request_id.is_empty() {
            arrangement.message["request_id"] = json!(request_id);
        }
        let mut known = client.arrangements.lock();
        if arrangement.seq <= known.seq
            || (request_id.is_empty() && arrangement.print == known.print)
        {
            return;
        }
        if self.send_outbound(client, Outbound::Text(arrangement.message.to_string())) {
            (known.print, known.seq) = (arrangement.print, arrangement.seq);
        }
    }

    pub async fn holding_arrangements<T>(
        &self,
        client: &Arc<WsClient>,
        work: impl Future<Output = T>,
    ) -> T {
        client.arrangements.lock().held += 1;
        let holding = HoldingArrangements(client);
        let done = work.await;
        drop(holding);
        let missed = {
            let mut known = client.arrangements.lock();
            known.held == 0 && std::mem::take(&mut known.missed)
        };
        if missed {
            self.send_arrangement(client, "").await;
        }
        done
    }

    pub async fn send_initial_state(&self, client: &Arc<WsClient>) {
        self.coalesce_snapshots(self.send_first_screen(client))
            .await;
    }

    async fn send_first_screen(&self, client: &Arc<WsClient>) {
        let selected = client.selected_profile();
        let mut settings: Value =
            serde_json::from_str(include_str!("static/settings.json")).unwrap_or_default();
        settings["notebook.root.effective"] = json!(self.data_root.join("notebook"));
        let mut state = json!({
            "event": "initial_state", "protocol_version": attn_protocol::PROTOCOL_VERSION, "source_fingerprint": crate::buildinfo::SOURCE_FINGERPRINT,
            "home_build": self.home_build(), "home_name": self.store.machine_name, "daemon_instance_id": self.daemon_instance_id,
            "crew": [], "settings": settings, "garden_closed_counts": garden_closed_counts(), "seeds_total": 0, "selected_profile_id": selected,
            "profiles": self.store.list_profiles().await.unwrap_or_default(),
        });
        let sessions = self.sessions_for_broadcast(&selected).await;
        if !sessions.is_empty() {
            state["sessions"] = json!(sessions);
        }
        let bindings = self.bindings_for(&selected).await;
        if !bindings.is_empty() {
            state["terminal_bindings"] = json!(bindings);
        }
        pausepoint::at(pausepoints::DAEMON_INITIAL_STATE_BUILT).await;
        while let Some(arrangement) = self.arrangement_message(&selected).await {
            state["desktops"] = arrangement.message["desktops"].clone();
            let mut known = client.arrangements.lock();
            if arrangement.seq > known.seq {
                self.send_to_client(client, &state);
                known.seq = arrangement.seq;
                break;
            }
        }
        self.send_to_client(
            client,
            &json!({"event": "module_sources", "modules": [], "profile_id": selected}),
        );
        self.send_outbound(
            client,
            Outbound::Text(include_str!("static/harness_catalog.json").to_string()),
        );
        self.send_to_client(
            client,
            &json!({"event": "settings_updated", "profile_id": selected, "settings": settings}),
        );
    }
}
