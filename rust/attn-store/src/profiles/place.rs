use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_garden::layouttree::{self, DEFAULT_SPLIT_RATIO, DIRECTION_HORIZONTAL};
use attn_garden::profiles::{
    Desktop, PANE_KIND_AGENT, PANE_STATUS_READY, Pane, Placement, Profile,
};
use attn_protocol::{ProfileErrorCode, ProfileID};
use attn_rt::golang::{self, quote};
use rusqlite::{Connection, OptionalExtension};

use super::edits::without_leaf;
use super::{
    Arranging, load_desktop, load_live_profile, new_profile_entity_id, new_split_id, refused,
    write_arrangement,
};
use crate::bus::append_facts_for_ids;
use crate::error::{Doing, Kind, Result, StoreError};
use crate::files::Files;
use crate::launch_desktops::load_or_create_numbered_desktop;
use crate::session_labels::session_label_in;
use crate::sql::Sql;
use crate::store::Store;

const NO_TERMINAL: &str = "no terminal named: a chat pane holds none";

/// What it leaves out is the place's to choose: the current desktop, its active leaf, an agent's pane, and a terminal that
/// is not named yet.
#[derive(Debug, Clone, Default)]
pub struct SessionPlacementRequest {
    pub desktop_id: String,
    pub session_id: String,
    pub kind: String,
    pub runtime_id: String,
    pub anchor_pane_id: String,
    pub direction: String,
    pub new_pane_share: f64,
    pub title: String,
    pub status: String,
    pub focus: bool,
    /// The session may have another tile already.
    pub adds_terminal: bool,
}

/// The ratio of a split of which the leaf takes this share. A share outside of 0 to 1 is none.
pub(super) fn first_child_ratio(leaf_share: f64, leaf_is_first: bool) -> f64 {
    match leaf_share > 0.0 && leaf_share < 1.0 {
        false => DEFAULT_SPLIT_RATIO,
        true if leaf_is_first => leaf_share,
        true => 1.0 - leaf_share,
    }
}

fn no_anchor(anchor: &str, desktop: &Desktop) -> StoreError {
    let reason = format!(
        "anchor leaf {} does not belong to desktop {}",
        quote(anchor),
        desktop.id
    );
    refused(ProfileErrorCode::NotFound, reason)
}

fn tree_with_pane(
    desktop: &Desktop,
    request: &SessionPlacementRequest,
    pane_id: &str,
) -> Result<layouttree::Node> {
    let (tree, direction) = (&desktop.tree, &request.direction[..]);
    let mut anchor = request.anchor_pane_id.trim();
    if !anchor.is_empty() && !layouttree::has_leaf(tree, anchor) {
        return Err(no_anchor(anchor, desktop));
    }
    if anchor.is_empty() {
        anchor = &desktop.active_pane_id;
    }
    let pane = layouttree::default_layout(pane_id);
    if layouttree::layout_empty(tree) {
        return Ok(pane);
    }
    let ratio = first_child_ratio(request.new_pane_share, false);
    if anchor.is_empty() {
        let at = layouttree::Placement::new(direction, false, &new_split_id(), ratio);
        let moved = layouttree::move_leaf_between_layouts(&pane, tree, pane_id, "", &at, "");
        let docked = moved.ok_or_else(|| {
            let reason = format!(
                "desktop {} holds only tiles [{}] and the new pane could not dock beside them",
                desktop.id,
                layouttree::tile_ids(tree).join(" ")
            );
            refused(ProfileErrorCode::Invalid, reason)
        })?;
        return Ok(docked.target_layout);
    }
    if direction != DIRECTION_HORIZONTAL {
        let anchor = if request.focus { anchor } else { "" };
        return layouttree::place_column(tree, anchor, false, pane, new_split_id)
            .ok_or_else(|| no_anchor(anchor, desktop));
    }
    let split_id = new_split_id();
    let split = layouttree::split(tree, anchor, pane_id, &split_id, direction, ratio)
        .ok_or_else(|| no_anchor(anchor, desktop))?;
    if request.new_pane_share > 0.0 && request.new_pane_share < 1.0 {
        return Ok(layouttree::set_split_ratio(&split, &split_id, ratio).unwrap_or(split));
    }
    Ok(split)
}

/// The desktop with a new pane for the session, which nothing has written yet.
pub(crate) fn place_session_in_tree(
    tx: &Connection,
    mut desktop: Desktop,
    request: &SessionPlacementRequest,
    pane_id: &str,
) -> Result<Desktop> {
    desktop.tree = tree_with_pane(&desktop, request, pane_id)?;
    let session_id = request.session_id.trim().to_string();
    let kind = match &request.kind[..] {
        "" => PANE_KIND_AGENT,
        kind => kind,
    };
    let mut runtime_id = request.runtime_id.trim().to_string();
    if runtime_id.is_empty() && kind == PANE_KIND_AGENT {
        let bound: Option<String> = tx
            .value(
                "SELECT terminal_id FROM terminal_bindings WHERE session_id = ? ORDER BY terminal_id LIMIT 1",
                [&session_id],
            )
            .optional()?;
        let bound = bound.filter(|id| !id.is_empty());
        runtime_id = bound.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    }
    desktop.panes.push(Pane {
        pane_id: pane_id.into(),
        kind: kind.into(),
        session_id: attn_protocol::SessionID::new(session_id),
        runtime_id,
        title: request.title.trim().into(),
        status: request.status.clone(),
        ..Pane::default()
    });
    if request.focus || desktop.active_pane_id.is_empty() {
        desktop.active_pane_id = pane_id.into();
    }
    Ok(desktop)
}

/// The desktop that something is launched on: the one named, or the profile's current one.
pub(crate) fn load_launch_desktop(
    tx: &Connection,
    profile: &Profile,
    desktop_id: &str,
) -> Result<Desktop> {
    let id = match desktop_id.trim() {
        "" => &profile.current_desktop_id,
        _ => desktop_id,
    };
    let desktop = load_desktop(tx, id)?;
    if desktop.profile_id != profile.id {
        let reason = format!(
            "desktop {} belongs to profile {}, not profile {}",
            desktop.id, desktop.profile_id, profile.id
        );
        return Err(refused(ProfileErrorCode::CrossProfile, reason));
    }
    Ok(desktop)
}

fn place_launched(
    at: &Arranging,
    request: &mut SessionPlacementRequest,
    pane_id: &str,
) -> Result<Desktop> {
    let profile_id = open_session_profile_id(at.tx, &request.session_id)?;
    let profile = load_live_profile(at.tx, &profile_id)?;
    let elsewhere = |request: &mut SessionPlacementRequest| {
        request.anchor_pane_id.clear();
        request.focus = false;
    };
    let mut found = load_launch_desktop(at.tx, &profile, &request.desktop_id);
    if matches!(&found, Ok(desktop) if at.store.unlisted_home(desktop)) {
        elsewhere(request);
        found = load_launch_desktop(at.tx, &profile, "");
    }
    let anchor = &request.anchor_pane_id;
    if matches!(&found, Ok(desktop) if !anchor.is_empty() && !layouttree::has_leaf(&desktop.tree, anchor))
    {
        elsewhere(request);
    }
    let missing = |found: &Result<Desktop>| matches!(found, Err(err) if err.is(Kind::Profile(ProfileErrorCode::NotFound)));
    if !request.desktop_id.is_empty() && missing(&found) {
        elsewhere(request);
        found = load_or_create_numbered_desktop(
            at.tx,
            at.now,
            profile.id.as_str(),
            &request.desktop_id,
        )
        .map(|(desktop, _)| desktop);
        if missing(&found) {
            found = load_launch_desktop(at.tx, &profile, "");
        }
    }
    let placed = place_session_in_tree(at.tx, found?, request, pane_id)?;
    let mut arriving = HashMap::new();
    if request.adds_terminal {
        arriving.insert(pane_id.to_string(), at.now.to_string());
    }
    write_arrangement(at.tx, at.now, placed, &arriving)
}

pub(super) fn place_shown_session(
    at: &Arranging,
    profile: &Profile,
    session_id: &str,
    beside: Option<&Placement>,
) -> Result<(Desktop, String)> {
    let title = session_label_in(at.tx, session_id)?;
    let (target, anchor_pane_id) = shown_session_place(at.tx, profile, session_id, beside)?;
    let pane_id = new_profile_entity_id("pane");
    let request = SessionPlacementRequest {
        session_id: session_id.into(),
        anchor_pane_id,
        title,
        status: PANE_STATUS_READY.into(),
        focus: true,
        ..SessionPlacementRequest::default()
    };
    let placed = place_session_in_tree(at.tx, target, &request, &pane_id)?;
    let desktop = write_arrangement(at.tx, at.now, placed, &HashMap::new())?;
    Ok((desktop, pane_id))
}

/// Beside the tile named, or the session whose ask holds its terminal, or else on the current desktop.
fn shown_session_place(
    tx: &Connection,
    profile: &Profile,
    session_id: &str,
    beside: Option<&Placement>,
) -> Result<(Desktop, String)> {
    if let Some(beside) = beside
        && let Ok(desktop) = load_desktop(tx, &beside.desktop_id)
        && desktop.profile_id == profile.id
        && layouttree::has_leaf(&desktop.tree, &beside.pane_id)
    {
        return Ok((desktop, beside.pane_id.clone()));
    }
    let asker: Option<String> = tx
        .value(
            "SELECT a.session_id FROM terminal_bindings b JOIN asks a ON a.id = b.ask_id
 WHERE b.session_id = ? ORDER BY b.terminal_id LIMIT 1",
            [session_id],
        )
        .optional()?;
    if let Some(asker) = asker
        && let Some(tile) = session_tiles(tx, &asker)?.into_iter().next()
    {
        return Ok((load_desktop(tx, &tile.desktop_id)?, tile.tile_id));
    }
    Ok((load_launch_desktop(tx, profile, "")?, String::new()))
}

pub(crate) struct SessionTile {
    pub desktop_id: String,
    pub tile_id: String,
    pub terminal: String,
}

/// The newest first.
pub(super) fn session_tiles(tx: &Connection, session_id: &str) -> Result<Vec<SessionTile>> {
    let query = "SELECT desktop_id, pane_id, runtime_id FROM desktop_panes WHERE session_id = ? ORDER BY created_at DESC, pane_id DESC";
    let tiles = tx.all(query, [session_id], |row| {
        Ok(SessionTile {
            desktop_id: row.get(0)?,
            tile_id: row.get(1)?,
            terminal: row.get(2)?,
        })
    })?;
    Ok(tiles)
}

/// The first tile with a window of its own, or else the first one.
pub(super) fn shown_session_tile(
    tx: &Connection,
    tiles: Vec<SessionTile>,
) -> Result<Option<(Desktop, String)>> {
    let mut first = None;
    for tile in tiles {
        let desktop = load_desktop(tx, &tile.desktop_id)?;
        if layouttree::popped(&desktop.tree, &tile.tile_id) {
            return Ok(Some((desktop, tile.tile_id)));
        }
        first.get_or_insert((desktop, tile.tile_id));
    }
    Ok(first)
}

pub(crate) fn remove_session_placement(
    tx: &Connection,
    now: &str,
    session_id: &str,
) -> Result<Vec<Desktop>> {
    remove_session_tiles(tx, now, session_id, &HashSet::new())
}

/// The tiles of the terminals in `keep` stay. The answer are the desktops that changed, each as it was left.
pub(crate) fn remove_session_tiles(
    tx: &Connection,
    now: &str,
    session_id: &str,
    keep: &HashSet<attn_protocol::TerminalID>,
) -> Result<Vec<Desktop>> {
    let mut changed: Vec<Desktop> = Vec::new();
    for tile in session_tiles(tx, session_id)? {
        if keep.contains(tile.terminal.as_str()) {
            continue;
        }
        let desktop = remove_tile(tx, now, &tile.desktop_id, &tile.tile_id)?;
        changed.retain(|earlier| earlier.id != desktop.id);
        changed.push(desktop);
    }
    Ok(changed)
}

fn remove_tile(tx: &Connection, now: &str, desktop_id: &str, tile_id: &str) -> Result<Desktop> {
    let left = without_leaf(load_desktop(tx, desktop_id)?, tile_id).ok_or_else(|| {
        let reason =
            format!("pane {tile_id} has a row on desktop {desktop_id} but no leaf in its tree");
        refused(ProfileErrorCode::Invalid, reason)
    })?;
    write_arrangement(tx, now, left, &HashMap::new())
}

/// The desktop and the tile of a terminal.
pub(super) fn terminal_tile(tx: &Connection, terminal: &str) -> Result<Option<(String, String)>> {
    let query = "SELECT desktop_id, pane_id FROM desktop_panes WHERE runtime_id = ?";
    let tile = tx.one(query, [terminal], |row| Ok((row.get(0)?, row.get(1)?)));
    Ok(tile.optional()?)
}

pub(crate) fn require_terminal(terminal: &str) -> Result<()> {
    match terminal {
        "" => Err(StoreError::new(NO_TERMINAL)),
        _ => Ok(()),
    }
}

pub(crate) fn open_session_profile_id(tx: &Connection, session_id: &str) -> Result<String> {
    let found: Option<(String, String)> = tx
        .one(
            "SELECT profile_id, closed_at FROM sessions WHERE id = ?",
            [session_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((profile_id, closed_at)) = found else {
        return Err(no_session(session_id));
    };
    if !closed_at.is_empty() {
        let reason = format!(
            "session {session_id} closed at {closed_at}; closed sessions keep their profile as history"
        );
        return Err(refused(ProfileErrorCode::SessionClosed, reason));
    }
    Ok(profile_id)
}

fn no_session(session_id: &str) -> StoreError {
    let reason = format!("session {} does not exist", quote(session_id));
    refused(ProfileErrorCode::NotFound, reason)
}

impl Files<'_> {
    fn unplace_session(&self, at: SystemTime, session_id: &str) -> Result<()> {
        let tx = self.begin()?;
        remove_session_placement(&tx, &golang::sortable(at), session_id)?;
        self.commit_arrangement(tx, at, None)
    }

    /// Go's unplaceSessionsLocked: removes the tiles of the sessions whose panes `which` selects, each by itself.
    pub(crate) fn unplace_sessions(
        &self,
        reason: &str,
        which: &str,
        params: impl rusqlite::Params,
    ) {
        let query = format!("SELECT DISTINCT session_id FROM desktop_panes WHERE {which}");
        let listed: Result<Vec<String>> = self
            .home()
            .column(&query, params)
            .doing(|| format!("{reason}: listing placed sessions"));
        let session_ids = match listed {
            Ok(ids) => ids,
            Err(err) => return self.store.log(err),
        };
        let at = self.store.clock.wall();
        for id in session_ids {
            if let Err(err) = self.unplace_session(at, &id) {
                self.store.log(format!(
                    "{reason}: removing the pane of session {id}: {err}"
                ));
            }
        }
    }
}

impl Store {
    /// The desktop where a launch would go.
    pub async fn launch_desktop(&self, profile_id: &str, desktop_id: &str) -> Result<Desktop> {
        let (profile_id, desktop_id) = (profile_id.to_string(), desktop_id.to_string());
        let find = move |at: &Arranging| {
            let profile = load_live_profile(at.tx, &profile_id)?;
            let desktop = load_launch_desktop(at.tx, &profile, &desktop_id)?;
            match at.store.unlisted_home(&desktop) {
                true => load_launch_desktop(at.tx, &profile, ""),
                false => Ok(desktop),
            }
        };
        self.0.profiles_read(find).await
    }

    /// Where the desktop or the anchor of the request is gone, the session goes to one that is there, without the focus.
    /// The answer has the new pane's id.
    pub async fn place_launched_session(
        &self,
        mut request: SessionPlacementRequest,
    ) -> Result<(Desktop, String)> {
        let place = move |at: &Arranging| {
            let pane_id = new_profile_entity_id("pane");
            let desktop = place_launched(at, &mut request, &pane_id)?;
            Ok((desktop, pane_id))
        };
        self.0.profiles_tx(place).await
    }

    /// Lets the terminal go too. None when it had no tile.
    pub async fn remove_terminal_tile(
        &self,
        terminal: &str,
        arranged: &'static str,
    ) -> Result<Option<Desktop>> {
        require_terminal(terminal)?;
        let terminal = terminal.to_string();
        let remove = move |at: &Arranging| {
            at.tx.exec(
                "DELETE FROM terminal_bindings WHERE terminal_id = ?",
                [&terminal],
            )?;
            let Some((desktop, tile)) = terminal_tile(at.tx, &terminal)? else {
                return Ok(None);
            };
            let desktop = remove_tile(at.tx, at.now, &desktop, &tile)?;
            let profile = [desktop.profile_id.to_string()];
            append_facts_for_ids(at.tx, arranged, &profile, at.store.clock.wall())?;
            Ok(Some(desktop))
        };
        self.0.profiles_tx(remove).await
    }

    /// Empty for a tile that is no session's, or of no desktop.
    pub async fn tile_profile_id(&self, tile_id: &str) -> Result<ProfileID> {
        let tile_id = tile_id.trim().to_string();
        if tile_id.is_empty() {
            return Ok(ProfileID::default());
        }
        let query = "SELECT d.profile_id FROM desktop_panes p JOIN desktops d ON d.id = p.desktop_id WHERE p.pane_id = ? LIMIT 1";
        let find = move |files: &Files| {
            let found = files.home().scalar_value(query, [&tile_id]).optional()?;
            Ok(found.unwrap_or_default())
        };
        self.0.read(find).await
    }

    pub async fn session_profile_id(&self, session_id: &str) -> Result<ProfileID> {
        let id = session_id.to_string();
        let find = move |files: &Files| {
            let found = files
                .of_session(&id)
                .0
                .scalar_value("SELECT profile_id FROM sessions WHERE id = ?", [&id])
                .optional()?;
            found.ok_or_else(|| no_session(&id))
        };
        self.0.read(find).await
    }

    /// The session's newest tile.
    pub(crate) async fn session_placement(&self, session_id: &str) -> Result<Option<Placement>> {
        let session_id = session_id.to_string();
        let query = "SELECT d.profile_id, p.desktop_id, p.pane_id
			FROM desktop_panes p JOIN desktops d ON d.id = p.desktop_id
			WHERE p.session_id = ? ORDER BY p.created_at DESC, p.pane_id DESC LIMIT 1";
        let find = move |at: &Arranging| {
            let placement = at.tx.one(query, [&session_id], |row| {
                Ok(Placement {
                    profile_id: row.scalar(0)?,
                    desktop_id: row.get(1)?,
                    pane_id: row.get(2)?,
                })
            });
            Ok(placement.optional()?)
        };
        self.0.profiles_read(find).await
    }
}
