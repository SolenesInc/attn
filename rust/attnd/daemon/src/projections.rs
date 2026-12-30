use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::buildinfo;
use attn_garden::layouttree::{encode_layout, layout_empty};
use attn_garden::profiles;
use attn_protocol::{Desktop, DesktopPane, Profile, SettingsUpdatedMessage};
use attn_rt::pausepoint;
use attn_store::{ArrangementCursor, StoreError};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::facts::PROFILE_CREATED;
use crate::prelude::*;
use attnd_base::asks::drafts::DRAFTS_UPDATED;
use attnd_base::asks::projections::ASKS_UPDATED;
use attnd_base::crew::bot_commands::BOTS_UPDATED;
use attnd_base::crew::members::CREW_UPDATED_EVENT;
use attnd_base::daemon::facts::{PROFILE_ARRANGEMENT_CHANGED, PROFILE_DELETED, PROFILE_RENAMED};
use attnd_base::home::notifications::NOTIFICATIONS_UPDATED;
use attnd_base::home::vents::VENTS_UPDATED;
use attnd_base::pausepoints;
use attnd_base::phones::pairing::PHONES_UPDATED;
use attnd_base::phones::senders::SENDERS_UPDATED;
use attnd_base::sessions::adapter_commands::SHARED_CODEX_SNAPSHOT;
use attnd_base::sessions::projections::SESSIONS_UPDATED;
use attnd_base::terminals::bindings::TERMINAL_BINDINGS_UPDATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::{Arrangements, Outbound, Stages, WsClient};
use attnd_state::desktops_files::desktop_tile_content::DocumentTile;

const PROFILES_CHANGED: &str = "profiles_changed";

pub struct Arrangement {
    profile_id: String,
    message: Value,
    cursor: ArrangementCursor,
    print: [u8; 32],
    shown: Vec<DocumentTile>,
}

pub fn protocol_profile(profile: profiles::Profile) -> Profile {
    Profile {
        id: profile.id,
        name: profile.name,
        current_desktop_id: profile.current_desktop_id,
        revision: profile.revision,
        last_used_at: Some(profile.last_used_at).filter(|at| !at.is_empty()),
    }
}

pub fn register(f: &mut Features) {
    f.snapshot_for_all(PROFILES_CHANGED, profiles_of);
    f.first_screen(|d, _| profiles_of(d));
    f.projections
        .on([PROFILE_CREATED, PROFILE_RENAMED], |d, _| async move {
            d.project_snapshot(PROFILES_CHANGED).await;
        });
    f.projections.on([PROFILE_DELETED], |d, _| async move {
        d.project_snapshot(PROFILES_CHANGED).await;
        d.project_snapshot(TERMINAL_BINDINGS_UPDATED).await;
    });
    f.projections
        .on([PROFILE_ARRANGEMENT_CHANGED], |d, event| async move {
            d.project_snapshot(PROFILES_CHANGED).await;
            d.project_snapshot(TERMINAL_BINDINGS_UPDATED).await;
            let shows = |client: &Arc<WsClient>| client.selected_profile() == event.subject;
            #[expect(
                clippy::disallowed_methods,
                reason = "it reads which clients show the profile"
            )]
            let clients = d.hub.clients();
            if !clients.iter().any(shows) {
                return;
            }
            pausepoint::at(pausepoints::ARRANGEMENT_PROJECTION).await;
            if let Some(arrangement) = d.arrangement_message(&event.subject).await {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "only the clients that show the profile get its arrangement"
                )]
                let clients = d.hub.clients();
                for client in clients.iter().filter(|client| shows(client)) {
                    d.deliver_arrangement(client, &arrangement);
                }
            }
        });
}

async fn profiles_of(d: Arc<Daemon>) -> Result<Map<String, Value>, String> {
    let profiles = d.live_protocol_profiles().await;
    let profiles = profiles.map_err(|err| format!("profiles: {err}"))?;
    Ok(Map::from_iter([("profiles".into(), json!(profiles))]))
}

#[methods]
impl Daemon {
    /// Sends the snapshot that a feature registered under the event, once for each run of coalesced facts.
    pub async fn project_snapshot(self: &Arc<Self>, event: &'static str) {
        let d = Arc::downgrade(self);
        self.snapshots
            .send(event, move || {
                let d = d.upgrade();
                async move {
                    let Some(d) = d else { return };
                    let sent = match event {
                        SESSIONS_UPDATED => d.bus.in_order(d.send_snapshot(event)).await,
                        _ => d.send_snapshot(event).await,
                    };
                    if let Err(err) = sent {
                        d.logf(&format!("{event}: {err}"));
                    }
                }
            })
            .await;
    }

    /// None when the snapshot is not for a client that shows this profile.
    async fn snapshot_message(
        self: &Arc<Self>,
        event: &str,
        profile_id: &str,
    ) -> Result<Option<String>, String> {
        let fields = self.features.snapshot_fields(self, event, profile_id);
        Ok(fields.await?.map(|mut fields| {
            fields.insert("event".into(), json!(event));
            Value::Object(fields).to_string()
        }))
    }

    async fn send_snapshot(self: &Arc<Self>, event: &'static str) -> Result<(), String> {
        let mut built: HashMap<String, String> = HashMap::new();
        #[expect(
            clippy::disallowed_methods,
            reason = "each client gets the snapshot of the profile it shows"
        )]
        let clients = self.hub.clients();
        let reached = |client: &&Arc<WsClient>| self.features.snapshot_reaches(event, client);
        for client in clients.iter().filter(reached) {
            let profile_id = self.features.snapshot_scope(event, client);
            let message = match built.get(&profile_id) {
                Some(message) => message.clone(),
                None => {
                    let message = self.snapshot_message(event, &profile_id).await?;
                    let Some(message) = message else {
                        continue;
                    };
                    built.insert(profile_id, message.clone());
                    message
                }
            };
            match self.features.snapshot_is_only_news(event) {
                true => self.send_news(client, event, message),
                false => _ = self.send_outbound(client, Outbound::Text(message)),
            }
        }
        Ok(())
    }

    fn send_news(&self, client: &Arc<WsClient>, event: &'static str, message: String) {
        let print = Sha256::digest(message.as_bytes()).into();
        let mut told = client.told.lock();
        if told.get(event) != Some(&print) && self.send_outbound(client, Outbound::Text(message)) {
            told.insert(event, print);
        }
    }

    /// Whatever the client was told before may be newer or older than its first screen, so all of it is news again.
    fn queue_first_screen(&self, client: &Arc<WsClient>, screen: String) -> bool {
        let mut told = client.told.lock();
        told.clear();
        self.send_outbound(client, Outbound::Text(screen))
    }

    /// What a client shows of a profile beside its desktops, for one that changes to it.
    pub async fn send_profile_snapshots(self: &Arc<Self>, client: &Arc<WsClient>) {
        let profile_id = client.selected_profile();
        let send = async |event| {
            let scope = self.features.snapshot_scope(event, client);
            match self.snapshot_message(event, &scope).await {
                Ok(Some(message)) => {
                    self.send_outbound(client, Outbound::Text(message));
                }
                Ok(None) => {}
                Err(err) => self.logf(&format!("{event}: {err}")),
            }
        };
        self.bus.in_order(send(SESSIONS_UPDATED)).await;
        send(CREW_UPDATED_EVENT).await;
        let settings = SettingsUpdatedMessage {
            settings: Some(self.settings_snapshot(&profile_id).await),
            profile_id: Some(profile_id.clone()),
            ..SettingsUpdatedMessage::new()
        };
        self.send_to_client(client, &settings);
        send(TERMINAL_BINDINGS_UPDATED).await;
        self.send_whole_garden(client).await;
        for event in [
            ASKS_UPDATED,
            DRAFTS_UPDATED,
            SENDERS_UPDATED,
            PHONES_UPDATED,
            VENTS_UPDATED,
            BOTS_UPDATED,
            NOTIFICATIONS_UPDATED,
        ] {
            send(event).await;
        }
        self.send_home_paths(client, &profile_id).await;
        self.send_module_sources(client).await;
        if !profile_id.is_empty() {
            send(SHARED_CODEX_SNAPSHOT).await;
        }
    }

    pub async fn live_protocol_profiles(&self) -> Result<Vec<Profile>, StoreError> {
        let live = self.store.list_profiles(false).await?;
        Ok(live.into_iter().map(protocol_profile).collect())
    }

    pub fn protocol_desktop(&self, desktop: profiles::Desktop) -> Result<Desktop, String> {
        let panes = desktop.panes.into_iter().map(|pane| DesktopPane {
            pane_id: pane.pane_id,
            desktop_id: desktop.id.clone(),
            kind: pane.kind,
            session_id: pane.session_id,
            runtime_id: pane.runtime_id,
            title: pane.title,
        });
        Ok(Desktop {
            panes: panes.collect(),
            tree_json: match layout_empty(&desktop.tree) {
                true => String::new(),
                false => encode_layout(&self.wire_tree(desktop.tree))?,
            },
            id: desktop.id,
            profile_id: desktop.profile_id,
            name: desktop.name,
            kind: desktop.kind,
            order_key: desktop.order_key,
            active_pane_id: desktop.active_pane_id,
            revision: desktop.revision,
            shortcut_slot: Some(desktop.shortcut_slot).filter(|slot| *slot != 0),
            ephemeral: desktop.ephemeral.then_some(true),
            narrowest_cols: Some(desktop.narrowest_cols).filter(|cols| *cols != 0),
        })
    }

    async fn arrangement_message(&self, profile_id: &str) -> Option<Arrangement> {
        let read = async {
            let (profile, desktops, cursor) =
                self.store.for_profile(profile_id).arrangement_seq().await?;
            let shown = self.document_tiles_on_current_desktop(&profile, &desktops);
            let desktops = desktops
                .into_iter()
                .map(|desktop| self.protocol_desktop(desktop));
            let desktops = desktops.collect::<Result<Vec<_>, String>>()?;
            Ok::<_, StoreError>((protocol_profile(profile), desktops, cursor, shown))
        };
        let (profile, desktops, cursor, shown) = read
            .await
            .inspect_err(|err| {
                self.logf(&format!("arrangement: reading profile {profile_id}: {err}"))
            })
            .ok()?;
        let message = json!({"event": "profile_arrangement_changed", "profile": profile, "desktops": desktops});
        let mut printed = message.clone();
        if let Some(profile) = printed["profile"].as_object_mut() {
            profile.remove("last_used_at");
        }
        let print = Sha256::digest(printed.to_string().as_bytes()).into();
        Some(Arrangement {
            profile_id: profile.id,
            message,
            cursor,
            print,
            shown,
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
        let cursor = &arrangement.cursor;
        if cursor.seq <= known.cursor.seq || client.selected_profile() != arrangement.profile_id {
            return;
        }
        let moved = cursor.moves_since(&known.cursor);
        if request_id.is_empty() && moved.is_empty() && arrangement.print == known.print {
            known.cursor = cursor.clone();
            return;
        }
        let mut message = arrangement.message.clone();
        if !moved.is_empty() {
            message["moved_leaves"] = json!(moved);
        }
        if !request_id.is_empty() {
            message["request_id"] = json!(request_id);
        }
        if self.send_outbound(client, Outbound::Text(message.to_string())) {
            (known.print, known.cursor) = (arrangement.print, cursor.clone());
            if known.shown != arrangement.shown {
                known.shown.clone_from(&arrangement.shown);
                self.nudge_desktop_tile_content();
            }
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

    /// The stages are those of the hello that asks. A client that waited for recovery has none to tell of.
    pub async fn send_initial_state(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        stages: Option<&Stages>,
    ) {
        self.snapshots
            .coalesce(self.send_first_screen(client, stages))
            .await;
        self.nudge_desktop_tile_content();
        let d = self.clone();
        self.life.go("fetchPRDetailsOnConnect", async move {
            d.fetch_pr_details_on_connect().await;
        });
    }

    /// Builds the screen anew when another client's deletion moves this client off the profile meanwhile.
    async fn send_first_screen(self: &Arc<Self>, client: &Arc<WsClient>, stages: Option<&Stages>) {
        let finish = |stage| {
            if let Some(stages) = stages {
                stages.finish(stage);
            }
        };
        let (queued, sent, catalog) = 'built: loop {
            let selected = client.selected_profile();
            let moved = || client.selected_profile() != selected;
            let settings = self.settings_snapshot(&selected).await;
            let (mut state, sent) = self.features.first_screen_fields(self, client).await;
            for (field, value) in [
                ("event", json!("initial_state")),
                ("protocol_version", json!(attn_protocol::PROTOCOL_VERSION)),
                (
                    "source_fingerprint",
                    json!(buildinfo::get().source_fingerprint),
                ),
                ("home_build", json!(self.home_build())),
                ("home_name", json!(self.home_name)),
                ("home_machine_id", json!(self.store.machine_id())),
                ("daemon_instance_id", json!(self.daemon_instance_id)),
                ("settings", json!(settings)),
            ] {
                state.insert(field.into(), value);
            }
            let catalog = self.harness_catalog_message().await;
            pausepoint::at(pausepoints::DAEMON_INITIAL_STATE_BUILT).await;
            finish("build_initial_state");
            loop {
                let arrangement = self.arrangement_message(&selected).await;
                if moved() {
                    continue 'built;
                }
                let Some(arrangement) = arrangement else {
                    self.logf("initial state: the client starts on no profile");
                    self.select_profile(client, String::new()).await;
                    let encoded =
                        serde_json::to_string(&state).expect("a map of JSON values encodes");
                    break 'built (self.queue_first_screen(client, encoded), sent, catalog);
                };
                state.insert("selected_profile_id".into(), json!(selected));
                state.insert("desktops".into(), arrangement.message["desktops"].clone());
                finish("build_arrangement_and_garden");
                let encoded = serde_json::to_string(&state).expect("a map of JSON values encodes");
                finish("encode_initial_state");
                let mut known = client.arrangements.lock();
                if moved() {
                    continue 'built;
                }
                if arrangement.cursor.seq > known.cursor.seq {
                    (known.cursor, known.shown) = (arrangement.cursor, arrangement.shown);
                    let queued = self.queue_first_screen(client, encoded);
                    break 'built (queued, sent, catalog);
                }
            }
        };
        finish("enqueue_initial_state");
        if queued {
            sent.into_iter().for_each(|sent| sent());
        }
        self.send_module_sources(client).await;
        self.send_to_client(client, &catalog);
    }
}
