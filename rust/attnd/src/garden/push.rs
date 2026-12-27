//! What each client holds of the garden, and what it is sent when the garden changes: only the seeds that differ.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use attn_foundation::setting::GARDEN_V2_ENABLED;
use attn_garden::garden::{COLLECTION_BEDS, COLLECTION_SEEDS, NAMESPACE, live_window};
use attn_protocol::{
    GardenBedsUpdatedMessage, GardenClosedCounts, GardenSeedsChangedMessage,
    GardenSeedsUpdatedMessage, Seed,
};
use sha2::{Digest, Sha256};
use tokio::sync::{Mutex, OwnedMutexGuard};

use super::read::GardenRead;
use crate::daemon::Daemon;
use crate::daemon::websocket::WsClient;

const SEEDS_UPDATED: &str = "garden_seeds_updated";
const SEEDS_CHANGED: &str = "garden_seeds_changed";
const BEDS_UPDATED: &str = "garden_beds_updated";

/// The garden as a client has it. Whoever sends a client seeds holds it from the choice of what to send until that is
/// queued, so what is noted here is what the client gets, in that order.
#[derive(Default)]
pub struct ClientGarden(Arc<Mutex<Option<Arc<Held>>>>);

struct Held {
    profile_id: String,
    order: Vec<String>,
    prints: HashMap<String, [u8; 32]>,
    total: i64,
    closed_counts: Option<GardenClosedCounts>,
}

/// The seeds that clients of a profile show, without their bodies.
struct Window {
    seeds: Vec<Seed>,
    held: Arc<Held>,
}

impl Held {
    fn unchanged(&self) -> GardenSeedsChangedMessage {
        GardenSeedsChangedMessage {
            event: SEEDS_CHANGED.into(),
            profile_id: self.profile_id.clone(),
            order: self.order.clone(),
            seeds: Vec::new(),
            total: self.total,
            closed_counts: self.closed_counts.clone(),
        }
    }
}

fn is_in(collection: &str, subject: &str) -> bool {
    let inside = subject.strip_prefix(NAMESPACE);
    let inside = inside.and_then(|rest| rest.strip_prefix('/')?.strip_prefix(collection));
    inside.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether a changed document or collection is one of the seeds.
pub fn is_seeds_fact(subject: &str) -> bool {
    is_in(COLLECTION_SEEDS, subject)
}

/// Whether a changed document or collection is one of the beds.
pub fn is_beds_fact(subject: &str) -> bool {
    is_in(COLLECTION_BEDS, subject)
}

pub fn is_garden_setting(key: &str) -> bool {
    key == GARDEN_V2_ENABLED.key
}

/// The garden for a client's first screen. The client holds it once `sent` is called, and until this is dropped nothing
/// else sends the client seeds.
pub struct FirstGarden {
    pub seeds: Vec<Seed>,
    pub total: i64,
    pub closed_counts: Option<GardenClosedCounts>,
    held: Arc<Held>,
    client: OwnedMutexGuard<Option<Arc<Held>>>,
}

impl FirstGarden {
    pub fn sent(mut self) {
        *self.client = Some(self.held);
    }
}

impl Daemon {
    /// The seeds that agents still work at, though they may be closed.
    pub async fn pinned_seeds(&self, read: &GardenRead) -> HashSet<String> {
        let dispatches = self.dispatches().await;
        let crowns = dispatches.crowns.iter();
        crowns
            .filter(|(session, seed)| {
                read.parties.is_open(session) && read.plots().seed(seed).is_some()
            })
            .map(|(_, seed)| seed.clone())
            .collect()
    }

    async fn garden_window(self: &Arc<Self>, profile: &str) -> Window {
        let mut held = Held {
            profile_id: profile.into(),
            order: Vec::new(),
            prints: HashMap::new(),
            total: 0,
            closed_counts: None,
        };
        let mut seeds = Vec::new();
        if !profile.is_empty() {
            match self.read_garden(profile).await {
                Ok(read) => {
                    let pinned = self.pinned_seeds(&read).await;
                    let live = live_window(read.seeds(), read.plots(), &pinned);
                    seeds = self.seeds_without_bodies(&read, &live).await;
                    held.total = read.seeds().len() as i64;
                    held.closed_counts = Some(read.closed_counts());
                }
                Err(err) if err.is_undeclared() => {}
                Err(err) => {
                    self.logf(&format!("garden: reading seeds for broadcast: {err}"));
                }
            }
        }
        for seed in &seeds {
            let data = serde_json::to_vec(seed).unwrap_or_else(|err| {
                self.logf(&format!("garden push: encoding seed {}: {err}", seed.id));
                Vec::new()
            });
            held.order.push(seed.id.clone());
            held.prints
                .insert(seed.id.clone(), Sha256::digest(&data).into());
        }
        Window {
            seeds,
            held: Arc::new(held),
        }
    }

    async fn whole_garden(&self, window: &Window) -> GardenSeedsUpdatedMessage {
        let mut seeds = window.seeds.clone();
        self.add_bodies(&mut seeds).await;
        GardenSeedsUpdatedMessage {
            event: SEEDS_UPDATED.into(),
            profile_id: window.held.profile_id.clone(),
            seeds,
            total: window.held.total,
            beds: self.beds_shown(&window.held.profile_id).await,
            closed_counts: window.held.closed_counts.clone(),
        }
    }

    async fn garden_changes(&self, window: &Window, held: &Held) -> GardenSeedsChangedMessage {
        let prints = &window.held.prints;
        let changed = window.seeds.iter();
        let changed = changed.filter(|seed| held.prints.get(&seed.id) != prints.get(&seed.id));
        let mut seeds: Vec<Seed> = changed.cloned().collect();
        self.add_bodies(&mut seeds).await;
        GardenSeedsChangedMessage {
            seeds,
            ..window.held.unchanged()
        }
    }

    pub async fn first_garden(self: &Arc<Self>, client: &WsClient) -> FirstGarden {
        let holding = client.garden.0.clone().lock_owned().await;
        let window = self.garden_window(&client.selected_profile()).await;
        let mut seeds = window.seeds;
        self.add_bodies(&mut seeds).await;
        FirstGarden {
            seeds,
            total: window.held.total,
            closed_counts: window.held.closed_counts.clone(),
            held: window.held,
            client: holding,
        }
    }

    /// Sends a client the whole garden of the profile that it shows.
    pub async fn send_whole_garden(self: &Arc<Self>, client: &Arc<WsClient>) {
        let mut held = client.garden.0.lock().await;
        let window = self.garden_window(&client.selected_profile()).await;
        let whole = self.whole_garden(&window).await;
        if self.send_to_client(client, &whole) {
            *held = Some(window.held);
        }
    }

    async fn send_garden_changes(&self, client: &Arc<WsClient>, window: &Window) {
        let mut held = client.garden.0.lock().await;
        let profile = &window.held.profile_id;
        if client.selected_profile() != *profile {
            return;
        }
        let known = held.as_ref().filter(|held| held.profile_id == *profile);
        let sent = match known {
            Some(known) => {
                let changes = self.garden_changes(window, known).await;
                self.send_to_client(client, &changes)
            }
            None => self.send_to_client(client, &self.whole_garden(window).await),
        };
        if sent {
            *held = Some(window.held.clone());
        }
    }

    async fn send_garden_unchanged(&self, client: &Arc<WsClient>) {
        let held = client.garden.0.lock().await;
        if let Some(held) = held.as_ref()
            && held.profile_id == client.selected_profile()
        {
            self.send_to_client(client, &held.unchanged());
        }
    }

    async fn send_garden_to_clients(self: &Arc<Self>) {
        let changed = self.garden.seeds_changed.swap(false, Ordering::AcqRel);
        let mut windows: HashMap<String, Window> = HashMap::new();
        #[expect(
            clippy::disallowed_methods,
            reason = "each client gets the garden of the profile it shows"
        )]
        let clients = self.hub.clients();
        for client in clients {
            if !changed {
                self.send_garden_unchanged(&client).await;
                continue;
            }
            let profile = client.selected_profile();
            if !windows.contains_key(&profile) {
                let window = self.garden_window(&profile).await;
                windows.insert(profile.clone(), window);
            }
            self.send_garden_changes(&client, &windows[&profile]).await;
        }
    }

    async fn queue_garden(self: &Arc<Self>) {
        let d = Arc::downgrade(self);
        let send = move || async move {
            if let Some(d) = d.upgrade() {
                d.send_garden_to_clients().await;
            }
        };
        self.snapshots.send(SEEDS_CHANGED, send).await;
    }

    /// Sends each client the seeds that differ from what it holds.
    pub async fn project_garden_seeds(self: &Arc<Self>) {
        if !self.hub.has_clients() {
            return;
        }
        self.garden.seeds_changed.store(true, Ordering::Release);
        self.queue_garden().await;
    }

    /// Tells each client that something happened in the garden, for those that read more than the seeds they hold.
    pub async fn project_garden_unchanged(self: &Arc<Self>) {
        if self.hub.has_clients() {
            self.queue_garden().await;
        }
    }

    async fn send_beds_to_clients(&self) {
        let mut shown: HashMap<String, GardenBedsUpdatedMessage> = HashMap::new();
        #[expect(
            clippy::disallowed_methods,
            reason = "each client gets the beds of the profile it shows"
        )]
        let clients = self.hub.clients();
        for client in clients {
            let profile = client.selected_profile();
            if profile.is_empty() {
                continue;
            }
            if !shown.contains_key(&profile) {
                let message = GardenBedsUpdatedMessage {
                    event: BEDS_UPDATED.into(),
                    profile_id: profile.clone(),
                    beds: self.beds_shown(&profile).await,
                };
                shown.insert(profile.clone(), message);
            }
            self.send_to_client(&client, &shown[&profile]);
        }
    }

    pub async fn project_garden_beds(self: &Arc<Self>) {
        if !self.hub.has_clients() {
            return;
        }
        let d = Arc::downgrade(self);
        let send = move || async move {
            if let Some(d) = d.upgrade() {
                d.send_beds_to_clients().await;
            }
        };
        self.snapshots.send(BEDS_UPDATED, send).await;
    }
}
