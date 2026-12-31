//! Where an agent is, and opening a tile beside it.

use attn_garden::layouttree;
use attn_garden::layouttree::{TILE_KIND_MARKDOWN, TILE_KIND_MODULE, TILE_KIND_NOTEBOOK};
use attn_garden::profiles::{Desktop, PANE_KIND_AGENT};
use attn_protocol::ProfileErrorCode;
use attn_rt::gojson;
use attn_rt::golang::quote;
use attn_store::StoreError;

use crate::desktop_tiles::{
    DesktopTileDock, DesktopTileUpdate, apply_desktop_tile_update, dock_tile_on_desktop,
    tile_leaf_by_id,
};
use crate::prelude::*;
use crate::refused;
use crate::tile_kinds::NotebookTile;
use attnd_base::desktops_files::agent_tiles::{AgentLocation, AgentTile};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Where the caller is, or what the user looks at when no session calls. An empty profile is the last used one.
    pub async fn current_agent_in_profile(
        &self,
        caller: &str,
        profile: &str,
    ) -> Result<AgentLocation, StoreError> {
        let session = caller.trim();
        if !session.is_empty() {
            let location = self.agent_location(session).await?;
            if !profile.is_empty() && location.profile != profile {
                let (owner, asked) = (quote(&location.profile), quote(profile));
                let reason = format!("session {session} belongs to profile {owner}, not {asked}");
                return Err(refused(ProfileErrorCode::CrossProfile, reason));
            }
            return Ok(location);
        }
        let profile = match profile {
            "" => self.store.most_recently_used_profile().await?,
            profile => self.store.get_profile(profile).await?,
        };
        let mut location = AgentLocation {
            profile: profile.id.into_inner(),
            desktop: profile.current_desktop_id,
            ..AgentLocation::default()
        };
        if location.desktop.is_empty() {
            return Ok(location);
        }
        let desktop = self
            .store
            .for_profile(&location.profile)
            .get_desktop(&location.desktop)
            .await?;
        let mut panes = desktop.panes.into_iter();
        let active = panes
            .find(|pane| pane.pane_id == desktop.active_pane_id && pane.kind == PANE_KIND_AGENT);
        location.session = active
            .map(|pane| pane.session_id.into_inner())
            .unwrap_or_default();
        location.pane = desktop.active_pane_id;
        Ok(location)
    }

    pub async fn agent_location(&self, session: &str) -> Result<AgentLocation, StoreError> {
        let profile = self.store.session_profile_id(session).await?;
        if profile.is_empty() {
            let reason = format!("session {session} belongs to no profile");
            return Err(refused(ProfileErrorCode::NotFound, reason));
        }
        let mut location = AgentLocation {
            session: session.into(),
            profile: profile.into_inner(),
            ..AgentLocation::default()
        };
        if let Some(placed) = self
            .store
            .for_profile(&location.profile)
            .session_placement(session)
            .await?
        {
            (location.desktop, location.pane) = (placed.desktop_id, placed.pane_id);
            return Ok(location);
        }
        let profile = self.store.live_profile(&location.profile).await?;
        location.desktop = profile.current_desktop_id;
        Ok(location)
    }

    /// `open_agent_tile` for a caller that holds nothing.
    pub async fn open_tile_beside_agent(
        &self,
        location: AgentLocation,
        tile: &AgentTile,
        focus: bool,
    ) -> Result<(Desktop, String), StoreError> {
        let _opening = self.desktops_files.opening_tiles.lock().await;
        self.open_agent_tile(location, tile, focus).await
    }

    /// Opens the tile beside the agent, or shows the one that has the same content. The caller holds `opening_tiles`.
    pub(super) async fn open_agent_tile(
        &self,
        mut location: AgentLocation,
        tile: &AgentTile,
        focus: bool,
    ) -> Result<(Desktop, String), StoreError> {
        if location.desktop.is_empty() {
            let (profile, kind) = (&location.profile, &tile.kind);
            let reason =
                format!("profile {profile} has no current desktop to open a {kind} tile on");
            return Err(refused(ProfileErrorCode::NotFound, reason));
        }
        if !location.session.is_empty()
            && let Ok(placed) = self.agent_location(&location.session).await
        {
            location = placed;
        }
        let desktop = self
            .store
            .for_profile(&location.profile)
            .get_desktop(&location.desktop)
            .await?;
        let tile_id = self.open_tile_id(&desktop, tile);
        let updated = match tile_leaf_by_id(&desktop.tree, &tile_id) {
            Some(_) => {
                self.show_agent_tile(
                    desktop.profile_id.as_str(),
                    &desktop.id,
                    tile,
                    &tile_id,
                    focus,
                )
                .await?
            }
            None => {
                let asked = DesktopTileDock {
                    tile_id: tile_id.clone(),
                    tile_kind: tile.kind.clone(),
                    params: tile.params.clone(),
                    session_id: tile.session.clone(),
                    anchor_id: location.pane,
                    edge: "right".into(),
                    ..DesktopTileDock::default()
                };
                let mut dock = self.resolved_desktop_tile_dock(&desktop.id, asked).await?;
                dock.keep_active = !focus;
                let docking = move |desktop| dock_tile_on_desktop(desktop, &dock);
                self.store
                    .for_profile(desktop.profile_id.as_str())
                    .edit_desktop_arrangement(&desktop.id, docking)
                    .await?
            }
        };
        self.publish_arrangement_changed(updated.profile_id.as_str())
            .await;
        Ok((updated, tile_id))
    }

    async fn show_agent_tile(
        &self,
        profile: &str,
        desktop_id: &str,
        tile: &AgentTile,
        tile_id: &str,
        focus: bool,
    ) -> Result<Desktop, StoreError> {
        let params = (!tile.params.is_empty()).then(|| tile.params.clone());
        let update = match params.is_some() || !tile.session.is_empty() {
            true => {
                let asked = DesktopTileUpdate {
                    tile_id: tile_id.into(),
                    params,
                    session_id: tile.session.clone(),
                    tabs: None,
                };
                Some(self.checked_desktop_tile_update(desktop_id, asked).await?)
            }
            false => None,
        };
        let (tile_id, session) = (tile_id.to_owned(), tile.session.clone());
        let show = move |mut desktop: Desktop| {
            if let Some(update) = &update {
                desktop = apply_desktop_tile_update(desktop, update)?;
            }
            let tied = layouttree::update_tile_session_id(&desktop.tree, &tile_id, &session);
            desktop.tree = tied.unwrap_or(desktop.tree);
            let shown = layouttree::request_tile_show(&desktop.tree, &tile_id);
            desktop.tree = shown.unwrap_or(desktop.tree);
            if focus {
                desktop.active_pane_id = tile_id;
            }
            Ok::<_, StoreError>(desktop)
        };
        self.store
            .for_profile(profile)
            .edit_desktop_arrangement(desktop_id, show)
            .await
    }

    fn open_tile_id(&self, desktop: &Desktop, tile: &AgentTile) -> String {
        let keeps_content = match tile.kind.as_str() {
            TILE_KIND_MARKDOWN | TILE_KIND_MODULE => true,
            TILE_KIND_NOTEBOOK => false,
            _ => return tile.id.clone(),
        };
        let mut open = layouttree::tile_leaves(&desktop.tree).into_iter();
        let same = open.find(|leaf| {
            leaf.tile_kind == tile.kind
                && self.same_content(&tile.kind, &leaf.tile_params, &tile.params)
        });
        if let Some(same) = same {
            return same.tile_id;
        }
        if keeps_content && tile_leaf_by_id(&desktop.tree, &tile.id).is_some() {
            return format!("{}-{}", tile.id, uuid::Uuid::new_v4());
        }
        tile.id.clone()
    }

    fn same_content(&self, kind: &str, shown: &str, wanted: &str) -> bool {
        match kind {
            TILE_KIND_NOTEBOOK => {
                let read = |params: &str| gojson::read::<NotebookTile>(params.as_bytes());
                let shown = read(shown);
                shown.is_some() && shown == read(wanted)
            }
            TILE_KIND_MODULE => {
                let shown = self.module_tile_params(shown).ok();
                shown.is_some() && shown == self.module_tile_params(wanted).ok()
            }
            _ => self.same_tile_file(shown, wanted),
        }
    }
}
