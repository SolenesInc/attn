use std::collections::HashSet;
use std::sync::Arc;

use attn_garden::layouttree;
use attn_garden::layouttree::{DIRECTION_VERTICAL, Node, Placement, Tab, TileLeaf};
use attn_garden::profiles::Desktop;
use attn_protocol::{
    BrowserTab, DesktopDockTileMessage, DesktopUpdateTileMessage, ProfileErrorCode, SessionID,
};
use attn_rt::golang::quote;
use attn_rt::receive::From;
use attn_store::{Kind, StoreError};

use crate::browser::validate_browser_url;
use crate::desktops::layout_dock_edge;
use crate::prelude::*;
use crate::refused;
use crate::tile_kinds::rules_of_tile_kind;
use attnd_api::profile_action;
use attnd_base::modules::artifacts::{ARTIFACT_ADDRESS_START, ARTIFACT_ID_PREFIX};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

// Go's own numbers and receipt: a wide browser tile shows ~15 tabs before clipping; 256 tabs and 128-rune ids sit past
// real use as tripwires against malformed payloads.
const BROWSER_TAB_TITLE_RUNES: usize = 256;

const BROWSER_MAX_TABS: usize = 256;

const BROWSER_TAB_ID_RUNES: usize = 128;

const DEFAULT_TILE_FRACTION: f64 = 0.32;

pub fn register(f: &mut Features) {
    profile_action!(
        f,
        Daemon::desktop_dock_tile,
        Served,
        |d, profile, m: DesktopDockTileMessage| async move {
            let session = m.tile_session_id.as_ref().map_or("", SessionID::as_str);
            d.require_desktop_in_profile(profile, &m.desktop_id).await?;
            d.require_session_in_profile(profile, session).await
        }
    );
    profile_action!(
        f,
        Daemon::desktop_update_tile,
        Served,
        |d, profile, m: DesktopUpdateTileMessage| async move {
            let session = m.tile_session_id.as_ref().map_or("", SessionID::as_str);
            d.require_desktop_in_profile(profile, &m.desktop_id).await?;
            d.require_session_in_profile(profile, session).await
        }
    );
}

pub fn tile_leaf_by_id(tree: &Node, tile_id: &str) -> Option<TileLeaf> {
    let mut leaves = layouttree::tile_leaves(tree).into_iter();
    leaves.find(|leaf| leaf.tile_id == tile_id)
}

fn dock_anchor(desktop: &Desktop, requested: &str, tile_id: &str) -> Option<String> {
    let anchors = |id: &&str| !id.is_empty() && *id != tile_id;
    let named = [requested.trim(), desktop.active_pane_id.as_str()];
    let mut named = named.into_iter().filter(anchors);
    if let Some(named) = named.find(|id| layouttree::has_leaf(&desktop.tree, id)) {
        return Some(named.into());
    }
    let panes = layouttree::pane_ids(&desktop.tree).into_iter();
    let mut leaves = panes.chain(layouttree::tile_ids(&desktop.tree));
    leaves.find(|id| id != tile_id)
}

/// A tile to put on a desktop, or to move there when the desktop has it already.
#[derive(Clone, Default)]
pub struct DesktopTileDock {
    pub tile_id: String,
    pub tile_kind: String,
    pub params: String,
    pub session_id: String,
    pub anchor_id: String,
    pub edge: String,
    pub share: f64,
    pub keep_active: bool,
}

impl DesktopTileDock {
    fn leaf(&self) -> TileLeaf {
        TileLeaf {
            tile_id: self.tile_id.clone(),
            tile_kind: self.tile_kind.clone(),
            tile_params: self.params.clone(),
            tile_session_id: SessionID::new(&self.session_id),
        }
    }
}

fn new_split_id() -> String {
    format!("split-{}", uuid::Uuid::new_v4())
}

fn is_share(share: &f64) -> bool {
    *share > 0.0 && *share < 1.0
}

pub fn dock_tile_on_desktop(
    mut desktop: Desktop,
    dock: &DesktopTileDock,
) -> Result<Desktop, StoreError> {
    let tile_id = &dock.tile_id;
    if layouttree::has_pane(&desktop.tree, tile_id) {
        let reason = format!("{tile_id} is a pane of desktop {}, not a tile", desktop.id);
        return Err(refused(ProfileErrorCode::Invalid, reason));
    }
    let anchor = dock_anchor(&desktop, &dock.anchor_id, tile_id);
    if !dock.keep_active {
        desktop.active_pane_id = tile_id.clone();
    }
    let Some(anchor) = anchor else {
        desktop.tree = alone_on_desktop(&desktop.tree, dock);
        return Ok(desktop);
    };
    let (direction, before) = layout_dock_edge(&dock.edge);
    let (docked, beside) = if direction == DIRECTION_VERTICAL {
        let leaf = dock.leaf();
        let docked = layouttree::dock_tile_beside_column(
            &desktop.tree,
            &anchor,
            before,
            &leaf,
            new_split_id,
        );
        (docked, "beside the column of")
    } else {
        let had = layouttree::tile_fraction_by_id(&desktop.tree, tile_id).filter(is_share);
        let asked = Some(dock.share).filter(is_share);
        let share = asked.or(had).unwrap_or(DEFAULT_TILE_FRACTION);
        let first = if before { share } else { 1.0 - share };
        let at = Placement::new(direction, before, &new_split_id(), first);
        let docked = layouttree::dock_tile(&desktop.tree, &anchor, &at, &dock.leaf());
        (docked, "beside")
    };
    desktop.tree = docked.ok_or_else(|| {
        let reason = format!(
            "tile {tile_id} could not dock {beside} {anchor} on desktop {}",
            desktop.id
        );
        refused(ProfileErrorCode::Invalid, reason)
    })?;
    Ok(desktop)
}

fn alone_on_desktop(tree: &Node, dock: &DesktopTileDock) -> Node {
    let tile_id = &dock.tile_id;
    if tree.kind != "tile" || tree.tile_id != *tile_id {
        return Node {
            kind: "tile".into(),
            tile_id: tile_id.clone(),
            tile_kind: dock.tile_kind.clone(),
            tile_params: dock.params.clone(),
            tile_session_id: SessionID::new(&dock.session_id),
            ..Node::default()
        };
    }
    let updated = layouttree::update_tile_params(tree, tile_id, &dock.params);
    let tree = updated.unwrap_or_else(|| tree.clone());
    if dock.session_id.is_empty() {
        return tree;
    }
    layouttree::update_tile_session_id(&tree, tile_id, &dock.session_id).unwrap_or(tree)
}

pub struct DesktopTileUpdate {
    pub tile_id: String,
    pub params: Option<String>,
    pub session_id: String,
    pub tabs: Option<(Vec<Tab>, i64)>,
}

fn browser_tabs_of(
    tabs: Option<Vec<BrowserTab>>,
    shown: Option<i64>,
) -> Result<Option<(Vec<Tab>, i64)>, StoreError> {
    let invalid = |reason: String| Err(refused(ProfileErrorCode::Invalid, reason));
    let Some(tabs) = tabs else {
        return match shown {
            Some(_) => invalid("tile_tab_shown needs tile_tabs".into()),
            None => Ok(None),
        };
    };
    let count = tabs.len();
    if count == 0 {
        return invalid("tile_tabs must not be empty".into());
    }
    if count > BROWSER_MAX_TABS {
        return invalid(format!(
            "tile_tabs has {count} tabs; at most {BROWSER_MAX_TABS} are supported"
        ));
    }
    let at = shown.unwrap_or_default();
    if !usize::try_from(at).is_ok_and(|at| at < count) {
        return invalid(format!(
            "tile_tab_shown {at} is not one of the {count} tabs"
        ));
    }
    let mut parsed = Vec::with_capacity(count);
    let mut ids = HashSet::new();
    for (i, tab) in tabs.into_iter().enumerate() {
        let id = tab.id.trim();
        if id.is_empty() {
            return invalid(format!("tab {i} has no id"));
        }
        if id.chars().count() > BROWSER_TAB_ID_RUNES {
            return invalid(format!(
                "tab {i} id is too long (at most {BROWSER_TAB_ID_RUNES} characters)"
            ));
        }
        if !ids.insert(id.to_string()) {
            return invalid(format!("tab id {id} is used by two tabs"));
        }
        let url = validate_browser_url(&tab.url)
            .map_err(|err| refused(ProfileErrorCode::Invalid, format!("tab {i}: {err}")))?;
        let shortened = |text: Option<String>| -> String {
            let text = text.unwrap_or_default();
            text.trim().chars().take(BROWSER_TAB_TITLE_RUNES).collect()
        };
        parsed.push(Tab {
            id: id.into(),
            url,
            title: shortened(tab.title),
            name: shortened(tab.name),
            pinned: tab.pinned.unwrap_or_default(),
        });
    }
    Ok(Some((parsed, at)))
}

fn no_tile(tile_id: &str, desktop_id: &str) -> StoreError {
    let reason = format!("tile {tile_id} does not belong to desktop {desktop_id}");
    refused(ProfileErrorCode::NotFound, reason)
}

pub fn apply_desktop_tile_update(
    mut desktop: Desktop,
    update: &DesktopTileUpdate,
) -> Result<Desktop, StoreError> {
    let (tile_id, session_id) = (&update.tile_id, &update.session_id);
    let mut next = Some(desktop.tree);
    if let Some(params) = &update.params {
        next = next.and_then(|tree| layouttree::update_tile_params(&tree, tile_id, params));
    }
    if let Some((tabs, shown)) = &update.tabs {
        next = next.and_then(|tree| layouttree::update_tile_tabs(&tree, tile_id, tabs, *shown));
    }
    if !session_id.is_empty() {
        next = next.and_then(|tree| layouttree::update_tile_session_id(&tree, tile_id, session_id));
    }
    desktop.tree = next.ok_or_else(|| no_tile(tile_id, &desktop.id))?;
    Ok(desktop)
}

#[methods]
impl Daemon {
    async fn desktop_dock_tile(self: Arc<Self>, from: From<Self>, m: DesktopDockTileMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let asked = DesktopTileDock {
                tile_id: m.tile_id.trim().into(),
                tile_kind: m.tile_kind.trim().into(),
                params: m.tile_params.unwrap_or_default().trim().into(),
                session_id: m
                    .tile_session_id
                    .as_ref()
                    .map_or("", SessionID::as_str)
                    .trim()
                    .into(),
                anchor_id: m.anchor_id.unwrap_or_default(),
                edge: m.edge.as_str().to_owned(),
                share: m.tile_share.unwrap_or_default(),
                keep_active: false,
            };
            let dock = self
                .resolved_desktop_tile_dock(&m.desktop_id, asked)
                .await?;
            let store = self.client_store(client);
            let docking = move |desktop| dock_tile_on_desktop(desktop, &dock);
            let desktop = store
                .edit_desktop_arrangement(&m.desktop_id, docking)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    /// Checks a tile that is about to dock, and completes it from the one that the desktop has already.
    pub async fn resolved_desktop_tile_dock(
        &self,
        desktop_id: &str,
        mut dock: DesktopTileDock,
    ) -> Result<DesktopTileDock, StoreError> {
        if dock.tile_id.is_empty() {
            return Err(refused(
                ProfileErrorCode::Invalid,
                "docking a tile needs tile_id",
            ));
        }
        let desktop = self
            .store
            .across_profiles("tile dock validation loads target desktop to determine its profile")
            .get_desktop(desktop_id)
            .await?;
        let profile = &desktop.profile_id;
        self.checked_tile_session(&desktop, &dock.session_id)
            .await?;
        dock.params = match tile_leaf_by_id(&desktop.tree, &dock.tile_id) {
            None => {
                self.validated_new_tile_params(profile.as_str(), &dock.tile_kind, &dock.params)
                    .await?
            }
            Some(existing) if existing.tile_kind != dock.tile_kind => {
                let (id, kind) = (&dock.tile_id, &existing.tile_kind);
                let reason = format!(
                    "tile {id} is a {kind} tile and cannot be docked as {}; dock a new tile instead",
                    dock.tile_kind
                );
                return Err(refused(ProfileErrorCode::Invalid, reason));
            }
            Some(existing) => {
                if dock.session_id.is_empty() {
                    dock.session_id = existing.tile_session_id.as_str().to_owned();
                }
                self.effective_tile_params(profile.as_str(), &existing, &dock.params)
                    .await?
            }
        };
        self.require_tile_params_in_profile(profile.as_str(), &dock.tile_kind, &dock.params)
            .await?;
        Ok(dock)
    }

    async fn checked_tile_session(
        &self,
        desktop: &Desktop,
        session: &str,
    ) -> Result<(), StoreError> {
        if session.is_empty() {
            return Ok(());
        }
        if self
            .store
            .across_profiles("tile session validation distinguishes missing from cross-profile")
            .session(session)
            .await
            .is_none()
        {
            let reason = format!("session {session} does not exist");
            return Err(refused(ProfileErrorCode::NotFound, reason));
        }
        let owner = self.store.session_profile_id(session).await?;
        if owner == desktop.profile_id {
            return Ok(());
        }
        let reason = format!(
            "session {session} belongs to profile {} and desktop {} to profile {}; a tile can only follow an agent of its own profile",
            quote(owner.as_str()),
            desktop.id,
            quote(desktop.profile_id.as_str())
        );
        Err(refused(ProfileErrorCode::CrossProfile, reason))
    }

    pub(super) async fn checked_desktop_tile_update(
        &self,
        desktop_id: &str,
        mut update: DesktopTileUpdate,
    ) -> Result<DesktopTileUpdate, StoreError> {
        let invalid = |reason: String| Err(refused(ProfileErrorCode::Invalid, reason));
        let tile_id = &update.tile_id;
        let changes =
            update.params.is_some() || update.tabs.is_some() || !update.session_id.is_empty();
        if tile_id.is_empty() || !changes {
            return invalid(
                "updating a tile needs tile_id and tile_params, tile_tabs or tile_session_id"
                    .into(),
            );
        }
        if update.params.is_some() && update.tabs.is_some() {
            return invalid(
                "tile_tabs sets tile_params from the shown tab; send one of them".into(),
            );
        }
        let desktop = self
            .store
            .across_profiles("tile update validation loads target desktop to determine its profile")
            .get_desktop(desktop_id)
            .await?;
        let tile =
            tile_leaf_by_id(&desktop.tree, tile_id).ok_or_else(|| no_tile(tile_id, desktop_id))?;
        self.checked_tile_session(&desktop, &update.session_id)
            .await?;
        let (rules, kind) = (rules_of_tile_kind(&tile.tile_kind), &tile.tile_kind);
        if update.tabs.is_some() && !rules.is_some_and(|rules| rules.has_tabs) {
            return invalid(format!(
                "tile {tile_id} is a {kind} tile; only a browser tile has tabs"
            ));
        }
        let Some(params) = &update.params else {
            return Ok(update);
        };
        if params.is_empty() {
            if rules.is_some_and(|rules| rules.may_drop_params) {
                return Ok(update);
            }
            return invalid(format!(
                "a {kind} tile cannot drop its tile_params; only a notebook tile falls back to the default root, and a browser tile to an empty tab"
            ));
        }
        let profile = &desktop.profile_id;
        self.require_tile_params_in_profile(profile.as_str(), kind, params)
            .await?;
        update.params = Some(
            self.effective_tile_params(profile.as_str(), &tile, params)
                .await?,
        );
        Ok(update)
    }

    async fn desktop_update_tile(self: Arc<Self>, from: From<Self>, m: DesktopUpdateTileMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let asked = DesktopTileUpdate {
                tabs: browser_tabs_of(m.tile_tabs, m.tile_tab_shown)?,
                tile_id: m.tile_id.trim().into(),
                params: m.tile_params.map(|params| params.trim().into()),
                session_id: m
                    .tile_session_id
                    .as_ref()
                    .map_or("", SessionID::as_str)
                    .trim()
                    .into(),
            };
            let update = self
                .checked_desktop_tile_update(&m.desktop_id, asked)
                .await?;
            let store = self.client_store(client);
            let updating = move |desktop| apply_desktop_tile_update(desktop, &update);
            let desktop = store
                .edit_desktop_arrangement(&m.desktop_id, updating)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    pub(super) async fn artifact_tile_params(
        &self,
        profile: &str,
        link: &str,
    ) -> Result<String, StoreError> {
        let id = artifact_of_link(link);
        if !link.starts_with(ARTIFACT_ADDRESS_START) || !id.starts_with(ARTIFACT_ID_PREFIX) {
            let reason = format!(
                "an artifact tile opens a link such as {ARTIFACT_ADDRESS_START}art-7k3f9m#b, not {}",
                quote(link)
            );
            return Err(refused(ProfileErrorCode::Invalid, reason));
        }
        match self.store.for_profile(profile).artifact(id).await {
            Err(err)
                if matches!(
                    err.kind(),
                    Kind::ArtifactNotFound | Kind::Profile(ProfileErrorCode::CrossProfile)
                ) =>
            {
                let reason = format!("no artifact {id} in this desktop's profile");
                Err(refused(ProfileErrorCode::NotFound, reason))
            }
            Err(err) => Err(err),
            Ok(artifact) if artifact.withdrawn_at.is_some() => Err(refused(
                ProfileErrorCode::Invalid,
                format!("artifact {id} was withdrawn"),
            )),
            Ok(_) => Ok(link.into()),
        }
    }
}

pub fn artifact_of_link(link: &str) -> &str {
    let rest = link.strip_prefix(ARTIFACT_ADDRESS_START).unwrap_or(link);
    rest.split_once('#').map_or(rest, |(id, _)| id)
}
