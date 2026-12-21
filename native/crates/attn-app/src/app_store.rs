use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use attn_client::{Reply, TileKey};
use rune::OwnedIcon;

use crate::{Update, UpdateIf};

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
pub(crate) struct ArtifactMainUpdates {
    pub(crate) comments: Vec<(TileKey, String, crate::artifact::comments::Comments)>,
    pub(crate) pinned: Vec<(TileKey, u32)>,
}

#[derive(Default)]
struct SharedArtifacts {
    to_window: HashMap<TileKey, crate::artifact::Shown>,
    to_main: ArtifactMainUpdates,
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
pub struct AppStore {
    logos: Mutex<SharedLogos>,
    audio_focus: Arc<Mutex<AudioFocus>>,
    instance: Mutex<String>,
    debug_dir: Mutex<Option<PathBuf>>,
    frame_cost: Mutex<crate::view::FrameCost>,
    artifacts: Mutex<SharedArtifacts>,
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

    pub fn register_main(&self, deliver: DeliverIf) {
        self.hub.lock().unwrap().main = Some(deliver);
    }

    pub(crate) fn register_pop_out(
        &self,
        key: String,
        desktop: String,
        leaf: String,
        deliver: DeliverIf,
    ) {
        self.hub.lock().unwrap().windows.insert(
            key,
            WindowEntry {
                deliver,
                assigned: Some((desktop, leaf)),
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

    pub(crate) fn set_frame_cost(&self, cost: crate::view::FrameCost) {
        *self.frame_cost.lock().unwrap() = cost;
    }

    pub(crate) fn frame_cost(&self) -> crate::view::FrameCost {
        self.frame_cost.lock().unwrap().clone()
    }

    pub(crate) fn stage_artifact_for_window(&self, key: TileKey, shown: crate::artifact::Shown) {
        self.artifacts.lock().unwrap().to_window.insert(key, shown);
        self.wake_pop_outs_for(|| Box::new(|state, _| crate::artifact::tile::sync_shared(state)));
    }

    pub(crate) fn take_artifact_for_window(&self, key: &TileKey) -> Option<crate::artifact::Shown> {
        self.artifacts.lock().unwrap().to_window.remove(key)
    }

    pub(crate) fn stage_artifact_comments_for_main(
        &self,
        key: TileKey,
        id: String,
        comments: crate::artifact::comments::Comments,
    ) {
        self.artifacts
            .lock()
            .unwrap()
            .to_main
            .comments
            .push((key, id, comments));
        self.wake_main_for(Box::new(|state, _| {
            crate::artifact::tile::sync_shared(state)
        }));
    }

    pub(crate) fn stage_artifact_pinned_for_main(&self, key: TileKey, version: u32) {
        self.artifacts
            .lock()
            .unwrap()
            .to_main
            .pinned
            .push((key, version));
        self.wake_main_for(Box::new(|state, _| {
            crate::artifact::tile::sync_shared(state)
        }));
    }

    pub(crate) fn take_artifact_updates_for_main(&self) -> ArtifactMainUpdates {
        std::mem::take(&mut self.artifacts.lock().unwrap().to_main)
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
