//! The desktops of a profile, and where its tiles are on them. Go has these commands in profiles.go.

use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::who::Actor;
use attn_garden::layouttree::{
    DIRECTION_HORIZONTAL, DIRECTION_VERTICAL, TILE_KIND_SURFACE, TileWindow,
};
use attn_garden::profiles;
use attn_garden::profiles::{Desktop, Pane, Profile, desktop_directory, resolve_desktop_ref};
use attn_protocol::ProfileErrorCode;
use attn_protocol::*;
use attn_rt::golang::quote;
use attn_rt::receive::{From, in_order_beside};
use attn_store::{LeafMoveRequest, ProfileStore, SessionClose, StoreError};
use tokio::sync::oneshot;

use crate::desktop_tiles::tile_leaf_by_id;
use crate::prelude::*;
use crate::refused;
use attnd_api::profile_action;
use attnd_base::daemon::facts::SESSION_REREGISTERED;
use attnd_base::daemon::profile_action::{ProfileActionOutcome, ProfileActionResult};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::websocket::WsClient;

const STOPPED: &str = "the daemon is stopping";

pub fn register(f: &mut Features) {
    profile_action!(
        f,
        Daemon::desktop_create,
        Served,
        |d, profile, m: DesktopCreateMessage| d.require_client_profile(profile, &m.profile_id)
    );
    profile_action!(
        f,
        Daemon::desktop_rename,
        Served,
        |d, profile, m: DesktopRenameMessage| d.require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_close,
        Served,
        |d, profile, m: DesktopCloseMessage| d.require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_set_order,
        Served,
        |d, profile, m: DesktopSetOrderMessage| async move {
            d.require_client_profile(profile, &m.profile_id).await?;
            for id in &m.desktop_ids {
                d.require_desktop_in_profile(profile, id).await?;
            }
            Ok(())
        }
    );
    profile_action!(
        f,
        Daemon::desktop_reorder,
        Served,
        |d, profile, m: DesktopReorderMessage| async move {
            let beside = [&m.previous_desktop_id, &m.next_desktop_id];
            let beside = beside.map(|id| id.as_deref().unwrap_or_default());
            for id in [m.desktop_id.as_str()].into_iter().chain(beside) {
                d.require_desktop_in_profile(profile, id).await?;
            }
            Ok(())
        }
    );
    profile_action!(
        f,
        Daemon::desktop_set_current,
        Served,
        |d, profile, m: DesktopSetCurrentMessage| async move {
            d.require_client_profile(profile, &m.profile_id).await?;
            d.require_desktop_in_profile(profile, &m.desktop_id).await
        }
    );
    profile_action!(
        f,
        Daemon::desktop_set_active_pane,
        Served,
        |d, profile, m: DesktopSetActivePaneMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_show_session,
        Served,
        |d, profile, m: DesktopShowSessionMessage| async move {
            let beside = m.beside_session_id.as_ref().map_or("", SessionID::as_str);
            d.require_session_in_profile(profile, m.session_id.as_str())
                .await?;
            d.require_session_in_profile(profile, beside).await
        }
    );
    profile_action!(
        f,
        Daemon::desktop_show_leaf,
        Served,
        |d, profile, m: DesktopShowLeafMessage| async move {
            d.require_desktop_in_profile(profile, &m.desktop_id).await?;
            d.require_tile_in_profile(profile, &m.leaf_id).await
        }
    );
    profile_action!(
        f,
        Daemon::desktop_move_leaf,
        Served,
        |d, profile, m: DesktopMoveLeafMessage| async move {
            let target = m.target_desktop_id.as_deref().unwrap_or_default();
            d.require_desktop_in_profile(profile, &m.source_desktop_id)
                .await?;
            d.require_desktop_in_profile(profile, target).await
        }
    );
    profile_action!(
        f,
        Daemon::desktop_remove_leaf,
        Served,
        |d, profile, m: DesktopRemoveLeafMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_set_split_ratio,
        Served,
        |d, profile, m: DesktopSetSplitRatioMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_move_in_stack,
        Served,
        |d, profile, m: DesktopMoveInStackMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_set_accordion,
        Served,
        |d, profile, m: DesktopSetAccordionMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_set_wanted_cols,
        Served,
        |d, profile, m: DesktopSetWantedColsMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_set_narrowest_cols,
        Served,
        |d, profile, m: DesktopSetNarrowestColsMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_pop_out_leaf,
        Served,
        |d, profile, m: DesktopPopOutLeafMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_bring_back_leaf,
        Served,
        |d, profile, m: DesktopBringBackLeafMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
    profile_action!(
        f,
        Daemon::desktop_close_tile,
        Refused,
        |d, profile, m: DesktopCloseTileMessage| d
            .require_desktop_in_profile(profile, &m.desktop_id)
    );
}

/// What went with a terminal's tile. The id is that of the session that closed.
pub enum TileClosed {
    Terminal,
    Session(String),
    RunsOn,
}

/// The direction of the split that puts a tile at the edge, and whether the tile comes first in it.
pub fn layout_dock_edge(edge: &str) -> (&'static str, bool) {
    match edge {
        "left" => (DIRECTION_VERTICAL, true),
        "top" => (DIRECTION_HORIZONTAL, true),
        "bottom" => (DIRECTION_HORIZONTAL, false),
        _ => (DIRECTION_VERTICAL, false),
    }
}

#[methods]
impl Daemon {
    async fn desktop_create(self: Arc<Self>, from: From<Self>, m: DesktopCreateMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let (name, slot) = (m.name.as_deref().unwrap_or_default(), m.shortcut_slot);
            let store = self.client_store(client);
            let created = store.create_desktop(name, slot.unwrap_or_default(), slot.is_none());
            let (profile, desktop) = created.await?;
            Ok(ProfileActionOutcome {
                profile: Some(profile),
                ..self.desktop_changed(desktop)
            })
        })
        .await;
    }

    async fn desktop_close(self: Arc<Self>, from: From<Self>, m: DesktopCloseMessage) {
        let client = &from.client;
        let closing = self.close_desktop(client, &m.desktop_id, m.expected_revision);
        self.run_profile_action(client, &m.cmd, &m.request_id, closing)
            .await;
    }

    async fn close_desktop(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        desktop_id: &str,
        expected_revision: i64,
    ) -> ProfileActionResult {
        let store = self.client_store(client);
        let desktop = store.get_desktop(desktop_id).await?;
        let mut protected = Vec::new();
        for session in self.sessions_ended_with(&desktop).await {
            if let Err(err) = self.session_close_error(&session).await {
                protected.push(format!(
                    "{}: {err}",
                    self.desktop_session_name(&store, &session).await
                ));
            }
        }
        if !protected.is_empty() {
            let protected = protected.join("; ");
            let reason =
                format!("Cannot close desktop: move these protected sessions first: {protected}");
            return Err(refused(ProfileErrorCode::Invalid, reason));
        }
        let closing = async {
            let profile = store.close_desktop(desktop_id, expected_revision).await?;
            let (mut remote, mut failures) = (Vec::new(), Vec::new());
            for tile in &desktop.panes {
                if tile.session_id.is_empty() {
                    continue;
                }
                if !self
                    .session_place(tile.session_id.as_str())
                    .await
                    .outpost()
                    .is_empty()
                {
                    remote.push(tile.clone());
                } else {
                    match self.close_tile(client, tile).await {
                        Ok(TileClosed::RunsOn) => {
                            self.publish_shown_changed(tile.session_id.as_str()).await
                        }
                        Ok(_) => {}
                        Err(err) => {
                            let name = self
                                .desktop_session_name(&store, tile.session_id.as_str())
                                .await;
                            failures.push(format!("{name}: {err}"));
                        }
                    }
                }
            }
            self.close_desktop_surfaces(&desktop).await;
            self.publish_arrangement_changed(profile.id.as_str()).await;
            Ok::<_, StoreError>((profile.id, remote, failures))
        };
        let (profile_id, remote, mut failures) = self.snapshots.coalesce(closing).await?;
        let mut answers = Vec::new();
        for tile in remote {
            let (answer, answered) = oneshot::channel();
            let (d, closer, order) = (self.clone(), client.clone(), tile.runtime_id.clone());
            let name = self
                .desktop_session_name(&store, tile.session_id.as_str())
                .await;
            let close = async move {
                let closed = d.close_tile(&closer, &tile).await;
                if let Ok(TileClosed::RunsOn) = closed {
                    d.publish_shown_changed(tile.session_id.as_str()).await;
                }
                let _ = answer.send(closed.map_err(|err| format!("{name}: {err}")));
            };
            in_order_beside(&self.life, client, &order, close).await;
            answers.push(answered);
        }
        let at_once = answers.is_empty();
        let d = self.clone();
        let finish = async move {
            for answered in answers {
                match answered.await {
                    Ok(Ok(_)) => {}
                    Ok(Err(failure)) => failures.push(failure),
                    Err(_) => failures.push(STOPPED.into()),
                }
            }
            if !failures.is_empty() {
                let failures = failures.join("; ");
                let reason = format!("Desktop closed; failed to close sessions: {failures}");
                return Err(refused(ProfileErrorCode::Invalid, reason));
            }
            Ok(ProfileActionOutcome {
                profile: Some(d.store.get_profile(profile_id.as_str()).await?),
                arranges: true,
                ..ProfileActionOutcome::default()
            })
        };
        if at_once {
            return finish.await;
        }
        Ok(ProfileActionOutcome {
            finish: Some(Box::pin(finish)),
            ..ProfileActionOutcome::default()
        })
    }

    /// The sessions that no terminal runs any more once the desktop is gone.
    async fn sessions_ended_with(self: &Arc<Self>, desktop: &Desktop) -> Vec<String> {
        let mut shown: Vec<&str> = Vec::new();
        let mut closing: HashMap<&str, Vec<String>> = HashMap::new();
        for pane in &desktop.panes {
            if pane.session_id.is_empty() {
                continue;
            }
            let terminals = closing.entry(pane.session_id.as_str()).or_default();
            if terminals.is_empty() {
                shown.push(pane.session_id.as_str());
            }
            terminals.push(pane.runtime_id.clone());
        }
        let mut ended = Vec::new();
        for session in shown {
            let ends = self.lock_terminal_ends(session).await;
            let closing: Vec<&str> = closing[session].iter().map(|id| &**id).collect();
            if !ends.others_run(&closing).await && !self.runs_without_tile(session).await {
                ended.push(session.to_string());
            }
        }
        ended
    }

    async fn desktop_session_name(&self, store: &ProfileStore, id: &str) -> String {
        match store.session(id).await {
            Some(session) if !session.label.is_empty() => format!("{} ({id})", session.label),
            _ => id.into(),
        }
    }

    async fn desktop_reorder(self: Arc<Self>, from: From<Self>, m: DesktopReorderMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let previous = m.previous_desktop_id.as_deref().unwrap_or_default();
            let next = m.next_desktop_id.as_deref().unwrap_or_default();
            let store = self.client_store(client);
            let desktop = store.reorder_desktop(&m.desktop_id, previous, next).await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_set_order(self: Arc<Self>, from: From<Self>, m: DesktopSetOrderMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let profile_id = client.selected_profile();
            let store = self.store.for_profile(&profile_id);
            Ok(ProfileActionOutcome {
                desktops: store.set_desktop_order(m.desktop_ids).await?,
                arranges: true,
                publish: self.publishing_arrangement(&profile_id, Vec::new()),
                ..ProfileActionOutcome::default()
            })
        })
        .await;
    }

    async fn desktop_set_current(self: Arc<Self>, from: From<Self>, m: DesktopSetCurrentMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let store = self.client_store(client);
            let profile = store.set_current_desktop(&m.desktop_id).await?;
            Ok(ProfileActionOutcome {
                publish: self.publishing_arrangement(profile.id.as_str(), Vec::new()),
                profile: Some(profile),
                arranges: true,
                ..ProfileActionOutcome::default()
            })
        })
        .await;
    }

    async fn desktop_set_active_pane(
        self: Arc<Self>,
        from: From<Self>,
        m: DesktopSetActivePaneMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let store = self.client_store(client);
            let (profile, desktop) = store.set_active_tile(&m.desktop_id, &m.pane_id).await?;
            Ok(ProfileActionOutcome {
                profile: Some(profile),
                ..self.desktop_changed(desktop)
            })
        })
        .await;
    }

    async fn leaf_shown(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        (profile, desktop, leaf_id): (Profile, Desktop, String),
    ) -> ProfileActionOutcome {
        self.select_profile(client, profile.id.to_string()).await;
        ProfileActionOutcome {
            profile: Some(profile),
            pane_id: leaf_id,
            ..self.desktop_changed(desktop)
        }
    }

    async fn desktop_show_session(self: Arc<Self>, from: From<Self>, m: DesktopShowSessionMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let beside = match &m.beside_session_id {
                Some(beside) => self.placement_beside(beside.as_str()).await,
                None => None,
            };
            self.show_session(client, m.session_id.as_str(), beside)
                .await
        })
        .await;
    }

    /// Shows the session where it is, or on the current desktop when it is on none. One that hides gets a terminal first,
    /// beside the placement when there is one. A worker shows beside its bot's chat.
    pub async fn show_session(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        session: &str,
        beside: Option<attn_garden::profiles::Placement>,
    ) -> ProfileActionResult {
        let beside = match beside {
            None => self.placement_beside_bot(session).await,
            named => named,
        };
        if !self.hidden(session).await {
            return self.show_placed_session(client, session, beside).await;
        }
        if self.session_place(session).await.outpost().is_empty() {
            self.show_hidden(session, beside).await?;
            return self.show_placed_session(client, session, None).await;
        }
        let (answer, answered) = oneshot::channel();
        let (d, id) = (self.clone(), session.to_string());
        let show = async move {
            let _ = answer.send(d.show_hidden(&id, beside).await);
        };
        in_order_beside(&self.life, client, &self.session_order(session), show).await;
        let (d, client, id) = (self.clone(), client.clone(), session.to_string());
        let finish = async move {
            answered
                .await
                .unwrap_or_else(|_| Err(StoreError::new(STOPPED)))?;
            d.show_placed_session(&client, &id, None).await
        };
        Ok(ProfileActionOutcome {
            finish: Some(Box::pin(finish)),
            ..ProfileActionOutcome::default()
        })
    }

    async fn show_placed_session(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        session: &str,
        beside: Option<attn_garden::profiles::Placement>,
    ) -> ProfileActionResult {
        let store = self.client_store(client);
        let had_no_tile = self.works_without_tile(session).await;
        let shown = store.show_session(session, beside).await?;
        if had_no_tile {
            self.publish_shown_changed(session).await;
        }
        Ok(self.leaf_shown(client, shown).await)
    }

    /// Tells the clients that a worker got a tile, or lost its last one.
    async fn publish_shown_changed(&self, worker: &str) {
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the tile is stored"
        )]
        self.publish_fact(SESSION_REREGISTERED, worker).await;
    }

    async fn desktop_show_leaf(self: Arc<Self>, from: From<Self>, m: DesktopShowLeafMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let store = self.client_store(client);
            let shown = store.show_tile(&m.desktop_id, &m.leaf_id).await?;
            Ok(self.leaf_shown(client, shown).await)
        })
        .await;
    }

    async fn desktop_move_leaf(self: Arc<Self>, from: From<Self>, m: DesktopMoveLeafMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let (direction, before) = layout_dock_edge(
                m.edge
                    .as_ref()
                    .map_or("", attn_protocol::LayoutDockEdge::as_str),
            );
            let dispatchers = match m.with_delegates {
                Some(true) => self
                    .live_delegate_dispatchers()
                    .await
                    .into_iter()
                    .map(|(k, v)| (k.into_inner(), v.into_inner()))
                    .collect(),
                _ => HashMap::new(),
            };
            let request = LeafMoveRequest {
                source_desktop_id: m.source_desktop_id,
                target_desktop_id: m.target_desktop_id.unwrap_or_default(),
                target_shortcut_slot: m.target_shortcut_slot.unwrap_or_default(),
                use_active_anchor: m.edge.is_none(),
                leaf_id: m.leaf_id,
                anchor_id: m.anchor_id.unwrap_or_default(),
                direction: direction.into(),
                before,
                leaf_share: m.leaf_share.unwrap_or_default(),
                activate: m.activate.unwrap_or(true),
                whole_column: m.whole_column.unwrap_or_default(),
            };
            let store = self.client_store(client);
            let moved = store.move_tile_group(request, dispatchers).await?;
            self.surface_tiles_moved(&moved.moved);
            let publish =
                self.publishing_arrangement(moved.source.profile_id.as_str(), moved.moved);
            let mut desktops = vec![moved.source];
            if moved.target.id != desktops[0].id {
                desktops.push(moved.target);
            }
            Ok(ProfileActionOutcome {
                desktops,
                pane_id: moved.final_leaf_id,
                arranges: true,
                publish,
                ..ProfileActionOutcome::default()
            })
        })
        .await;
    }

    async fn desktop_remove_leaf(self: Arc<Self>, from: From<Self>, m: DesktopRemoveLeafMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let store = self.client_store(client);
            let desktop = self.remove_tile(&store, &m.desktop_id, &m.leaf_id).await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    /// The desktop that a text names in the profile. An id of another profile's desktop is refused with that profile's name.
    pub async fn desktop_named(
        &self,
        profile: &Profile,
        named: &str,
    ) -> Result<Desktop, StoreError> {
        let read = self
            .store
            .for_profile(profile.id.as_str())
            .arrangement()
            .await;
        let (_, desktops) = read.map_err(|err| {
            let name = quote(&profile.name);
            err.context(format!("read the desktops of profile {name}"))
        })?;
        let refused = match resolve_desktop_ref(profile, &desktops, named) {
            Ok(desktop) => return Ok(desktop.clone()),
            Err(refused) => refused,
        };
        let Ok(elsewhere) = self
            .store
            .across_profiles("desktop lookup reports owning profile name for cross-profile ids")
            .get_desktop(named.trim())
            .await
        else {
            return Err(refused.into());
        };
        if elsewhere.profile_id == profile.id {
            return Err(refused.into());
        }
        let Ok(owner) = self.store.get_profile(elsewhere.profile_id.as_str()).await else {
            return Err(refused.into());
        };
        let reason = format!(
            "desktop {} belongs to profile {}, not profile {}; {}",
            elsewhere.id,
            quote(&owner.name),
            quote(&profile.name),
            desktop_directory(profile, &desktops)
        );
        Err(profiles::Error::new(ProfileErrorCode::CrossProfile, reason).into())
    }

    /// Takes a tile off its desktop. A session that a terminal tile showed goes on without one.
    pub async fn remove_tile(
        &self,
        store: &ProfileStore,
        desktop_id: &str,
        tile_id: &str,
    ) -> Result<Desktop, StoreError> {
        let before = store.get_desktop(desktop_id).await.ok();
        let tile = before.and_then(|before| tile_leaf_by_id(&before.tree, tile_id));
        let surface = tile.filter(|tile| tile.tile_kind == TILE_KIND_SURFACE);
        let desktop = store.remove_tile(desktop_id, tile_id).await?;
        self.surface_tile_closed(&desktop, tile_id, surface).await;
        Ok(desktop)
    }

    async fn desktop_close_tile(self: Arc<Self>, from: From<Self>, m: DesktopCloseTileMessage) {
        let client = &from.client;
        let closing = self.close_desktop_tile(client, &m.desktop_id, &m.tile_id);
        self.run_profile_action(client, &m.cmd, &m.request_id, closing)
            .await;
    }

    async fn close_desktop_tile(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        desktop_id: &str,
        tile_id: &str,
    ) -> ProfileActionResult {
        let store = self.client_store(client);
        let desktop = store.get_desktop(desktop_id).await?;
        let tile = desktop
            .panes
            .into_iter()
            .find(|pane| pane.pane_id == tile_id);
        let Some(tile) = tile else {
            let reason = format!("desktop {desktop_id} has no terminal tile {tile_id}");
            return Err(refused(ProfileErrorCode::NotFound, reason));
        };
        if self.keeps_routine_chat(tile.session_id.as_str()).await {
            let desktop = self.remove_tile(&store, desktop_id, tile_id).await?;
            return Ok(self.desktop_changed(desktop));
        }
        let here = self
            .session_place(tile.session_id.as_str())
            .await
            .outpost()
            .is_empty();
        let (d, closer, order) = (self.clone(), client.clone(), tile.runtime_id.clone());
        let desktop_id = desktop_id.to_string();
        let close = async move {
            let closed = d.close_tile(&closer, &tile).await?;
            let desktop = match closed {
                TileClosed::RunsOn => {
                    let desktop = d.remove_tile(&store, &desktop_id, &tile.pane_id).await?;
                    d.publish_shown_changed(tile.session_id.as_str()).await;
                    return Ok(d.desktop_changed(desktop));
                }
                _ => store.get_desktop(&desktop_id).await?,
            };
            Ok(ProfileActionOutcome {
                desktops: vec![desktop],
                arranges: true,
                closed_session_id: match closed {
                    TileClosed::Session(id) => id,
                    _ => String::new(),
                },
                ..ProfileActionOutcome::default()
            })
        };
        if here {
            return close.await;
        }
        let (answer, answered) = oneshot::channel();
        let closing = async move {
            let _ = answer.send(close.await);
        };
        in_order_beside(&self.life, client, &order, closing).await;
        let finish = async move {
            answered
                .await
                .unwrap_or_else(|_| Err(StoreError::new(STOPPED)))
        };
        Ok(ProfileActionOutcome {
            finish: Some(Box::pin(finish)),
            ..ProfileActionOutcome::default()
        })
    }

    /// Ends the terminal of the tile, and closes the session when it was its last one. A bot's worker runs on without it.
    async fn close_tile(
        self: &Arc<Self>,
        client: &Arc<WsClient>,
        tile: &Pane,
    ) -> Result<TileClosed, StoreError> {
        let terminal = &tile.runtime_id;
        let shown = self.terminals.showing(terminal);
        let session = shown.unwrap_or_else(|| tile.session_id.as_str().to_owned());
        if !self.close_terminal(&session, terminal).await {
            self.detach_session(client, terminal).await;
            return Ok(TileClosed::Terminal);
        }
        if self.runs_without_tile(&session).await {
            self.detach_session(client, terminal).await;
            return Ok(TileClosed::RunsOn);
        }
        let closed = SessionClose {
            by: Some(Actor::USER),
            ..SessionClose::default()
        };
        let closing = self.begin_session_close_as_user(&session, closed, Some(client));
        let teardown = closing
            .await
            .map_err(|err| StoreError::new(err.to_string()))?;
        self.finish_session_close(teardown).await;
        Ok(TileClosed::Session(session))
    }

    async fn desktop_pop_out_leaf(self: Arc<Self>, from: From<Self>, m: DesktopPopOutLeafMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let frame = TileWindow {
                x: m.frame.x,
                y: m.frame.y,
                width: m.frame.width,
                height: m.frame.height,
            };
            let store = self.client_store(client);
            let desktop = store.pop_out_tile(&m.desktop_id, &m.leaf_id, frame).await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_rename(self: Arc<Self>, from: From<Self>, m: DesktopRenameMessage) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let desktop = self
                .client_store(client)
                .rename_desktop(&m.desktop_id, &m.name)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_set_split_ratio(
        self: Arc<Self>,
        from: From<Self>,
        m: DesktopSetSplitRatioMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let desktop = self
                .client_store(client)
                .set_desktop_split_ratio(&m.desktop_id, &m.split_id, m.ratio)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_move_in_stack(
        self: Arc<Self>,
        from: From<Self>,
        m: DesktopMoveInStackMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let desktop = self
                .client_store(client)
                .move_tile_in_stack(&m.desktop_id, &m.leaf_id, m.down)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_set_wanted_cols(
        self: Arc<Self>,
        from: From<Self>,
        m: DesktopSetWantedColsMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let desktop = self
                .client_store(client)
                .set_desktop_wanted_width(&m.desktop_id, &m.leaf_id, m.cols, m.area_cols)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_set_accordion(
        self: Arc<Self>,
        from: From<Self>,
        m: DesktopSetAccordionMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let desktop = self
                .client_store(client)
                .set_desktop_accordion(&m.desktop_id, &m.leaf_id, m.on)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_set_narrowest_cols(
        self: Arc<Self>,
        from: From<Self>,
        m: DesktopSetNarrowestColsMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let desktop = self
                .client_store(client)
                .set_desktop_narrowest_cols(&m.desktop_id, m.cols)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }

    async fn desktop_bring_back_leaf(
        self: Arc<Self>,
        from: From<Self>,
        m: DesktopBringBackLeafMessage,
    ) {
        let client = &from.client;
        self.run_profile_action(client, &m.cmd, &m.request_id, async {
            let desktop = self
                .client_store(client)
                .bring_back_tile(&m.desktop_id, &m.leaf_id)
                .await?;
            Ok(self.desktop_changed(desktop))
        })
        .await;
    }
}
