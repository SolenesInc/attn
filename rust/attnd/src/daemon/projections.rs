use std::sync::Arc;

use attn_rt::bus::Rules;
use attn_rt::pausepoint;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::Daemon;
use super::websocket::{Arrangements, Outbound, WsClient};
use crate::pausepoints;
use crate::store::{Desktop, Profile, Session};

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
pub const SESSION_RESPAWNED: &str = "session.respawned";
pub const SESSION_PTY_RESIZED: &str = "session.pty.resized";
pub const PROFILE_ARRANGEMENT_CHANGED: &str = "profile.arrangement.changed";

#[derive(Debug, Clone, Copy)]
enum Snapshot {
    Sessions,
    TerminalBindings,
    Profiles,
    Garden,
}

impl Snapshot {
    fn event(self) -> &'static str {
        match self {
            Snapshot::Sessions => "sessions_updated",
            Snapshot::TerminalBindings => "terminal_bindings_updated",
            Snapshot::Profiles => "profiles_changed",
            Snapshot::Garden => "garden_seeds_changed",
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
    profile_id: String,
    message: Value,
    seq: i64,
    print: [u8; 32],
}

fn garden_closed_counts() -> Value {
    json!({"all": {"harvested": 0, "withered": 0}, "automations": {"harvested": 0, "withered": 0}, "by_bed": [], "unassigned": {"harvested": 0, "withered": 0}})
}

/// What the app is told of a session's facts.
pub fn rules(rules: &mut Rules<Daemon>) {
    rules.on([SESSION_REGISTERED], |d, event| async move {
        d.broadcast_session("session_registered", &event.subject)
            .await;
        d.project_snapshot(Snapshot::Garden).await;
        d.project_snapshot(Snapshot::TerminalBindings).await;
    });
    rules.on(
        [
            SESSION_LAUNCH_CHANGED,
            SESSION_TITLE_CHANGED,
            SESSION_TERMINAL_BUILD_CHANGED,
            SESSION_STATE_CHANGED,
        ],
        |d, event| async move {
            d.broadcast_session("session_state_changed", &event.subject)
                .await
        },
    );
    rules.on([SESSION_TERMINATED], |d, _| async move {
        d.project_snapshot(Snapshot::Sessions).await
    });
    rules.on([SESSION_CLOSED], |d, event| async move {
        if let Some(entry) = d.decode_fact::<Value>(&event) {
            d.publish_to_profile(
                entry["profile_id"].as_str().unwrap_or_default(),
                &json!({"event": "session_closed", "session_ledger_entry": entry}),
            );
        }
        d.project_snapshot(Snapshot::TerminalBindings).await;
    });
    rules.on([SESSION_UNREGISTERED], |d, event| async move {
        if let Some(session) = d.decode_fact::<Value>(&event) {
            d.publish_to_profile(
                session["profile_id"].as_str().unwrap_or_default(),
                &json!({"event": "session_unregistered", "session": session}),
            );
        }
        d.project_snapshot(Snapshot::TerminalBindings).await;
        d.project_snapshot(Snapshot::Garden).await;
    });
    rules.on([SESSION_PTY_EXITED], |d, event| async move {
        let Some(exit) = d.decode_fact::<Value>(&event) else {
            return;
        };
        let terminal = exit["terminal"].as_str().filter(|id| !id.is_empty());
        let mut exited = json!({"event": "session_exited", "id": terminal.unwrap_or(&event.subject), "session_id": event.subject, "exit_code": exit["exit_code"]});
        if exit["signal"].as_str().is_some_and(|signal| !signal.is_empty()) {
            exited["signal"] = exit["signal"].clone();
        }
        d.publish_to_session_owner(&event.subject, &exited).await;
    });
    rules.on([SESSION_RESPAWNED], |d, event| async move {
        let respawn: Value = d.decode_fact(&event).unwrap_or_default();
        let terminal = respawn["terminal"].as_str().filter(|id| !id.is_empty());
        let respawned =
            json!({"event": "runtime_respawned", "id": terminal.unwrap_or(&event.subject)});
        d.publish_to_session_owner(&event.subject, &respawned).await;
    });
    rules.on([SESSION_PTY_RESIZED], |d, event| async move {
        let Some(mut resized) = d.decode_fact::<Value>(&event) else {
            return;
        };
        resized["event"] = json!("pty_resized");
        resized["id"] = json!(event.subject);
        let Some(session) = d.terminals.showing(&event.subject) else {
            return;
        };
        d.publish_to_session_owner(&session, &resized).await;
    });
    rules.on([PROFILE_ARRANGEMENT_CHANGED], |d, event| async move {
        d.project_snapshot(Snapshot::Profiles).await;
        d.project_snapshot(Snapshot::TerminalBindings).await;
        let shows = |client: &Arc<WsClient>| client.selected_profile() == event.subject;
        if !d.hub.clients().iter().any(shows) {
            return;
        }
        pausepoint::at(pausepoints::ARRANGEMENT_PROJECTION).await;
        if let Some(arrangement) = d.arrangement_message(&event.subject).await {
            for client in d.hub.clients().iter().filter(|client| shows(client)) {
                d.deliver_arrangement(client, &arrangement);
            }
        }
    });
}

impl Daemon {
    async fn project_snapshot(self: &Arc<Self>, snapshot: Snapshot) {
        let d = Arc::downgrade(self);
        self.snapshots
            .send(snapshot.event(), move || {
                let d = d.upgrade();
                async move {
                    if let Some(d) = d {
                        d.send_snapshot(snapshot).await;
                    }
                }
            })
            .await;
    }

    async fn send_snapshot(&self, snapshot: Snapshot) {
        for client in self.hub.clients() {
            let profile_id = client.selected_profile();
            match self.snapshot_message(snapshot, &profile_id).await {
                Ok(message) => self.send_to_client(&client, &message),
                Err(err) => return self.logf(&format!("{}: {err}", snapshot.event())),
            };
        }
    }

    async fn snapshot_message(
        &self,
        snapshot: Snapshot,
        profile_id: &str,
    ) -> crate::store::Result<Value> {
        Ok(match snapshot {
            Snapshot::Sessions => {
                let sessions = self.sessions_for_broadcast(profile_id).await?;
                if sessions.is_empty() {
                    json!({"event": "sessions_updated"})
                } else {
                    json!({"event": "sessions_updated", "sessions": sessions})
                }
            }
            Snapshot::TerminalBindings => {
                json!({"event": "terminal_bindings_updated", "terminal_bindings": self.store.terminal_bindings().await?})
            }
            Snapshot::Profiles => {
                json!({"event": "profiles_changed", "profiles": self.store.list_profiles().await?})
            }
            Snapshot::Garden => {
                json!({"event": "garden_seeds_changed", "closed_counts": garden_closed_counts(), "order": null, "profile_id": profile_id, "seeds": [], "total": 0})
            }
        })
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
        } else {
            let reason = self.session_monitors.reason(&session.id, &session.state);
            if !reason.is_empty() {
                wire["state_reason"] = json!(reason);
            }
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

    async fn sessions_for_broadcast(&self, profile_id: &str) -> crate::store::Result<Vec<Value>> {
        let sessions = self.store.list().await?;
        Ok(sessions
            .iter()
            .filter(|session| session.profile_id == profile_id)
            .map(|session| self.session_for_broadcast(session))
            .collect())
    }

    async fn publish_to_session_owner(&self, session: &str, message: &Value) {
        match self.store.session_profile_id(session).await {
            Ok(owner) => self.publish_to_profile(&owner.unwrap_or_default(), message),
            Err(err) => self.logf(&format!("the profile of session {session}: {err}")),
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
        let mut printed = message.clone();
        if let Some(profile) = printed["profile"].as_object_mut() {
            profile.remove("last_used_at");
        }
        let print = Sha256::digest(printed.to_string().as_bytes()).into();
        Some(Arrangement {
            profile_id: profile.id,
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
        self.deliver_arrangement_locked(client, &mut known, arrangement, "");
    }

    fn deliver_arrangement_locked(
        &self,
        client: &Arc<WsClient>,
        known: &mut Arrangements,
        arrangement: &Arrangement,
        request_id: &str,
    ) {
        if arrangement.seq <= known.seq || client.selected_profile() != arrangement.profile_id {
            return;
        }
        let payload = if !request_id.is_empty() {
            let mut answer = arrangement.message.clone();
            answer["request_id"] = json!(request_id);
            answer.to_string()
        } else if arrangement.print == known.print {
            known.seq = arrangement.seq;
            return;
        } else {
            arrangement.message.to_string()
        };
        if self.send_outbound(client, Outbound::Text(payload)) {
            (known.print, known.seq) = (arrangement.print, arrangement.seq);
        }
    }

    pub async fn send_arrangement(&self, client: &Arc<WsClient>, request_id: &str) {
        let profile_id = client.selected_profile();
        if profile_id.is_empty() {
            return;
        }
        let Some(arrangement) = self.arrangement_message(&profile_id).await else {
            return;
        };
        let mut known = client.arrangements.lock();
        self.deliver_arrangement_locked(client, &mut known, &arrangement, request_id);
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

    pub async fn send_initial_state(self: &Arc<Self>, client: &Arc<WsClient>) {
        self.snapshots
            .coalesce(self.send_first_screen(client))
            .await;
    }

    async fn send_first_screen(self: &Arc<Self>, client: &Arc<WsClient>) {
        let selected = client.selected_profile();
        let mut settings: Value =
            serde_json::from_str(include_str!("static/settings.json")).unwrap_or_default();
        settings["notebook.root.effective"] = json!(self.data_root.join("notebook"));
        let mut state = json!({
            "event": "initial_state", "protocol_version": attn_protocol::PROTOCOL_VERSION, "source_fingerprint": attn_foundation::buildinfo::get().source_fingerprint,
            "home_build": self.home_build(), "home_name": self.store.machine_name, "daemon_instance_id": self.daemon_instance_id,
            "crew": [], "settings": settings, "garden_closed_counts": garden_closed_counts(), "seeds_total": 0,
        });
        for (snapshot, field) in [
            (Snapshot::Profiles, "profiles"),
            (Snapshot::Sessions, "sessions"),
            (Snapshot::TerminalBindings, "terminal_bindings"),
        ] {
            match self.snapshot_message(snapshot, &selected).await {
                Ok(message) => {
                    if message[field]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
                    {
                        state[field] = message[field].clone();
                    }
                }
                Err(err) => self.logf(&format!("initial state: {field}: {err}")),
            }
        }
        pausepoint::at(pausepoints::DAEMON_INITIAL_STATE_BUILT).await;
        loop {
            let Some(arrangement) = self.arrangement_message(&selected).await else {
                self.logf("initial state: the client starts on no profile");
                self.select_profile(client, String::new()).await;
                self.send_to_client(client, &state);
                break;
            };
            state["selected_profile_id"] = json!(selected);
            state["desktops"] = arrangement.message["desktops"].clone();
            let mut known = client.arrangements.lock();
            if arrangement.seq > known.seq {
                self.send_to_client(client, &state);
                known.seq = arrangement.seq;
                break;
            }
        }
        let selected = client.selected_profile();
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
