use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use attn_client::{Commands, Facts, Reply, TileKey};
use rune::OwnedIcon;

use crate::keymap::Keymap;
use crate::{Update, UpdateIf, WallClock};

pub type DeliverIf = Arc<dyn Fn(UpdateIf) + Send + Sync>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AppFocusState {
    #[default]
    Unknown,
    Focused,
    Blurred,
}

#[derive(Default)]
pub(crate) struct AudioFocus {
    main: Option<bool>,
    tiles: HashSet<String>,
    seen_tile_event: bool,
}

impl AudioFocus {
    pub(crate) fn set_main(&mut self, focused: bool) {
        self.main = Some(focused);
    }

    pub(crate) fn set_tile(&mut self, key: &str, focused: bool) {
        self.seen_tile_event = true;
        if focused {
            self.tiles.insert(key.to_owned());
        } else {
            self.tiles.remove(key);
        }
    }

    pub(crate) fn remove_tile(&mut self, key: &str) {
        self.tiles.remove(key);
    }

    pub(crate) fn state(&self) -> AppFocusState {
        if self.main == Some(true) || !self.tiles.is_empty() {
            AppFocusState::Focused
        } else if self.main == Some(false) || self.seen_tile_event {
            AppFocusState::Blurred
        } else {
            AppFocusState::Unknown
        }
    }
}

#[derive(Default)]
struct SharedLogos {
    cache_dir: Option<PathBuf>,
    icons: HashMap<String, OwnedIcon>,
}

#[derive(Default)]
pub(crate) struct SharedArtifacts {
    pub(crate) feeds: crate::artifact::feeds::Feeds,
    pub(crate) tiles: HashMap<TileKey, crate::artifact::Shown>,
    pub(crate) kept: crate::artifact::tile::Kept,
    pub(crate) asks_wanted: HashSet<String>,
    pub(crate) revision: u64,
}

struct WindowEntry {
    deliver: DeliverIf,
    assigned: Option<(String, String)>,
}

#[derive(Default)]
struct WindowHub {
    main: Option<DeliverIf>,
    windows: HashMap<String, WindowEntry>,
    request_owners: HashMap<String, String>,
}

#[derive(Default)]
pub(crate) struct SharedNotebook {
    pub(crate) last_path: Option<String>,
    pub(crate) landing: BTreeMap<String, usize>,
    pub(crate) tile_owners: BTreeMap<String, (String, String)>,
    pub(crate) rereads: Vec<crate::notebook::SharedReread>,
    pub(crate) settled: Vec<crate::notebook::SharedSettled>,
    pub(crate) stopped_live: Vec<crate::notebook::SharedStoppedLive>,
    pub(crate) revision: u64,
}

#[derive(Clone, Debug)]
pub(crate) struct SharedDraftEntry {
    pub(crate) marks: Vec<attn_protocol::MarkdownAnnotation>,
    pub(crate) synced: Vec<attn_protocol::MarkdownAnnotation>,
    pub(crate) generation: i64,
    pub(crate) hydrated: bool,
    pub(crate) revision: u64,
}

#[derive(Default)]
pub(crate) struct SharedDrafts {
    pub(crate) profile: String,
    pub(crate) by_uri: HashMap<String, SharedDraftEntry>,
    pub(crate) revision: u64,
}

#[derive(Default)]
pub(crate) struct SharedReadings {
    pub(crate) folds: HashMap<String, BTreeMap<usize, bool>>,
    pub(crate) revision: u64,
}

#[derive(Default)]
pub(crate) struct SharedViews {
    pub(crate) tiles: HashMap<TileKey, crate::view::TileState>,
    pub(crate) refusals: HashMap<TileKey, String>,
    pub(crate) revision: u64,
}

#[derive(Default)]
pub(crate) struct SharedGarden {
    pub(crate) profile: String,
    pub(crate) readings: HashMap<String, crate::garden::Reading>,
    pub(crate) folds: HashSet<String>,
    pub(crate) revision: u64,
}

#[derive(Default)]
pub struct AppStore {
    facts: RwLock<Arc<Facts>>,
    keymap: RwLock<Arc<Keymap>>,
    links: RwLock<(Commands, Commands)>,
    wall: RwLock<WallClock>,
    domain_rev: AtomicU64,
    logos: Mutex<SharedLogos>,
    audio_focus: Arc<Mutex<AudioFocus>>,
    instance: Mutex<String>,
    debug_dir: Mutex<Option<PathBuf>>,
    frame_cost: Mutex<crate::scripts::FrameCost>,
    pub(crate) artifacts: Mutex<SharedArtifacts>,
    pub(crate) browser: Mutex<crate::browser::SharedBrowser>,
    pub(crate) notebook: Mutex<SharedNotebook>,
    pub(crate) drafts: Mutex<SharedDrafts>,
    pub(crate) readings: Mutex<SharedReadings>,
    pub(crate) views: Mutex<SharedViews>,
    pub(crate) garden: Mutex<SharedGarden>,
    hub: Mutex<WindowHub>,
    last_window_showing: Mutex<HashMap<TileKey, Option<String>>>,
}

impl AppStore {
    pub fn for_instance(instance: impl Into<String>) -> Self {
        Self {
            instance: Mutex::new(instance.into()),
            ..Self::default()
        }
    }

    pub(crate) fn set_runtime(&self, links: (Commands, Commands), wall: WallClock) {
        *self.links.write().unwrap() = links;
        *self.wall.write().unwrap() = wall;
    }

    pub(crate) fn links(&self) -> (Commands, Commands) {
        self.links.read().unwrap().clone()
    }

    pub(crate) fn wall(&self) -> WallClock {
        self.wall.read().unwrap().clone()
    }

    pub(crate) fn publish_snapshot(&self, facts: Arc<Facts>, keymap: Option<Arc<Keymap>>) {
        *self.facts.write().unwrap() = facts;
        if let Some(keymap) = keymap {
            *self.keymap.write().unwrap() = keymap;
        }
    }

    pub(crate) fn facts(&self) -> Arc<Facts> {
        self.facts.read().unwrap().clone()
    }

    pub(crate) fn keymap(&self) -> Arc<Keymap> {
        self.keymap.read().unwrap().clone()
    }

    pub(crate) fn notify_pop_outs_snapshot(&self) {
        self.wake_pop_outs_for(|| Box::new(crate::sync_tile_window_snapshot));
    }

    pub(crate) fn notify_window(&self, desktop: &str, tile: &str, update: UpdateIf) -> bool {
        let deliver = {
            let hub = self.hub.lock().unwrap();
            hub.windows
                .values()
                .find(|entry| {
                    entry
                        .assigned
                        .as_ref()
                        .is_some_and(|(d, t)| d == desktop && t == tile)
                })
                .map(|entry| entry.deliver.clone())
        };
        let Some(deliver) = deliver else {
            return false;
        };
        deliver(update);
        true
    }

    pub(crate) fn wake_main(&self) {
        self.wake_main_for(Box::new(|_, _| true));
    }

    pub(crate) fn wake_peers(&self, sender: Option<&str>) {
        if sender.is_some() {
            self.wake_main();
        }
        let targets: Vec<DeliverIf> = {
            let hub = self.hub.lock().unwrap();
            hub.windows
                .iter()
                .filter(|(key, entry)| entry.assigned.is_some() && Some(key.as_str()) != sender)
                .map(|(_, entry)| entry.deliver.clone())
                .collect()
        };
        for deliver in targets {
            deliver(Box::new(|_, _| true));
        }
    }

    pub(crate) fn wake_all(&self) {
        self.wake_main();
        self.wake_pop_outs_for(|| Box::new(|_, _| true));
    }

    pub(crate) fn waker(self: &Arc<Self>) -> rune::Waker {
        let shared = Arc::clone(self);
        Arc::new(move || shared.wake_all())
    }

    pub fn register_main(&self, deliver: DeliverIf) {
        self.hub.lock().unwrap().main = Some(deliver);
    }

    pub(crate) fn register_pop_out(
        &self,
        key: String,
        desktop: String,
        tile: String,
        deliver: DeliverIf,
    ) {
        self.hub.lock().unwrap().windows.insert(
            key,
            WindowEntry {
                deliver,
                assigned: Some((desktop, tile)),
            },
        );
    }

    pub(crate) fn set_pop_out_target(&self, key: &str, target: Option<(String, String)>) {
        if let Some(entry) = self.hub.lock().unwrap().windows.get_mut(key) {
            entry.assigned = target;
        }
    }

    pub(crate) fn to_main(&self, update: Update) -> bool {
        let deliver = self.hub.lock().unwrap().main.clone();
        let Some(deliver) = deliver else {
            return false;
        };
        deliver(Box::new(move |state, tx| {
            update(state, tx);
            true
        }));
        true
    }

    pub(crate) fn wake_main_for(&self, update: UpdateIf) {
        let deliver = self.hub.lock().unwrap().main.clone();
        if let Some(deliver) = deliver {
            deliver(update);
        }
    }

    pub(crate) fn wake_pop_outs_for(&self, make: impl Fn() -> UpdateIf) {
        let targets: Vec<DeliverIf> = {
            let hub = self.hub.lock().unwrap();
            hub.windows
                .values()
                .filter(|entry| entry.assigned.is_some())
                .map(|entry| entry.deliver.clone())
                .collect()
        };
        for deliver in targets {
            deliver(make());
        }
    }

    pub(crate) fn report_tile(
        &self,
        tile: &TileKey,
        window: Option<&str>,
        runs: bool,
        send: impl FnOnce(),
    ) {
        let mut last_showing = self.last_window_showing.lock().unwrap();
        if runs {
            last_showing.insert(tile.clone(), window.map(str::to_owned));
        } else if (last_showing.get(tile)).is_some_and(|other| other.as_deref() != window) {
            return;
        } else {
            last_showing.remove(tile);
        }
        send();
    }

    pub(crate) fn claim_request(&self, request_id: &str, window_key: &str) {
        if request_id.is_empty() {
            return;
        }
        self.hub
            .lock()
            .unwrap()
            .request_owners
            .insert(request_id.to_owned(), window_key.to_owned());
    }

    pub(crate) fn route_reply(&self, reply: Reply) {
        let owned = if !reply.request_id.is_empty() {
            let mut hub = self.hub.lock().unwrap();
            hub.request_owners
                .remove(&reply.request_id)
                .and_then(|key| hub.windows.get(&key).map(|entry| entry.deliver.clone()))
        } else {
            None
        };
        if let Some(deliver) = owned {
            deliver(reply_update(reply));
            return;
        }
        let broadcast_live_doc =
            reply.request_id == attn_client::LIVE_DOC_ID && reply.event == "doc_collab_changed";
        let (main, pop_outs) = {
            let hub = self.hub.lock().unwrap();
            let pop_outs: Vec<DeliverIf> = if broadcast_live_doc {
                hub.windows
                    .values()
                    .map(|entry| entry.deliver.clone())
                    .collect()
            } else {
                Vec::new()
            };
            (hub.main.clone(), pop_outs)
        };
        for deliver in pop_outs {
            let reply = reply.clone();
            deliver(Box::new(move |state, _| {
                crate::requests::receive(state, vec![reply]);
                true
            }));
        }
        if let Some(main) = main {
            main(reply_update(reply));
        }
    }

    pub(crate) fn deliver_unclaimed_to_pop_outs(&self, replies: Vec<Reply>) {
        if replies.is_empty() {
            return;
        }
        let targets: Vec<DeliverIf> = {
            let hub = self.hub.lock().unwrap();
            hub.windows
                .values()
                .map(|entry| entry.deliver.clone())
                .collect()
        };
        for deliver in targets {
            let replies = replies.clone();
            deliver(Box::new(move |state, tx| {
                let mut shown = false;
                let mut waiting = Vec::new();
                for reply in replies {
                    match crate::machines::receive(state, &reply, tx) {
                        Some(changed) => shown |= changed,
                        None if crate::machines::reading(&reply) => {}
                        None => waiting.push(reply),
                    }
                }
                let answers = !waiting.is_empty();
                crate::requests::receive(state, waiting);
                shown || answers
            }));
        }
    }

    pub(crate) fn set_logo_cache_dir(&self, dir: PathBuf) {
        self.logos.lock().unwrap().cache_dir = Some(dir);
    }

    pub(crate) fn logo_cache_dir(&self) -> Option<PathBuf> {
        self.logos.lock().unwrap().cache_dir.clone()
    }

    pub(crate) fn cached_logo(&self, hash: &str) -> Option<OwnedIcon> {
        self.logos.lock().unwrap().icons.get(hash).cloned()
    }

    pub(crate) fn cache_logo(&self, hash: String, icon: OwnedIcon) {
        self.logos.lock().unwrap().icons.insert(hash, icon);
    }

    pub(crate) fn audio_focus(&self) -> Arc<Mutex<AudioFocus>> {
        self.audio_focus.clone()
    }

    pub(crate) fn set_main_focus(&self, focused: bool) {
        self.audio_focus.lock().unwrap().set_main(focused);
    }

    pub(crate) fn set_tile_focus(&self, key: &str, focused: bool) {
        self.audio_focus.lock().unwrap().set_tile(key, focused);
    }

    pub(crate) fn remove_tile_focus(&self, key: &str) {
        self.audio_focus.lock().unwrap().remove_tile(key);
    }

    pub(crate) fn set_instance(&self, instance: &str) {
        if !instance.is_empty() {
            *self.instance.lock().unwrap() = instance.to_owned();
        }
    }

    pub(crate) fn instance(&self) -> String {
        self.instance.lock().unwrap().clone()
    }

    pub(crate) fn set_debug_dir(&self, dir: PathBuf) {
        *self.debug_dir.lock().unwrap() = Some(dir);
    }

    pub(crate) fn debug_dir(&self) -> Option<PathBuf> {
        self.debug_dir.lock().unwrap().clone()
    }

    pub(crate) fn set_frame_cost(&self, cost: crate::scripts::FrameCost) {
        *self.frame_cost.lock().unwrap() = cost;
    }

    pub(crate) fn frame_cost(&self) -> crate::scripts::FrameCost {
        self.frame_cost.lock().unwrap().clone()
    }

    pub(crate) fn start_artifact_feeds(self: &Arc<Self>) {
        let wake = self.waker();
        self.artifacts.lock().unwrap().feeds.start_once(wake);
    }

    pub(crate) fn artifact_feeds_reconnected(&self) {
        self.artifacts.lock().unwrap().feeds.reconnected();
    }

    pub(crate) fn mark_artifact_feeds_dirty(&self) {
        self.artifacts.lock().unwrap().feeds.mark_dirty();
    }

    pub(crate) fn artifact_feed(&self, id: &str) -> Option<crate::artifact::feeds::FeedInfo> {
        self.artifacts.lock().unwrap().feeds.info(id)
    }

    pub(crate) fn artifact_name(&self, id: &str) -> Option<String> {
        self.artifacts
            .lock()
            .unwrap()
            .feeds
            .of(id)
            .and_then(|feed| feed.name.clone())
    }

    pub(crate) fn artifact_revision(&self) -> u64 {
        self.artifacts.lock().unwrap().revision
    }

    pub(crate) fn artifacts_needs_poll(
        &self,
        facts: &Facts,
        daemon: Option<&str>,
        asks_has_artifacts: Option<bool>,
    ) -> bool {
        let enabled = crate::setting::on(&facts.settings, crate::artifact::SETTING);
        let artifacts = self.artifacts.lock().unwrap();
        artifacts.feeds.needs_poll(enabled, daemon)
            || !artifacts.kept.matches(facts)
            || asks_has_artifacts.is_some_and(|has| has != !artifacts.asks_wanted.is_empty())
    }

    pub(crate) fn browser_revision(&self) -> u64 {
        self.browser.lock().unwrap().revision
    }

    pub(crate) fn notebook_has_pending(&self) -> bool {
        let notebook = self.notebook.lock().unwrap();
        !notebook.rereads.is_empty()
            || !notebook.settled.is_empty()
            || !notebook.stopped_live.is_empty()
            || !notebook.landing.is_empty()
    }

    pub(crate) fn domain_rev(&self) -> u64 {
        self.domain_rev.load(Ordering::Relaxed)
    }

    fn bump_domain_rev(&self) {
        self.domain_rev.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn publish_draft(
        &self,
        profile: &str,
        uri: String,
        mut entry: SharedDraftEntry,
        sender: Option<&str>,
    ) -> u64 {
        let rev = {
            let mut drafts = self.drafts.lock().unwrap();
            if drafts.profile != profile {
                drafts.profile = profile.to_owned();
                drafts.by_uri.clear();
            }
            drafts.revision += 1;
            entry.revision = drafts.revision;
            drafts.by_uri.insert(uri, entry);
            drafts.revision
        };
        self.bump_domain_rev();
        self.wake_peers(sender);
        rev
    }

    pub(crate) fn sync_drafts_profile(&self, profile: &str) {
        let changed = {
            let mut drafts = self.drafts.lock().unwrap();
            if drafts.profile == profile {
                false
            } else {
                drafts.profile = profile.to_owned();
                drafts.by_uri.clear();
                drafts.revision += 1;
                true
            }
        };
        if changed {
            self.bump_domain_rev();
        }
    }

    pub(crate) fn retain_drafts(&self, profile: &str, keep: &HashSet<String>) {
        let changed = {
            let mut drafts = self.drafts.lock().unwrap();
            if drafts.profile != profile {
                drafts.profile = profile.to_owned();
                drafts.by_uri.clear();
                drafts.revision += 1;
                true
            } else {
                let before = drafts.by_uri.len();
                drafts.by_uri.retain(|uri, _| keep.contains(uri));
                if drafts.by_uri.len() != before {
                    drafts.revision += 1;
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            self.bump_domain_rev();
        }
    }

    pub(crate) fn publish_reading_fold(
        &self,
        view: String,
        at: usize,
        open: bool,
        sender: Option<&str>,
    ) {
        {
            let mut readings = self.readings.lock().unwrap();
            readings.folds.entry(view).or_default().insert(at, open);
            readings.revision += 1;
        }
        self.bump_domain_rev();
        self.wake_peers(sender);
    }

    pub(crate) fn publish_view_tile(
        &self,
        place: TileKey,
        tile: crate::view::TileState,
        sender: Option<&str>,
    ) {
        {
            let mut views = self.views.lock().unwrap();
            views.tiles.insert(place, tile);
            views.revision += 1;
        }
        self.bump_domain_rev();
        self.wake_peers(sender);
    }

    pub(crate) fn publish_view_refusal(
        &self,
        place: TileKey,
        why: Option<String>,
        sender: Option<&str>,
    ) {
        let changed = {
            let mut views = self.views.lock().unwrap();
            let changed = match why {
                Some(why) => views.refusals.insert(place, why.clone()) != Some(why),
                None => views.refusals.remove(&place).is_some(),
            };
            if changed {
                views.revision += 1;
            }
            changed
        };
        if changed {
            self.bump_domain_rev();
            self.wake_peers(sender);
        }
    }

    pub(crate) fn follow_view_moves(&self, moves: &[(TileKey, TileKey)]) {
        if moves.is_empty() {
            return;
        }
        {
            let mut views = self.views.lock().unwrap();
            let moved_tiles: Vec<(TileKey, crate::view::TileState)> = moves
                .iter()
                .filter_map(|(from, to)| views.tiles.remove(from).map(|v| (to.clone(), v)))
                .collect();
            views.tiles.extend(moved_tiles);
            let moved_refusals: Vec<(TileKey, String)> = moves
                .iter()
                .filter_map(|(from, to)| views.refusals.remove(from).map(|v| (to.clone(), v)))
                .collect();
            views.refusals.extend(moved_refusals);
            views.revision += 1;
        }
        self.bump_domain_rev();
    }

    pub(crate) fn keep_only_views(&self, places: &HashSet<TileKey>) {
        let changed = {
            let mut views = self.views.lock().unwrap();
            let before_tiles = views.tiles.len();
            let before_refusals = views.refusals.len();
            views.tiles.retain(|place, _| places.contains(place));
            views.refusals.retain(|place, _| places.contains(place));
            let changed =
                views.tiles.len() != before_tiles || views.refusals.len() != before_refusals;
            if changed {
                views.revision += 1;
            }
            changed
        };
        if changed {
            self.bump_domain_rev();
        }
    }

    pub(crate) fn publish_garden_reading(
        &self,
        profile: &str,
        id: String,
        reading: crate::garden::Reading,
        sender: Option<&str>,
    ) {
        {
            let mut garden = self.garden.lock().unwrap();
            if garden.profile != profile {
                garden.profile = profile.to_owned();
                garden.readings.clear();
                garden.folds.clear();
            }
            garden.readings.insert(id, reading);
            garden.revision += 1;
        }
        self.bump_domain_rev();
        self.wake_peers(sender);
    }

    pub(crate) fn publish_garden_fold(
        &self,
        profile: &str,
        key: String,
        open: bool,
        sender: Option<&str>,
    ) {
        {
            let mut garden = self.garden.lock().unwrap();
            if garden.profile != profile {
                garden.profile = profile.to_owned();
                garden.readings.clear();
                garden.folds.clear();
            }
            if open {
                garden.folds.insert(key);
            } else {
                garden.folds.remove(&key);
            }
            garden.revision += 1;
        }
        self.bump_domain_rev();
        self.wake_peers(sender);
    }

    pub(crate) fn sync_garden_profile(&self, profile: &str) {
        let changed = {
            let mut garden = self.garden.lock().unwrap();
            if garden.profile == profile {
                false
            } else {
                garden.profile = profile.to_owned();
                garden.readings.clear();
                garden.folds.clear();
                garden.revision += 1;
                true
            }
        };
        if changed {
            self.bump_domain_rev();
        }
    }

    pub(crate) fn retain_garden_readings(&self, profile: &str, shown: &HashSet<String>) {
        let changed = {
            let mut garden = self.garden.lock().unwrap();
            if garden.profile != profile {
                garden.profile = profile.to_owned();
                garden.readings.clear();
                garden.folds.clear();
                garden.revision += 1;
                true
            } else {
                let before = garden.readings.len();
                garden.readings.retain(|id, _| shown.contains(id));
                if garden.readings.len() != before {
                    garden.revision += 1;
                    true
                } else {
                    false
                }
            }
        };
        if changed {
            self.bump_domain_rev();
        }
    }
}

fn reply_update(reply: Reply) -> UpdateIf {
    Box::new(move |state, tx| {
        if let Some(changed) = crate::machines::receive(state, &reply, tx) {
            return changed;
        }
        if crate::machines::reading(&reply) {
            return false;
        }
        state.requests.inbox.push(reply);
        true
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;
    use crate::State;

    fn counter_deliver(count: Arc<AtomicUsize>) -> DeliverIf {
        Arc::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
        })
    }

    #[test]
    fn shared_store_shares_snapshots_and_domains_without_self_wakes() {
        let shared = Arc::new(AppStore::for_instance("test"));
        let main_wakes = Arc::new(AtomicUsize::new(0));
        let win1_wakes = Arc::new(AtomicUsize::new(0));
        let win2_wakes = Arc::new(AtomicUsize::new(0));
        let parked_wakes = Arc::new(AtomicUsize::new(0));

        shared.register_main(counter_deliver(main_wakes.clone()));
        shared.register_pop_out(
            "win-1".into(),
            "d1".into(),
            "t1".into(),
            counter_deliver(win1_wakes.clone()),
        );
        shared.register_pop_out(
            "win-2".into(),
            "d1".into(),
            "t2".into(),
            counter_deliver(win2_wakes.clone()),
        );
        shared.register_pop_out(
            "win-parked".into(),
            "d1".into(),
            "t3".into(),
            counter_deliver(parked_wakes.clone()),
        );
        shared.set_pop_out_target("win-parked", None);

        let facts = Arc::new(Facts::default());
        let keymap = Arc::new(Keymap::default());
        shared.publish_snapshot(facts.clone(), Some(keymap.clone()));
        assert!(Arc::ptr_eq(&shared.facts(), &facts));
        assert!(Arc::ptr_eq(&shared.keymap(), &keymap));

        let mut main_state = State::default();
        main_state.attach_shared(shared.clone());
        let mut pop_state = State::default();
        pop_state.attach_shared(shared.clone());
        pop_state.set_window_key(Some("win-1".into()));

        assert!(!crate::sync_shared_domains(&mut main_state, 0.0));
        assert_eq!(shared.domain_rev(), 0);

        shared.publish_reading_fold("doc.md".into(), 2, true, Some("win-1"));
        shared.publish_view_refusal(
            TileKey {
                desktop: "d1".into(),
                tile: "v1".into(),
            },
            Some("denied".into()),
            Some("win-1"),
        );
        shared.publish_garden_fold("p1", "seed-1".into(), true, Some("win-1"));

        assert_eq!(shared.domain_rev(), 3);
        assert_eq!(main_wakes.load(Ordering::Relaxed), 3);
        assert_eq!(win2_wakes.load(Ordering::Relaxed), 3);
        assert_eq!(win1_wakes.load(Ordering::Relaxed), 0);
        assert_eq!(parked_wakes.load(Ordering::Relaxed), 0);

        assert!(crate::sync_shared_domains(&mut main_state, 0.0));
        assert!(!crate::sync_shared_domains(&mut main_state, 0.0));
        assert_eq!(
            main_state.readings.kept("doc.md").folds.get(&2),
            Some(&true)
        );
    }

    #[test]
    fn shared_store_isolates_garden_and_drafts_across_profiles_and_prunes_views() {
        let shared = Arc::new(AppStore::for_instance("test"));

        shared.publish_garden_reading(
            "p1",
            "seed-a".into(),
            crate::garden::Reading::default(),
            None,
        );
        shared.publish_garden_fold("p1", "fold-a".into(), true, None);
        shared.publish_draft(
            "p1",
            "file:///a.md".into(),
            SharedDraftEntry {
                marks: Vec::new(),
                synced: Vec::new(),
                generation: 1,
                hydrated: true,
                revision: 0,
            },
            None,
        );

        assert!(
            shared
                .garden
                .lock()
                .unwrap()
                .readings
                .contains_key("seed-a")
        );
        assert!(
            shared
                .drafts
                .lock()
                .unwrap()
                .by_uri
                .contains_key("file:///a.md")
        );

        shared.sync_garden_profile("p2");
        shared.sync_drafts_profile("p2");
        {
            let garden = shared.garden.lock().unwrap();
            assert_eq!(garden.profile, "p2");
            assert!(garden.readings.is_empty());
            assert!(garden.folds.is_empty());
        }
        {
            let drafts = shared.drafts.lock().unwrap();
            assert_eq!(drafts.profile, "p2");
            assert!(drafts.by_uri.is_empty());
        }

        shared.publish_garden_reading(
            "p2",
            "seed-b1".into(),
            crate::garden::Reading::default(),
            None,
        );
        shared.publish_garden_reading(
            "p2",
            "seed-b2".into(),
            crate::garden::Reading::default(),
            None,
        );
        let kept_seeds: HashSet<String> = ["seed-b1".to_owned()].into_iter().collect();
        shared.retain_garden_readings("p2", &kept_seeds);
        {
            let garden = shared.garden.lock().unwrap();
            assert!(garden.readings.contains_key("seed-b1"));
            assert!(!garden.readings.contains_key("seed-b2"));
        }

        let t1 = TileKey {
            desktop: "d1".into(),
            tile: "v1".into(),
        };
        let t2 = TileKey {
            desktop: "d1".into(),
            tile: "v2".into(),
        };
        shared.publish_view_tile(t1.clone(), crate::view::TileState::default(), None);
        shared.publish_view_tile(t2.clone(), crate::view::TileState::default(), None);
        shared.publish_view_refusal(t2.clone(), Some("err".into()), None);

        let kept_views: HashSet<TileKey> = [t1.clone()].into_iter().collect();
        shared.keep_only_views(&kept_views);
        {
            let views = shared.views.lock().unwrap();
            assert!(views.tiles.contains_key(&t1));
            assert!(!views.tiles.contains_key(&t2));
            assert!(!views.refusals.contains_key(&t2));
        }

        let mut local_views = crate::view::Tiles::default();
        local_views.attach(shared.clone());
        assert!(local_views.sync_shared());
        assert!(!local_views.sync_shared());
    }
}
