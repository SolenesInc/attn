use std::collections::{HashMap, HashSet, VecDeque};

use attn_garden::layouttree::{self, DIRECTION_VERTICAL, RowMove};
use attn_garden::profiles::{self, Desktop, PANE_STATUS_READY, Pane, Profile};
use attn_protocol::{LeafMoved, ProfileErrorCode};
use attn_rt::golang::quote;
use rusqlite::{Connection, OptionalExtension};

use super::place::{first_child_ratio, require_terminal, terminal_tile};
use super::rows::lowest_free_shortcut_slot;
use super::{
    Arranging, SessionPlacementRequest, checked_edit, insert_desktop, load_desktop,
    load_live_profile, new_profile_entity_id, new_split_id, open_session_profile_id,
    place_session_in_tree, refused, write_arrangement,
};
use crate::error::Result;
use crate::launch_desktops::load_or_create_numbered_desktop;
use crate::sql::Sql;
use crate::store::Store;

/// What a move left. The source and the target are one desktop when the leaf stayed on it.
#[derive(Debug, Clone, Default)]
pub struct LeafMove {
    pub source: Desktop,
    pub target: Desktop,
    /// Another id than the leaf had when the target has a leaf of that id already.
    pub final_leaf_id: String,
    pub moved: Vec<LeafMoved>,
}

/// The target is a desktop, or a slot, or neither for a new desktop in the lowest free slot.
#[derive(Debug, Clone, Default)]
pub struct LeafMoveRequest {
    pub source_desktop_id: String,
    pub target_desktop_id: String,
    pub target_shortcut_slot: i64,
    pub use_active_anchor: bool,
    pub leaf_id: String,
    pub anchor_id: String,
    pub direction: String,
    pub before: bool,
    pub leaf_share: f64,
    pub activate: bool,
    pub whole_column: bool,
}

impl LeafMoveRequest {
    fn row_move(&self) -> RowMove {
        RowMove {
            leaf_id: self.leaf_id.clone(),
            anchor_id: self.anchor_id.clone(),
            whole_column: self.whole_column,
            direction: self.direction.clone(),
            before: self.before,
            ratio: first_child_ratio(self.leaf_share, self.before),
        }
    }

    fn check_leaves(&self, source: &Desktop, target: &Desktop) -> Result<()> {
        let missing = |what: &str, id: &str, desktop: &Desktop| {
            let reason = format!(
                "{what} {} does not belong to desktop {}",
                quote(id),
                desktop.id
            );
            Err(refused(ProfileErrorCode::NotFound, reason))
        };
        if !layouttree::has_leaf(&source.tree, &self.leaf_id) {
            return missing("leaf", &self.leaf_id, source);
        }
        if !self.anchor_id.is_empty() && !layouttree::has_leaf(&target.tree, &self.anchor_id) {
            return missing("anchor", &self.anchor_id, target);
        }
        Ok(())
    }
}

/// Where a tile went, and whether its terminal had none before, or its desktop was not there.
#[derive(Debug, Clone, Default)]
pub struct DesktopMove {
    pub leaf_move: LeafMove,
    pub placed: bool,
    pub created: bool,
}

struct Follower {
    pane_id: String,
    beside_pane_id: String,
}

fn move_within_desktop(at: &Arranging, request: &LeafMoveRequest) -> Result<LeafMove> {
    let shift = |desktop: Desktop| {
        request.check_leaves(&desktop, &desktop)?;
        let tree = layouttree::move_within_row(&desktop.tree, &request.row_move(), new_split_id)
            .ok_or_else(|| {
                let reason = format!(
                    "leaf {} could not move beside {} on desktop {}",
                    quote(&request.leaf_id),
                    quote(&request.anchor_id),
                    desktop.id
                );
                refused(ProfileErrorCode::Invalid, reason)
            })?;
        let mut desktop = Desktop { tree, ..desktop };
        if request.activate {
            desktop.active_pane_id.clone_from(&request.leaf_id);
        }
        Ok(desktop)
    };
    let desktop = checked_edit(at, &request.source_desktop_id, shift)?;
    Ok(LeafMove {
        source: desktop.clone(),
        target: desktop,
        final_leaf_id: request.leaf_id.clone(),
        moved: Vec::new(),
    })
}

fn move_destination(
    at: &Arranging,
    profile_id: &str,
    request: &LeafMoveRequest,
) -> Result<Desktop> {
    let id = match (&request.target_desktop_id[..], request.target_shortcut_slot) {
        ("", 0) => {
            let slot = lowest_free_shortcut_slot(at.tx, profile_id)?;
            return insert_desktop(at.tx, at.now, profile_id, "", slot);
        }
        ("", slot) => {
            profiles::validate_shortcut_slot(slot)?;
            profiles::numbered_desktop_id(profile_id, slot)
        }
        (id, 0) => id.into(),
        _ => {
            return Err(refused(
                ProfileErrorCode::Invalid,
                "a move needs a target desktop or shortcut slot, not both",
            ));
        }
    };
    let (desktop, _) = load_or_create_numbered_desktop(at.tx, at.now, profile_id, &id)?;
    Ok(desktop)
}

fn load_move_ends(at: &Arranging, request: &LeafMoveRequest) -> Result<(Desktop, Desktop)> {
    let source = load_desktop(at.tx, &request.source_desktop_id)?;
    let target = move_destination(at, source.profile_id.as_str(), request)?;
    if source.profile_id != target.profile_id {
        let reason = format!(
            "desktop {} belongs to profile {} and desktop {} to profile {}; a move between desktops cannot change membership",
            source.id, source.profile_id, target.id, target.profile_id
        );
        return Err(refused(ProfileErrorCode::CrossProfile, reason));
    }
    load_live_profile(at.tx, source.profile_id.as_str())?;
    Ok((source, target))
}

fn move_group(
    at: &Arranging,
    mut request: LeafMoveRequest,
    dispatchers: &HashMap<String, String>,
) -> Result<LeafMove> {
    if request.source_desktop_id == request.target_desktop_id && !request.use_active_anchor {
        return move_within_desktop(at, &request);
    }
    let (source, target) = load_move_ends(at, &request)?;
    request.target_desktop_id.clone_from(&target.id);
    if request.use_active_anchor {
        request.anchor_id.clone_from(&target.active_pane_id);
        request.direction = DIRECTION_VERTICAL.into();
    }
    if source.id == target.id {
        if !layouttree::has_leaf(&source.tree, &request.leaf_id) {
            let leaf = quote(&request.leaf_id);
            let reason = format!("leaf {leaf} does not belong to desktop {}", source.id);
            return Err(refused(ProfileErrorCode::NotFound, reason));
        }
        return Ok(LeafMove {
            source,
            target,
            final_leaf_id: request.leaf_id,
            moved: Vec::new(),
        });
    }
    let followers = followers_of_move(&source, &request, dispatchers);
    move_between_desktops(at, source, target, &request, &followers)
}

/// A move that several leaves make one after the other.
struct Carrying<'a> {
    tx: &'a Connection,
    source: Desktop,
    target: Desktop,
    /// When each pane that arrives was made, by its id on the target.
    arrivals: HashMap<String, String>,
    new_ids: HashMap<String, String>,
    moved: Vec<LeafMoved>,
}

impl Carrying<'_> {
    /// The leaf's id on the target.
    fn carry(&mut self, request: &LeafMoveRequest) -> Result<String> {
        let (source, target) = (&mut self.source, &mut self.target);
        request.check_leaves(source, target)?;
        let suffix = uuid::Uuid::new_v4().to_string();
        let moved = layouttree::move_between_rows(
            &source.tree,
            &target.tree,
            &request.row_move(),
            &suffix,
            new_split_id,
        );
        let moved = moved.ok_or_else(|| {
            let reason = format!(
                "leaf {} could not move from desktop {} beside {} on desktop {}",
                quote(&request.leaf_id),
                source.id,
                quote(&request.anchor_id),
                target.id
            );
            refused(ProfileErrorCode::Invalid, reason)
        })?;
        (source.tree, target.tree) = (moved.source_layout, moved.target_layout);
        let mut final_leaf_id = String::new();
        for leaf in moved.moved {
            hand_over_pane(source, target, &leaf.from, &leaf.to);
            if leaf.from == request.leaf_id {
                final_leaf_id.clone_from(&leaf.to);
            }
            let created_at: Option<String> = self
                .tx
                .value(
                    "SELECT created_at FROM desktop_panes WHERE pane_id = ?",
                    [&leaf.from],
                )
                .optional()?;
            let created_at = created_at.unwrap_or_default();
            self.arrivals.insert(leaf.to.clone(), created_at);
            self.new_ids.insert(leaf.from.clone(), leaf.to.clone());
            self.moved.push(LeafMoved {
                from_desktop_id: source.id.clone(),
                from_leaf_id: leaf.from,
                to_desktop_id: target.id.clone(),
                to_leaf_id: leaf.to,
            });
        }
        if request.activate {
            target.active_pane_id.clone_from(&final_leaf_id);
        }
        Ok(final_leaf_id)
    }
}

fn hand_over_pane(source: &mut Desktop, target: &mut Desktop, leaf_id: &str, final_leaf_id: &str) {
    let leaves = source.panes.extract_if(.., |pane| pane.pane_id == leaf_id);
    target.panes.extend(leaves.map(|pane| Pane {
        pane_id: final_leaf_id.into(),
        ..pane
    }));
}

fn move_between_desktops(
    at: &Arranging,
    source: Desktop,
    target: Desktop,
    request: &LeafMoveRequest,
    followers: &[Follower],
) -> Result<LeafMove> {
    let mut carrying = Carrying {
        tx: at.tx,
        source,
        target,
        arrivals: HashMap::new(),
        new_ids: HashMap::new(),
        moved: Vec::new(),
    };
    let final_leaf_id = carrying.carry(request)?;
    let beside_the_same = |a: &Follower, b: &Follower| a.beside_pane_id == b.beside_pane_id;
    for group in followers.chunk_by(beside_the_same) {
        for follower in group.iter().rev() {
            if carrying.new_ids.contains_key(&follower.pane_id) {
                continue;
            }
            let Some(anchor_id) = carrying.new_ids.get(&follower.beside_pane_id).cloned() else {
                let reason = format!(
                    "delegate pane {} has no moved dispatcher pane {}",
                    quote(&follower.pane_id),
                    quote(&follower.beside_pane_id)
                );
                return Err(refused(ProfileErrorCode::Invalid, reason));
            };
            carrying.carry(&LeafMoveRequest {
                leaf_id: follower.pane_id.clone(),
                anchor_id,
                direction: DIRECTION_VERTICAL.into(),
                ..LeafMoveRequest::default()
            })?;
        }
    }
    Ok(LeafMove {
        source: write_arrangement(at.tx, at.now, carrying.source, &HashMap::new())?,
        target: write_arrangement(at.tx, at.now, carrying.target, &carrying.arrivals)?,
        final_leaf_id,
        moved: carrying.moved,
    })
}

/// The panes of the sessions that those in the moved leaves dispatched, and those they dispatched in turn.
fn followers_of_move(
    source: &Desktop,
    request: &LeafMoveRequest,
    dispatchers: &HashMap<String, String>,
) -> Vec<Follower> {
    if !request.whole_column {
        return followers_of_leaf(source, &request.leaf_id, dispatchers);
    }
    let Some(at) = layouttree::column_of(&source.tree, &request.leaf_id) else {
        return Vec::new();
    };
    let leaves = layouttree::leaf_ids(layouttree::columns(&source.tree)[at]);
    let followers = |leaf: &String| followers_of_leaf(source, leaf, dispatchers);
    leaves.iter().flat_map(followers).collect()
}

fn followers_of_leaf(
    source: &Desktop,
    root_pane_id: &str,
    dispatchers: &HashMap<String, String>,
) -> Vec<Follower> {
    let panes: HashMap<&str, &Pane> = source
        .panes
        .iter()
        .map(|pane| (&pane.pane_id[..], pane))
        .collect();
    let root = panes.get(root_pane_id);
    let Some(root) = root.filter(|root| !root.session_id.is_empty()) else {
        return Vec::new();
    };
    let mut delegates: HashMap<&str, Vec<&Pane>> = HashMap::new();
    for leaf_id in layouttree::leaf_ids(&source.tree) {
        let Some(pane) = panes.get(&leaf_id[..]) else {
            continue;
        };
        let dispatcher = dispatchers.get(pane.session_id.as_str());
        if let Some(dispatcher) = dispatcher.filter(|id| !id.is_empty()) {
            delegates.entry(dispatcher).or_default().push(pane);
        }
    }
    let mut followers = Vec::new();
    let mut seen = HashSet::from([root.session_id.as_str()]);
    let mut ahead = VecDeque::from([*root]);
    while let Some(dispatcher) = ahead.pop_front() {
        for pane in delegates
            .get(dispatcher.session_id.as_str())
            .into_iter()
            .flatten()
        {
            if seen.insert(pane.session_id.as_str()) {
                ahead.push_back(pane);
                followers.push(Follower {
                    pane_id: pane.pane_id.clone(),
                    beside_pane_id: dispatcher.pane_id.clone(),
                });
            }
        }
    }
    followers
}

/// The desktop that what moves goes to, and whether it was made now. Only a numbered one is made.
fn desktop_in_profile(
    at: &Arranging,
    profile_id: &str,
    id: &str,
    moving: &str,
) -> Result<(Desktop, bool)> {
    let (desktop, created) = load_or_create_numbered_desktop(at.tx, at.now, profile_id, id)?;
    if desktop.profile_id.as_str() != profile_id {
        let reason = format!(
            "desktop {} belongs to profile {}, and {moving} to profile {profile_id}; a move between desktops cannot change membership",
            desktop.id, desktop.profile_id
        );
        return Err(refused(ProfileErrorCode::CrossProfile, reason));
    }
    Ok((desktop, created))
}

fn move_terminal(
    at: &Arranging,
    terminal: String,
    session_id: String,
    target_desktop_id: &str,
    title: String,
) -> Result<DesktopMove> {
    let profile_id = open_session_profile_id(at.tx, &session_id)?;
    let moving = format!("session {session_id}");
    let (target, created) = desktop_in_profile(at, &profile_id, target_desktop_id, &moving)?;
    let profile = load_live_profile(at.tx, &profile_id)?;
    let Some((desktop_id, tile_id)) = terminal_tile(at.tx, &terminal)? else {
        let pane_id = new_profile_entity_id("pane");
        let request = SessionPlacementRequest {
            session_id,
            runtime_id: terminal,
            direction: DIRECTION_VERTICAL.into(),
            title,
            status: PANE_STATUS_READY.into(),
            ..SessionPlacementRequest::default()
        };
        let placed = place_session_in_tree(at.tx, target, &request, &pane_id)?;
        return Ok(DesktopMove {
            leaf_move: LeafMove {
                target: write_arrangement(at.tx, at.now, placed, &HashMap::new())?,
                final_leaf_id: pane_id,
                ..LeafMove::default()
            },
            placed: true,
            created,
        });
    };
    Ok(DesktopMove {
        leaf_move: move_beside_active(at, &desktop_id, tile_id, target, &profile)?,
        placed: false,
        created,
    })
}

fn move_tile(
    at: &Arranging,
    source_desktop_id: &str,
    tile_id: String,
    target_desktop_id: &str,
) -> Result<DesktopMove> {
    let source = load_desktop(at.tx, source_desktop_id)?;
    let profile = load_live_profile(at.tx, source.profile_id.as_str())?;
    let moving = format!("tile {tile_id}");
    let (target, created) =
        desktop_in_profile(at, profile.id.as_str(), target_desktop_id, &moving)?;
    Ok(DesktopMove {
        leaf_move: move_beside_active(at, source_desktop_id, tile_id, target, &profile)?,
        placed: false,
        created,
    })
}

/// Takes the tile beside the target's active one. The desktop that the user sees keeps its active tile. No source and
/// nothing moved when the tile is on the target already.
fn move_beside_active(
    at: &Arranging,
    source_desktop_id: &str,
    tile_id: String,
    target: Desktop,
    profile: &Profile,
) -> Result<LeafMove> {
    if source_desktop_id == target.id {
        return Ok(LeafMove {
            target,
            final_leaf_id: tile_id,
            ..LeafMove::default()
        });
    }
    let source = load_desktop(at.tx, source_desktop_id)?;
    let request = LeafMoveRequest {
        activate: source.active_pane_id == tile_id && target.id != profile.current_desktop_id,
        leaf_id: tile_id,
        anchor_id: target.active_pane_id.clone(),
        direction: DIRECTION_VERTICAL.into(),
        ..LeafMoveRequest::default()
    };
    move_between_desktops(at, source, target, &request, &[])
}

impl Store {
    pub(crate) async fn move_leaf(&self, request: LeafMoveRequest) -> Result<LeafMove> {
        self.move_leaf_group(request, HashMap::new()).await
    }

    /// `dispatchers` name who dispatched each session. Those on the source desktop that a moved session dispatched go
    /// with it to another desktop, each beside its dispatcher.
    pub(crate) async fn move_leaf_group(
        &self,
        request: LeafMoveRequest,
        dispatchers: HashMap<String, String>,
    ) -> Result<LeafMove> {
        let move_group = move |at: &Arranging| move_group(at, request, &dispatchers);
        self.0.profiles_move_tx(|done| Some(done), move_group).await
    }

    /// Takes the terminal's tile to the desktop, or makes one there when it has none.
    pub async fn move_terminal_to_desktop(
        &self,
        terminal: &str,
        session_id: &str,
        target_desktop_id: &str,
        title: &str,
    ) -> Result<DesktopMove> {
        require_terminal(terminal)?;
        let [terminal, session, target, title] =
            [terminal, session_id, target_desktop_id, title].map(str::to_string);
        let to_desktop = move |at: &Arranging| move_terminal(at, terminal, session, &target, title);
        self.0
            .profiles_move_tx(|done| Some(&done.leaf_move), to_desktop)
            .await
    }

    pub(crate) async fn move_tile_to_desktop(
        &self,
        source_desktop_id: &str,
        tile_id: &str,
        target_desktop_id: &str,
    ) -> Result<DesktopMove> {
        let [source, tile, target] =
            [source_desktop_id, tile_id, target_desktop_id].map(str::to_string);
        let to_desktop = move |at: &Arranging| move_tile(at, &source, tile, &target);
        self.0
            .profiles_move_tx(|done| Some(&done.leaf_move), to_desktop)
            .await
    }
}
