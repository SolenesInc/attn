//! What each client holds of the garden, and what it is sent when the garden changes: only the seeds that differ.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use attn_garden::garden::live_window;
use attn_protocol::{
    GardenBedsUpdatedMessage, GardenClosedCounts, GardenSeedsChangedMessage,
    GardenSeedsUpdatedMessage, Seed,
};
use sha2::{Digest, Sha256};
use tokio::sync::OwnedMutexGuard;

use crate::prelude::*;
use attnd_base::garden::read::GardenRead;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::garden::push::Held;

const SEEDS_UPDATED: &str = "garden_seeds_updated";

const SEEDS_CHANGED: &str = "garden_seeds_changed";

const BEDS_UPDATED: &str = "garden_beds_updated";

/// The seeds that clients of a profile show, without their bodies.
pub struct Window {
    seeds: Vec<Seed>,
    held: Arc<Held>,
}

#[methods]
impl Held {
    fn unchanged(&self, touched: Option<&BTreeSet<String>>) -> GardenSeedsChangedMessage {
        GardenSeedsChangedMessage {
            event: SEEDS_CHANGED.into(),
            profile_id: self.profile_id.clone(),
            order: self.order.clone(),
            seeds: Vec::new(),
            total: self.total,
            closed_counts: self.closed_counts.clone(),
            touched: touched.map(|touched| touched.iter().cloned().collect()),
        }
    }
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

#[methods]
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

    async fn garden_changes(
        &self,
        window: &Window,
        held: &Held,
        touched: Option<&BTreeSet<String>>,
    ) -> GardenSeedsChangedMessage {
        let prints = &window.held.prints;
        let changed = window.seeds.iter();
        let changed = changed.filter(|seed| held.prints.get(&seed.id) != prints.get(&seed.id));
        let mut seeds: Vec<Seed> = changed.cloned().collect();
        self.add_bodies(&mut seeds).await;
        GardenSeedsChangedMessage {
            seeds,
            ..window.held.unchanged(touched)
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

    async fn send_garden_changes(
        &self,
        client: &Arc<WsClient>,
        window: &Window,
        touched: Option<&BTreeSet<String>>,
    ) {
        let mut held = client.garden.0.lock().await;
        let profile = &window.held.profile_id;
        if client.selected_profile() != *profile {
            return;
        }
        let known = held.as_ref().filter(|held| held.profile_id == *profile);
        let sent = match known {
            Some(known) => {
                let changes = self.garden_changes(window, known, touched).await;
                self.send_to_client(client, &changes)
            }
            None => self.send_to_client(client, &self.whole_garden(window).await),
        };
        if sent {
            *held = Some(window.held.clone());
        }
    }

    async fn send_garden_unchanged(
        &self,
        client: &Arc<WsClient>,
        touched: &HashMap<String, BTreeSet<String>>,
    ) {
        let held = client.garden.0.lock().await;
        if let Some(held) = held.as_ref()
            && held.profile_id == client.selected_profile()
        {
            let touched = touched.get(&held.profile_id);
            self.send_to_client(client, &held.unchanged(touched));
        }
    }

    async fn send_garden_to_clients(self: &Arc<Self>) {
        let touched = std::mem::take(&mut *self.garden.touched.lock());
        let changed = self.garden.seeds_changed.swap(false, Ordering::AcqRel);
        let mut windows: HashMap<String, Window> = HashMap::new();
        #[expect(
            clippy::disallowed_methods,
            reason = "each client gets the garden of the profile it shows"
        )]
        let clients = self.hub.clients();
        for client in clients {
            if !changed {
                self.send_garden_unchanged(&client, &touched).await;
                continue;
            }
            let profile = client.selected_profile();
            if !windows.contains_key(&profile) {
                let window = self.garden_window(&profile).await;
                windows.insert(profile.clone(), window);
            }
            self.send_garden_changes(&client, &windows[&profile], touched.get(&profile))
                .await;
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

    /// Tells each client that something happened to a seed, for those that read more than the seeds they hold.
    pub async fn project_garden_touched(self: &Arc<Self>, seed: &str) {
        if !self.hub.has_clients() {
            return;
        }
        match self.read_seed(seed).await {
            Ok((read, _)) => {
                let mut touched = self.garden.touched.lock();
                let touched = touched.entry(read.profile_id).or_default();
                touched.insert(read.id);
            }
            Err(err) => self.logf(&format!("garden push: reading seed {seed}: {err}")),
        }
        self.queue_garden().await;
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
