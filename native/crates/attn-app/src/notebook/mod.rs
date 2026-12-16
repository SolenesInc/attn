//! The notebook: the user's folder of markdown notes, read and edited fullscreen or in an
//! editor tile beside the terminals.

pub(crate) mod agent;
pub(crate) mod collab;
mod editor;
mod file_kind;
mod finder;
mod io;
pub(crate) mod links;
mod live;
mod live_docs;
mod model;
mod outline;
mod params;
pub(crate) mod review;
mod root_picker;
mod view;

use attn_client::Connection;
use attn_protocol::{
    DesktopDockTileMessage, FsUnwatchMessage, FsWatchMessage, FsWatchResultMessage,
};
use rune::Tx;

pub(crate) use finder::take_keyboard as finder_takes_keyboard;
pub use model::Notebook;
pub(crate) use root_picker::{
    overlay as root_picker_overlay, switch as switch_root, trigger as root_picker,
};
pub(crate) use view::{fullscreen, tile_body};

use io::{Place, write};
use model::{Doc, Home, Surface, SurfaceId};
pub(crate) use params::Params;

use crate::State;
use crate::opener::NOTEBOOK_ROOT;
use crate::requests::Refused;
use crate::shell::Layer;

/// How long after the last keystroke an edit saves itself.
const AUTOSAVE_S: f64 = 0.7;
/// How long "Saved" shows after a save.
const SAVED_S: f64 = 2.5;
/// The share of the desktop a new editor tile takes.
const TILE_SHARE: f64 = 0.4;

/// The canonical absolute `(path, host)` of an open document when its root is known.
pub(crate) fn doc_target_of(
    facts: &attn_client::Facts,
    open: &model::Open,
) -> Option<(String, Option<String>)> {
    match &open.home {
        Home::Folder(root) => Some((model::join_posix(root, &open.path), None)),
        Home::Notebook(root) => {
            let root = root.clone().or_else(|| notebook_root_of(facts))?;
            Some((model::join_posix(&root, &open.path), None))
        }
        Home::Tile { host, root } => Some((model::join_posix(root, &open.path), host.clone())),
    }
}

/// The `(path, host)` passed to daemon `doc_collab_*` / `live_doc_open` commands for surface `id`.
pub(crate) fn doc_wire_target(state: &State, id: &SurfaceId) -> Option<(String, Option<String>)> {
    let open = state.notebook.surface(id)?.open()?;
    if let Some(target) = doc_target_of(&state.facts, open) {
        return Some(target);
    }
    matches!(open.home, Home::Notebook(_)).then(|| (open.path.clone(), None))
}

/// The profile's notebook folder, as the daemon resolved it.
pub(crate) fn notebook_root(state: &State) -> Option<String> {
    notebook_root_of(&state.facts)
}

pub(crate) fn notebook_root_of(facts: &attn_client::Facts) -> Option<String> {
    facts
        .settings
        .get(NOTEBOOK_ROOT)
        .filter(|r| !r.is_empty())
        .cloned()
}

pub(crate) fn notebook_root_for_path(
    settings: &std::collections::BTreeMap<String, String>,
    path: &str,
) -> Option<String> {
    let root = settings.get(NOTEBOOK_ROOT)?.trim_end_matches('/');
    if root.is_empty() {
        return None;
    }
    path.strip_prefix(root)?
        .starts_with('/')
        .then(|| root.to_owned())
}

/// Opens the notebook over the whole window, on the file it showed last.
pub(crate) fn open_fullscreen(state: &mut State, tx: &mut Tx) {
    state.window.layer = Some(Layer::Notebook);
    if state.notebook.fullscreen.is_none() {
        start_fullscreen(state, tx);
    }
}

fn start_fullscreen(state: &mut State, tx: &mut Tx) {
    let id = SurfaceId::Fullscreen;
    collab::forget(state, &id);
    live_docs::cancel_attach(state, &id);
    let changes = changes_of(state, None);
    state.notebook.fullscreen = Some(Surface::new(None, notebook_root(state), changes));
    io::list(state, &id, "", tx);
    match state.notebook.last_path.clone() {
        Some(path) => io::read(state, &id, path, tx),
        None => open_preferred(state, tx),
    }
}

/// Closes the fullscreen notebook once its edit is saved.
pub(crate) fn close_fullscreen(state: &mut State, tx: &mut Tx) {
    io::leave_then(state, &SurfaceId::Fullscreen, tx, |state, _| {
        collab::forget(state, &SurfaceId::Fullscreen);
        live_docs::cancel_attach(state, &SurfaceId::Fullscreen);
        state.notebook.fullscreen = None;
        if state.window.layer == Some(Layer::Notebook) {
            state.window.layer = None;
        }
    });
}

/// The first of the preferred notes that reads, else the first file of the root.
fn open_preferred(state: &mut State, tx: &mut Tx) {
    let id = SurfaceId::Fullscreen;
    let mut paths = io::PREFERRED
        .iter()
        .map(|p| (*p).to_owned())
        .collect::<Vec<_>>();
    paths.reverse();
    try_next(state, id, paths, tx);
}

fn try_next(state: &mut State, id: SurfaceId, mut paths: Vec<String>, tx: &mut Tx) {
    let Some(path) = paths.pop() else {
        return first_file(state, id, tx);
    };
    let asked = path.clone();
    state.ask(
        move |request_id| attn_protocol::FsReadMessage {
            path: asked,
            request_id: Some(request_id),
            ..attn_protocol::FsReadMessage::new()
        },
        move |state, answer, tx| {
            let read = answer
                .outcome()
                .ok()
                .and_then(|r| r.parse::<attn_protocol::FsReadResultMessage>())
                .and_then(|r| r.result);
            if !matches!(
                state.notebook.surface(&id).map(|s| &s.doc),
                Some(Doc::Empty)
            ) {
                return;
            }
            match read {
                Some(_) => io::read(state, &id, path, tx),
                None => try_next(state, id, paths, tx),
            }
        },
        tx,
    );
}

fn first_file(state: &mut State, id: SurfaceId, tx: &mut Tx) {
    state.ask(
        |request_id| attn_protocol::FsListMessage {
            request_id: Some(request_id),
            ..attn_protocol::FsListMessage::new()
        },
        move |state, answer, tx| {
            let first = answer
                .parse::<attn_protocol::FsListResultMessage>()
                .and_then(|r| r.entries)
                .and_then(|e| e.into_iter().find(|e| !e.is_dir));
            if let Some(first) = first
                && matches!(
                    state.notebook.surface(&id).map(|s| &s.doc),
                    Some(Doc::Empty)
                )
            {
                io::read(state, &id, first.path, tx);
            }
        },
        tx,
    );
}

/// Docks an editor tile beside the active leaf, rooted at the agent on screen's folder when
/// that is not the notebook.
pub(crate) fn open_tile(state: &mut State, tx: &mut Tx) {
    let root = tile_root(state);
    open_tile_at(state, Params { root, path: None }, tx);
}

/// Docks an editor tile beside the active tile, rooted at `params.root` with `params.path`
/// open.
pub(crate) fn open_tile_at(state: &mut State, params: Params, tx: &mut Tx) {
    let Some(desktop) = state.facts.current_desktop().map(|d| d.id.clone()) else {
        return;
    };
    let tile_id = format!("notebook-tile-{}", uuid::Uuid::new_v4());
    let docked = (desktop.clone(), tile_id.clone());
    state.act(
        move |request_id| DesktopDockTileMessage {
            request_id,
            desktop_id: desktop,
            tile_id,
            tile_kind: "notebook".into(),
            tile_params: (params.root.is_some() || params.path.is_some()).then(|| params.wire()),
            tile_session_id: None,
            anchor_id: None,
            edge: "right".into(),
            tile_share: Some(TILE_SHARE),
            ..DesktopDockTileMessage::new()
        },
        Refused::Prefixed("Could not open the notebook"),
        move |state, _, tx| {
            let (desktop, tile) = docked;
            state.window.show_desktop(tx);
            crate::desktop::show_leaf(state, &desktop, &tile, tx);
        },
        tx,
    );
}

/// Shows the tile on screen that holds the Notebook's note `path`, switching a markdown tile
/// into Edit mode when needed.
pub(crate) fn show_note(state: &mut State, path: &str, tx: &mut Tx) -> bool {
    let desktop = crate::desktop::drawn_desktop(state).map(|d| d.id.clone());
    let Some(desktop_id) = desktop else {
        return false;
    };
    let full = notebook_root(state).map(|r| format!("{}/{path}", r.trim_end_matches('/')));
    let md_tile = full.as_deref().and_then(|full| {
        state
            .facts
            .desktops
            .iter()
            .find(|d| d.id == desktop_id)?
            .leaves()
            .into_iter()
            .find_map(|leaf| {
                let ("markdown", params) = leaf.tile()? else {
                    return None;
                };
                let tile_path = crate::markdown::path_from_params(params)?;
                if tile_path != full || crate::markdown::host_from_params(params).is_some() {
                    return None;
                }
                Some(leaf.id.clone())
            })
    });
    if let Some(tile) = md_tile {
        crate::desktop::show_leaf(state, &desktop_id, &tile, tx);
        return true;
    }
    let shown = shown_tiles(state)
        .into_iter()
        .find(|(_, params, pinned, _)| {
            !*pinned && params.root.is_none() && params.path.as_deref() == Some(path)
        });
    let Some((tile, _, _, _)) = shown else {
        return false;
    };
    crate::desktop::show_leaf(state, &desktop_id, &tile, tx);
    true
}

/// Resolved absolute paths (with optional outpost host) of markdown files currently open across
/// notebook surfaces.
pub(crate) fn open_markdown_paths(state: &State) -> Vec<(String, Option<String>)> {
    let mut out = Vec::new();
    for surface in state
        .notebook
        .fullscreen
        .iter()
        .chain(state.notebook.tiles.values())
    {
        let Some(open) = surface.open() else {
            continue;
        };
        if open.kind != file_kind::FileKind::Markdown {
            continue;
        }
        if let Some(entry) = doc_target_of(&state.facts, open)
            && !out.contains(&entry)
        {
            out.push(entry);
        }
    }
    out
}

fn split_markdown_path(path: &str) -> Params {
    match path.rsplit_once('/') {
        Some(("", name)) => Params {
            root: Some("/".to_owned()),
            path: Some(name.to_owned()),
        },
        Some((dir, name)) => Params {
            root: Some(dir.to_owned()),
            path: Some(name.to_owned()),
        },
        None => Params {
            root: None,
            path: Some(path.to_owned()),
        },
    }
}

fn params_for_markdown_file(state: &State, path: &str, host: Option<&str>) -> Params {
    if host.is_none()
        && let Some(nb_root) = notebook_root(state)
    {
        let base = nb_root.trim_end_matches('/');
        let prefix = format!("{base}/");
        if let Some(rel) = path.strip_prefix(&prefix)
            && !rel.is_empty()
            && rel.ends_with(".md")
        {
            return Params {
                root: None,
                path: Some(rel.to_owned()),
            };
        }
    }
    split_markdown_path(path)
}

/// Puts the caret at the start of 1-based line `line` of the Notebook's note `path` once an
/// editor shows it.
pub(crate) fn land_caret(state: &mut State, path: String, line: usize) {
    state.notebook.landing.insert(path, line);
}

fn land_carets(state: &mut State, tx: &mut Tx) -> bool {
    if state.notebook.landing.is_empty() {
        return false;
    }
    let landed: Vec<(String, String, usize)> = state
        .notebook
        .surfaces()
        .filter_map(|(id, surface)| {
            let open = surface.open()?;
            let model::Draft::Note(editor) = &open.draft else {
                return None;
            };
            let line = *state.notebook.landing.get(&open.path)?;
            (matches!(open.home, model::Home::Notebook(_)) && line <= editor.doc.len())
                .then(|| (open.path.clone(), view::key(&id, "editor"), line))
        })
        .collect();
    for (path, key, line) in &landed {
        state.notebook.landing.remove(path);
        reveal_line(state, key, Some(*line), tx);
    }
    !landed.is_empty()
}

/// The folder of the local agent the window shows, unless it is the notebook.
fn tile_root(state: &State) -> Option<String> {
    let session = crate::opener::behind_screen(state)?;
    if session.host.as_deref().is_some_and(|h| !h.is_empty()) {
        return None;
    }
    let directory = session.directory.trim().to_owned();
    (!directory.is_empty() && Some(&directory) != notebook_root(state).as_ref())
        .then_some(directory)
}

pub(super) fn resolved_watch_root(state: &State, root: &str) -> String {
    state
        .notebook
        .watches
        .get(&(root.to_owned(), None))
        .and_then(Option::as_deref)
        .unwrap_or(root)
        .to_owned()
}

fn changes_of(state: &State, root: Option<&str>) -> u64 {
    let key = match root {
        Some(root) => resolved_watch_root(state, root),
        None => notebook_root(state).unwrap_or_default(),
    };
    state.facts.file_changes.get(&key).copied().unwrap_or(0)
}

/// The tiles this window shows in the editor: folder `notebook` tiles and plain `markdown` tiles
/// (pinned to their file, both home and outpost; reviews and views render in their own readers).
fn shown_tiles(state: &State) -> Vec<(String, Params, bool, Option<String>)> {
    let Some((desktop, leaves)) = crate::desktop::drawn_leaves(state) else {
        return Vec::new();
    };
    if leaves.is_empty() {
        return Vec::new();
    }
    desktop
        .leaves()
        .into_iter()
        .filter_map(|leaf| {
            if !leaves.contains(&leaf.id) {
                return None;
            }
            match leaf.tile()? {
                ("notebook", params) => Some((leaf.id.clone(), Params::parse(params), false, None)),
                ("markdown", params) => {
                    let key = attn_client::TileKey {
                        desktop: desktop.id.clone(),
                        tile: leaf.id.clone(),
                    };
                    let content = state.facts.tile_contents.get(&key);
                    let existing = state.notebook.tiles.get(&leaf.id);
                    let keep_dirty = existing.and_then(Surface::open).is_some_and(|o| {
                        o.live.is_some()
                            || o.dirty()
                            || o.save.writing.is_some()
                            || o.save.conflict.is_some()
                    });
                    let (path, host) =
                        match crate::markdown::plain_markdown_tile(params, content, keep_dirty) {
                            Some(found) => found,
                            None if content.is_none() && existing.is_some() => (
                                crate::markdown::path_from_params(params)?,
                                crate::markdown::host_from_params(params),
                            ),
                            None => return None,
                        };
                    let mapped = params_for_markdown_file(state, &path, host.as_deref());
                    Some((leaf.id.clone(), mapped, true, host))
                }
                _ => None,
            }
        })
        .collect()
}

/// Keeps every surface in step with the window: a tile that comes on screen opens its file or
/// takes back its edit, a tile that leaves saves its edit on the way out, files that changed
/// on disk are read again, and edits save themselves a moment after the last keystroke.
pub(crate) fn follow(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    if state.facts.connection != Connection::Connected {
        state.notebook.watches.clear();
        return false;
    }
    let before = state.notebook.revision;
    let mut changed = place_tiles(state, tx);
    changed |= hand_settled_to_main(state);
    changed |= bring_forward(state, tx);
    changed |= follow_watches(state, tx);
    changed |= follow_notebook(state, tx);
    changed |= land_carets(state, tx);
    let ids: Vec<SurfaceId> = state
        .notebook
        .fullscreen
        .iter()
        .map(|_| SurfaceId::Fullscreen)
        .chain(state.notebook.tiles.keys().cloned().map(SurfaceId::Tile))
        .collect();
    for id in ids {
        changed |= follow_disk(state, &id, now, tx);
        changed |= follow_save(state, &id, now, tx);
        follow_links(state, &id, tx);
    }
    live_docs::follow(state, tx);
    changed |= agent::follow(state, now);
    state.notebook.revision = before + u64::from(changed);
    changed
}

fn place_tiles(state: &mut State, tx: &mut Tx) -> bool {
    let drawn = crate::desktop::drawn_desktop(state);
    let may_show = drawn.is_some_and(|d| {
        d.leaves()
            .iter()
            .any(|l| matches!(l.tile(), Some(("notebook" | "markdown", _))))
    });
    let has_tile_agent = state
        .notebook
        .agents
        .keys()
        .chain(state.notebook.collab.keys())
        .any(|id| matches!(id, SurfaceId::Tile(_)));
    if state.notebook.tiles.is_empty() && !may_show && !has_tile_agent {
        return false;
    }
    let drawn_owner = drawn.map(|d| (state.facts.profiles.selected.clone(), d.id.clone()));
    let shown = shown_tiles(state);
    let leaving: Vec<String> = state
        .notebook
        .tiles
        .iter()
        .filter(|(id, surface)| {
            !shown.iter().any(|(s, params, pinned, host)| {
                s == *id
                    && params.root == surface.root
                    && *pinned == surface.pinned
                    && *host == surface.host
                    && (!*pinned || params.path.as_deref() == surface.path())
            })
        })
        .map(|(id, _)| id.clone())
        .collect();
    let mut changed = !leaving.is_empty();
    for tile in leaving {
        live_docs::flush(state, &SurfaceId::Tile(tile.clone()));
        let owner = state.notebook.tile_owners.remove(&tile);
        let Some(surface) = state.notebook.tiles.remove(&tile) else {
            let sid = SurfaceId::Tile(tile);
            agent::forget(state, &sid, tx);
            collab::forget(state, &sid);
            continue;
        };
        let keep_agent = tile_exists_same_file(state, &tile, &surface, owner.as_ref());
        let sid = SurfaceId::Tile(tile.clone());
        if !keep_agent {
            agent::forget(state, &sid, tx);
            collab::forget(state, &sid);
        } else {
            agent::hide_popovers(state, &sid, owner.clone());
            collab::hide_popovers(state, &sid, owner);
        }
        state
            .notebook
            .after_save
            .remove(&SurfaceId::Tile(tile.clone()));
        if let Doc::Open(open) = surface.doc {
            shelve(state, tile, surface.host, surface.root, *open, tx);
        }
    }
    let has_offscreen_tile_agent = state
        .notebook
        .agents
        .keys()
        .chain(state.notebook.collab.keys())
        .any(|id| matches!(id, SurfaceId::Tile(t) if !state.notebook.tiles.contains_key(t)));
    let desktops_ptr = std::sync::Arc::as_ptr(&state.facts.desktops) as usize;
    if has_offscreen_tile_agent && desktops_ptr != state.notebook.last_agents_prune_desktops {
        state.notebook.last_agents_prune_desktops = desktops_ptr;
        let selected = &state.facts.profiles.selected;
        let desktops = &state.facts.desktops;
        let tiles = &state.notebook.tiles;
        let owns_offscreen = |id: &SurfaceId, owner: Option<&(String, String)>| match id {
            SurfaceId::Fullscreen => true,
            SurfaceId::Tile(tile) if tiles.contains_key(tile) => true,
            SurfaceId::Tile(tile) => owner.is_some_and(|(profile, desktop_id)| {
                profile == selected
                    && desktops.iter().any(|d| {
                        d.id == *desktop_id
                            && (d.profile_id.is_empty() || d.profile_id == *profile)
                            && d.leaves().iter().any(|l| l.id == *tile)
                    })
            }),
        };
        state
            .notebook
            .agents
            .retain(|id, agent| owns_offscreen(id, agent.owner.as_ref()));
        state
            .notebook
            .collab
            .retain(|id, ui| owns_offscreen(id, ui.owner.as_ref()));
    }
    for (tile, params, pinned, host) in shown {
        if let Some(owner) = drawn_owner.as_ref() {
            state
                .notebook
                .tile_owners
                .insert(tile.clone(), owner.clone());
        }
        if state.notebook.tiles.contains_key(&tile) {
            continue;
        }
        changed = true;
        let is_tile_doc = pinned && (host.is_some() || params.root.is_some());
        let changes = if is_tile_doc {
            0
        } else {
            changes_of(state, params.root.as_deref())
        };
        let mut surface = Surface::new(params.root.clone(), notebook_root(state), changes);
        surface.host.clone_from(&host);
        surface.pinned = pinned;
        let returning = state.notebook.shelf.take_newest(
            &tile,
            host.as_deref(),
            params.root.as_deref(),
            pinned.then_some(params.path.as_deref()).flatten(),
        );
        state.notebook.tiles.insert(tile.clone(), surface);
        let id = SurfaceId::Tile(tile.clone());
        if !pinned {
            io::list(state, &id, "", tx);
        }
        match (returning, params.path) {
            (Some(open), _) => show_returning(state, &tile, open, tx),
            (None, Some(path)) => {
                if is_tile_doc
                    && seed_tile_surface(
                        state,
                        &tile,
                        host.as_deref(),
                        params.root.as_deref(),
                        &path,
                    )
                {
                    if file_kind::file_kind(&path) == file_kind::FileKind::Markdown {
                        collab::probe(state, &id, tx);
                    }
                } else {
                    io::read(state, &id, path, tx);
                }
            }
            (None, None) => finder::open(state, id.clone(), tx),
        }
        if state
            .notebook
            .agents
            .get(&id)
            .is_some_and(|a| a.comment.is_some() && a.owner.as_ref() == drawn_owner.as_ref())
            && crate::desktop::drawn_desktop(state).is_some_and(|d| d.active_pane_id == tile)
        {
            tx.focus_when_shown(view::key(&id, "comment.field"), false);
        }
    }
    changed
}

fn tile_exists_same_file(
    state: &State,
    tile: &str,
    surface: &Surface,
    owner: Option<&(String, String)>,
) -> bool {
    let Some((profile_id, desktop_id)) = owner else {
        return false;
    };
    if *profile_id != state.facts.profiles.selected {
        return false;
    }
    state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == *desktop_id && (d.profile_id.is_empty() || d.profile_id == *profile_id))
        .into_iter()
        .flat_map(|d| d.leaves())
        .find(|l| l.id == tile)
        .and_then(|l| l.tile())
        .is_some_and(|(kind, params)| match (kind, surface.pinned) {
            ("notebook", false) => Params::parse(params).root == surface.root,
            ("markdown", true) => {
                let Some(path) = crate::markdown::path_from_params(params) else {
                    return false;
                };
                let host = crate::markdown::host_from_params(params);
                let mapped = params_for_markdown_file(state, &path, host.as_deref());
                mapped.root == surface.root
                    && host == surface.host
                    && mapped.path.as_deref() == surface.path()
            }
            _ => false,
        })
}

fn tile_content_for<'a>(state: &'a State, tile: &str) -> Option<&'a attn_client::TileContent> {
    let desktop = crate::desktop::drawn_desktop(state)?;
    state.facts.tile_contents.get(&attn_client::TileKey {
        desktop: desktop.id.clone(),
        tile: tile.to_owned(),
    })
}

fn cached_matches_tile(
    cached: &attn_client::TileContent,
    host: Option<&str>,
    root: &str,
    path: &str,
) -> bool {
    cached.message.host.as_deref().filter(|h| !h.is_empty()) == host
        && cached.message.path == model::join_posix(root, path)
}

fn seed_tile_surface(
    state: &mut State,
    tile: &str,
    host: Option<&str>,
    root: Option<&str>,
    path: &str,
) -> bool {
    let Some(cached) = tile_content_for(state, tile).cloned() else {
        return false;
    };
    let root_str = root.unwrap_or("/");
    if !cached_matches_tile(&cached, host, root_str, path) {
        return false;
    }
    let Some(surface) = state.notebook.tiles.get_mut(tile) else {
        return false;
    };
    surface.tile_content_rev = cached.revision;
    if surface.open().is_some_and(|o| o.live.is_some()) {
        return false;
    }
    if let Some(error) = cached.message.error.as_deref().filter(|e| !e.is_empty()) {
        surface.doc = Doc::Failed {
            path: path.to_owned(),
            error: error.to_owned(),
        };
        return true;
    }
    let hash = cached.message.hash.clone().unwrap_or_default();
    let home = Home::Tile {
        host: host.map(str::to_owned),
        root: root_str.to_owned(),
    };
    let kind = file_kind::file_kind(path);
    surface.show(model::Open::read(
        home,
        path.to_owned(),
        kind,
        cached.message.content.clone(),
        hash,
    ));
    true
}

/// Keeps the edit of a tile that left the screen until it is on disk: it saves now unless a
/// save is in flight or the person has a conflict to settle first.
fn shelve(
    state: &mut State,
    tile: String,
    host: Option<String>,
    root: Option<String>,
    open: model::Open,
    tx: &mut Tx,
) {
    let (writing, conflict) = (open.save.writing.is_some(), open.save.conflict.is_some());
    if !(open.dirty() || writing || conflict) {
        return;
    }
    let save = open.dirty() && !writing && !conflict;
    let id = state.notebook.shelf.put(tile, host, root, open);
    if save {
        write(state, Place::Shelf(id), None, tx);
    }
}

/// Shows `open`, the edit of tile `tile` back from the shelf or another window, on the tile's
/// surface, which drops any answer for what it was loading.
fn show_returning(state: &mut State, tile: &str, open: model::Open, tx: &mut Tx) {
    let Some(surface) = state.notebook.tiles.get_mut(tile) else {
        return;
    };
    if let Home::Notebook(read_in) = &open.home {
        surface.notebook.clone_from(read_in);
    }
    surface.load += 1;
    let is_markdown = open.kind == file_kind::FileKind::Markdown;
    let backlinks = (is_markdown && surface.on_notebook()).then(|| open.path.clone());
    surface.show(open);
    let sid = SurfaceId::Tile(tile.to_owned());
    if let Some(path) = backlinks {
        io::backlinks(state, &sid, path, tx);
    }
    if is_markdown {
        collab::probe(state, &sid, tx);
    }
}

/// A tile window keeps the edit of a tile it no longer shows only while its save is in flight;
/// then the main window takes it, so a save that failed or conflicted is never left in a window
/// the person cannot see.
fn hand_settled_to_main(state: &mut State) -> bool {
    if state.window.tile.is_none() {
        return false;
    }
    let settled = state.notebook.shelf.settled();
    for id in &settled {
        if let Some(shelved) = state.notebook.shelf.remove(*id) {
            let (tile, host, root, open) = shelved.into_parts();
            let handed = open.hand();
            crate::desktop::to_main(
                state,
                Box::new(move |state: &mut State, tx: &mut Tx| {
                    take(state, tile, host, root, handed.open(), tx)
                }),
            );
        }
    }
    !settled.is_empty()
}

/// The main window takes the edit a tile window settled: it waits on the shelf, saving again
/// if it can, and its tile shows it once the tile is on screen here showing what disk holds;
/// the window says why when it conflicts and the tile cannot show it yet.
fn take(
    state: &mut State,
    tile: String,
    host: Option<String>,
    root: Option<String>,
    open: model::Open,
    tx: &mut Tx,
) {
    let notice = open
        .save
        .conflict
        .is_some()
        .then(|| io::save_notice(&open))
        .flatten();
    shelve(state, tile.clone(), host, root, open, tx);
    state.notebook.revision += 1;
    if !show_settled(state, &tile, tx)
        && let Some(notice) = notice
    {
        state.window.notify(notice, tx);
    }
}

/// Each tile on screen showing what disk holds shows the edit of it that waits for the person.
fn bring_forward(state: &mut State, tx: &mut Tx) -> bool {
    let tiles: Vec<String> = state.notebook.tiles.keys().cloned().collect();
    let mut changed = false;
    for tile in tiles {
        changed |= show_settled(state, &tile, tx);
    }
    changed
}

/// Shows on tile `tile` its oldest shelved edit with no save in flight, in place of what disk
/// holds, when the tile shows nothing else.
fn show_settled(state: &mut State, tile: &str, tx: &mut Tx) -> bool {
    let Some(surface) = state.notebook.tiles.get(tile) else {
        return false;
    };
    let shows_disk = surface.open().is_none_or(|o| {
        o.live.is_none() && !o.dirty() && o.save.writing.is_none() && o.save.conflict.is_none()
    });
    if !shows_disk {
        return false;
    }
    let host = surface.host.clone();
    let root = surface.root.clone();
    let pinned_path = surface
        .pinned
        .then(|| surface.path().map(str::to_owned))
        .flatten();
    let Some(open) = state.notebook.shelf.take_settled(
        tile,
        host.as_deref(),
        root.as_deref(),
        pinned_path.as_deref(),
    ) else {
        return false;
    };
    show_returning(state, tile, open, tx);
    true
}

/// Watches each folder or pinned single file an on-screen tile reads outside the notebook, and
/// stops watching the ones no tile reads.
fn follow_watches(state: &mut State, tx: &mut Tx) -> bool {
    let notebook = notebook_root(state);
    let wanted: Vec<(String, Option<String>)> = state
        .notebook
        .tiles
        .values()
        .filter_map(|s| {
            if s.is_tile_doc() {
                return None;
            }
            let root = s.root.clone()?;
            if Some(&root) == notebook.as_ref() {
                return None;
            }
            Some((root, None))
        })
        .collect();
    let stale: Vec<_> = state
        .notebook
        .watches
        .iter()
        .filter(|(key, _)| !wanted.contains(key))
        .map(|(k, resolved)| (k.clone(), resolved.clone()))
        .collect();
    let mut changed = false;
    for (key, resolved) in stale {
        state.notebook.watches.remove(&key);
        if let Some(resolved) = resolved {
            unwatch(state, resolved, key.1, tx);
        }
        changed = true;
    }
    for key in wanted {
        if state.notebook.watches.contains_key(&key) {
            continue;
        }
        state.notebook.watches.insert(key.clone(), None);
        changed = true;
        let (asked_root, asked_path) = key.clone();
        state.ask(
            move |request_id| FsWatchMessage {
                root: Some(asked_root),
                path: asked_path,
                request_id: Some(request_id),
                ..FsWatchMessage::new()
            },
            move |state, answer, tx| {
                let Some(resolved) = answer
                    .parse::<FsWatchResultMessage>()
                    .filter(|r| r.success)
                    .and_then(|r| r.root)
                    .filter(|r| !r.is_empty())
                else {
                    return;
                };
                match state.notebook.watches.get_mut(&key) {
                    Some(slot) => {
                        *slot = Some(resolved);
                        state.notebook.revision += 1;
                    }
                    None => unwatch(state, resolved, key.1, tx),
                }
            },
            tx,
        );
    }
    changed
}

fn unwatch(state: &mut State, root: String, path: Option<String>, tx: &mut Tx) {
    state.ask(
        move |request_id| FsUnwatchMessage {
            root: Some(root),
            path,
            request_id: Some(request_id),
            ..FsUnwatchMessage::new()
        },
        |_, _, _| {},
        tx,
    );
}

/// Moves each surface on the profile's notebook to the folder the notebook is now, once its
/// edit is saved into the folder it was read from. A surface whose save conflicts or fails
/// stays until the user settles it.
fn follow_notebook(state: &mut State, tx: &mut Tx) -> bool {
    let now = notebook_root(state);
    let notebook = &state.notebook;
    let moving: Vec<SurfaceId> = notebook
        .fullscreen
        .iter()
        .map(|s| (SurfaceId::Fullscreen, s))
        .chain(
            notebook
                .tiles
                .iter()
                .map(|(t, s)| (SurfaceId::Tile(t.clone()), s)),
        )
        .filter(|(id, s)| {
            s.on_notebook()
                && s.notebook != now
                && !notebook.after_save.contains_key(id)
                && s.open().is_none_or(|o| {
                    o.save.conflict.is_none()
                        && o.save.error.is_none()
                        && o.live.is_none_or(|key| notebook.live.settled(key))
                })
        })
        .map(|(id, _)| id)
        .collect();
    let changed = !moving.is_empty();
    for id in moving {
        let reopened = id.clone();
        io::leave_then(state, &id, tx, move |state, tx| match reopened {
            SurfaceId::Fullscreen => start_fullscreen(state, tx),
            SurfaceId::Tile(tile) => {
                let sid = SurfaceId::Tile(tile.clone());
                collab::forget(state, &sid);
                live_docs::cancel_attach(state, &sid);
                state.notebook.tiles.remove(&tile);
                place_tiles(state, tx);
            }
        });
    }
    changed
}

/// Lists the tree again and reads the open file when files under the surface's folder changed.
fn follow_disk(state: &mut State, id: &SurfaceId, now: f64, tx: &mut Tx) -> bool {
    let Some(surface) = state.notebook.surface(id) else {
        return false;
    };
    if surface.is_tile_doc() {
        return follow_tile_surface(state, id, now, tx);
    }
    let now = changes_of(state, surface.root.as_deref());
    if now == surface.changes {
        return false;
    }
    let pinned = surface.pinned;
    let folders: Vec<String> = if pinned {
        Vec::new()
    } else {
        std::iter::once(String::new())
            .chain(surface.tree.expanded.iter().cloned())
            .collect()
    };
    if let Some(surface) = state.notebook.surface_mut(id) {
        surface.changes = now;
        if let Some(model::Open {
            draft: model::Draft::Note(editor),
            ..
        }) = surface.open_mut()
        {
            editor.links_generation += 1;
            editor.checked.clear();
            editor.links_revision = None;
        }
    }
    for folder in folders {
        io::list(state, id, &folder, tx);
    }
    io::follow_disk(state, id, tx);
    true
}

fn follow_tile_surface(state: &mut State, id: &SurfaceId, now: f64, tx: &mut Tx) -> bool {
    let SurfaceId::Tile(tile) = id else {
        return false;
    };
    let Some(surface) = state.notebook.surface(id) else {
        return false;
    };
    let Some(cached_ref) = tile_content_for(state, tile) else {
        return false;
    };
    if cached_ref.revision == surface.tile_content_rev {
        return false;
    }
    let host = surface.host.clone();
    let root = surface.root.clone().unwrap_or_else(|| "/".to_owned());
    let path = surface
        .path()
        .map(str::to_owned)
        .or_else(|| split_markdown_path(&cached_ref.message.path).path)
        .unwrap_or_default();
    if path.is_empty() || !cached_matches_tile(cached_ref, host.as_deref(), &root, &path) {
        return false;
    }
    let cached = cached_ref.clone();
    let Some(surface) = state.notebook.surface_mut(id) else {
        return false;
    };
    surface.tile_content_rev = cached.revision;
    if surface.open().is_some_and(|o| o.live.is_some()) {
        return false;
    }
    if let Some(error) = cached.message.error.as_deref().filter(|e| !e.is_empty()) {
        match &mut surface.doc {
            Doc::Open(open)
                if open.dirty() || open.save.writing.is_some() || open.save.conflict.is_some() =>
            {
                open.save.error = Some(error.to_owned());
                open.edited_at = None;
            }
            _ => {
                surface.load += 1;
                surface.doc = Doc::Failed {
                    path,
                    error: error.to_owned(),
                };
            }
        }
        return true;
    }
    let hash = cached.message.hash.clone().unwrap_or_default();
    match &mut surface.doc {
        Doc::Open(open) => {
            if open.live.is_some() {
                return false;
            }
            let had_error = open.save.error.take().is_some();
            if !open.dirty()
                && open.save.writing.is_none()
                && open.save.conflict.is_none()
                && (!hash.is_empty() && open.hash != hash
                    || hash.is_empty() && open.disk != cached.message.content)
            {
                let editor_key = view::key(id, "editor");
                let had_cell = match &open.draft {
                    model::Draft::Note(editor) => editor.active_table_cell_key(&editor_key),
                    model::Draft::Field(_) => None,
                };
                open.reread(cached.message.content.clone(), hash);
                restore_table_focus(state, id, had_cell, tx);
                return true;
            }
            if had_error
                && open.dirty()
                && open.save.writing.is_none()
                && open.save.conflict.is_none()
            {
                open.edited_at = Some(now);
            }
            had_error
        }
        Doc::Loading { .. } if hash.is_empty() => false,
        Doc::Failed { .. } | Doc::Loading { .. } | Doc::Empty => {
            let kind = file_kind::file_kind(&path);
            let home = Home::Tile { host, root };
            surface.load += 1;
            surface.show(model::Open::read(
                home,
                path,
                kind,
                cached.message.content.clone(),
                hash,
            ));
            if kind == file_kind::FileKind::Markdown {
                collab::probe(state, id, tx);
            }
            true
        }
        _ => false,
    }
}

/// Saves an edit a moment after its last keystroke, and lets "Saved" fade.
fn follow_save(state: &mut State, id: &SurfaceId, now: f64, tx: &mut Tx) -> bool {
    let host_offline = state
        .notebook
        .surface(id)
        .and_then(|s| s.host.as_deref())
        .is_some_and(|host| {
            state.facts.outposts.iter().any(|o| o.id == host)
                && crate::outpost::home_reach(Some(host), &state.facts.outposts).offline()
        });
    let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut) else {
        return false;
    };
    let mut changed = false;
    if let Some(at) = open.save.saved_at {
        if now >= at + SAVED_S {
            open.save.saved_at = None;
            changed = true;
        } else {
            tx.wake_at(at + SAVED_S);
        }
    }
    let due = !host_offline
        && open.edited_at.is_some()
        && open.save.writing.is_none()
        && open.save.conflict.is_none()
        && open.dirty();
    if !due {
        return changed;
    }
    let at = open.edited_at.unwrap_or(now) + AUTOSAVE_S;
    if now < at {
        tx.wake_at(at);
        return changed;
    }
    open.edited_at = None;
    write(state, Place::Surface(id.clone()), None, tx);
    true
}

/// Notes that the surface's edit changed now, so it saves itself once typing pauses.
pub(crate) fn edited(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let now = tx.clock();
    if let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut) {
        open.edited_at = Some(now);
        open.save.saved_at = None;
    }
    tx.wake_at(now + AUTOSAVE_S);
}

/// Saves the edit over whatever disk holds now, as the user chose.
pub(crate) fn overwrite(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(open) = state.notebook.surface(id).and_then(Surface::open) else {
        return;
    };
    let base = open.save.conflict.clone().unwrap_or(None);
    write(state, Place::Surface(id.clone()), Some(base), tx);
}

/// Drops the edit and reads what disk holds now.
pub(crate) fn reload(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(path) = state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .map(|o| o.path.clone())
    else {
        return;
    };
    if let Some(surface) = state.notebook.surface_mut(id) {
        surface.doc = Doc::Empty;
    }
    io::read(state, id, path, tx);
}

/// Opens the note finder for the notebook surface in front, if there is one.
pub(crate) fn find_note(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = finder::target(state) else {
        return false;
    };
    finder::open(state, id, tx);
    true
}

/// The keys a notebook names: finding a note, showing the files pane, moving to the next edit
/// to review, and choosing the note's agent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Keys {
    pub(crate) find: Option<String>,
    pub(crate) files: Option<String>,
    pub(crate) next_review: Option<String>,
    pub(crate) choose_agent: Option<String>,
    pub(crate) back: Option<String>,
    pub(crate) forward: Option<String>,
    pub(crate) send_marks: Option<String>,
}

impl Keys {
    pub(crate) fn of(keymap: &crate::keymap::Keymap) -> Keys {
        let key_of = |action: &crate::Action| keymap.binding(action).map(|b| keymap.label(b));
        Keys {
            find: key_of(&crate::Action::FileOpen),
            files: key_of(&crate::Action::NotebookToggleFiles),
            next_review: key_of(&crate::Action::NotebookNextReview),
            choose_agent: key_of(&crate::Action::NotebookChooseAgent),
            back: key_of(&crate::Action::SessionHistoryBack),
            forward: key_of(&crate::Action::SessionHistoryForward),
            send_marks: key_of(&crate::Action::MarkdownSendAnnotations),
        }
    }
}

/// Shows on the fullscreen Notebook the typing of live document slot `slot` that its note could
/// not take.
pub(crate) fn show_unkept(state: &mut State, slot: u64, tx: &mut Tx) {
    live_docs::show_unkept(state, slot, tx);
}

/// The connection to the daemon ended, and with it every live document's client.
pub(crate) fn disconnected(state: &mut State) {
    live_docs::disconnected(state);
}

/// A live document's own message for one of this window's editors; false for anything else.
pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    collab::receive(state, reply, tx) || live_docs::receive(state, reply, tx)
}

/// Whether the keys act on any editor surface (fullscreen, folder editor tile, or markdown tile
/// in Edit mode).
pub(crate) fn keys_act_on_one(state: &State) -> bool {
    finder::active_surface(state).is_some()
}

/// Whether the acting editor surface owns a folder tree and note finder (excludes pinned
/// single-file markdown tiles).
pub(crate) fn can_browse_files(state: &State) -> bool {
    finder::target(state).is_some()
}

/// Walks the acting notebook surface's back/forward note history. Returns true when handled.
pub(crate) fn walk_history(state: &mut State, delta: isize, tx: &mut Tx) -> bool {
    let focused = tx
        .focused()
        .and_then(|f| f.strip_prefix("notebook."))
        .map(|rest| match rest.strip_prefix("tile.") {
            Some(tile) => SurfaceId::Tile(tile.split('.').next().unwrap_or_default().to_owned()),
            None => SurfaceId::Fullscreen,
        })
        .filter(|id| state.notebook.surface(id).is_some_and(|s| !s.pinned));
    let Some(id) = focused.or_else(|| finder::target(state)) else {
        return false;
    };
    walk_history_in(state, &id, delta, tx) || matches!(id, SurfaceId::Fullscreen)
}

pub(crate) fn walk_history_in(
    state: &mut State,
    id: &SurfaceId,
    delta: isize,
    tx: &mut Tx,
) -> bool {
    let Some(surface) = state.notebook.surface(id) else {
        return false;
    };
    if surface.pinned {
        return false;
    }
    let has_target = if delta < 0 {
        surface.history.back_target().is_some()
    } else {
        surface.history.forward_target().is_some()
    };
    if !has_target {
        return false;
    }
    let moved = id.clone();
    io::leave_then(state, id, tx, move |state, tx| {
        let Some(surface) = state.notebook.surface_mut(&moved) else {
            return;
        };
        let current = surface.path().map(str::to_owned);
        let target = if delta < 0 {
            surface.history.go_back(current)
        } else {
            surface.history.go_forward(current)
        };
        if let Some(target) = target {
            state.notebook.revision += 1;
            io::read_with(state, &moved, target, io::Nav::History, tx);
        }
    });
    true
}

/// Shows the files pane of the notebook the keys act on and moves the keyboard into it: to the
/// open note's first heading, else to its "On this page" part. From the note, it moves into the
/// pane already shown; from anywhere else, or when the pane holds nothing to move to, it hides
/// the pane and gives the keyboard back to the note. `false` when the keys act on no notebook.
pub(crate) fn toggle_files(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = finder::target(state) else {
        return false;
    };
    let editor = view::key(&id, "editor");
    let in_note = tx
        .focused()
        .is_some_and(|f| f == editor.as_str() || editor::margin::holds(&editor, f));
    let Some(surface) = state.notebook.surface_mut(&id) else {
        return false;
    };
    let into = surface
        .open()
        .filter(|o| o.kind == file_kind::FileKind::Markdown)
        .map(|o| {
            let headed =
                !surface.folds.outline_closed && !outline::outline(&o.draft.text()).is_empty();
            view::key(&id, if headed { "outline.0" } else { "outline" })
        });
    let shown = surface.folds.tree == Some(true);
    match into {
        Some(into) if !shown || in_note => {
            surface.folds.tree = Some(true);
            tx.focus_when_shown(into, true);
        }
        None if !shown => surface.folds.tree = Some(true),
        _ => {
            surface.folds.tree = Some(false);
            back_to_the_note(state, &editor, tx);
        }
    }
    true
}

/// Gives the keyboard back to the editor keyed `key`, keeping focus inside the active grid cell
/// when a table editor is open.
fn back_to_the_note(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key) {
        if let Some(cell) = editor.active_table_cell_key(key) {
            editor.focused = false;
            tx.focus_when_shown(cell, false);
        } else {
            editor.focused = true;
            tx.focus(key.to_owned(), false);
        }
    }
    state.notebook.revision += 1;
}

/// Keeps keyboard focus valid after an external or remote document update clamps or closes an
/// open inline table grid whose cell previously held focus.
pub(crate) fn restore_table_focus(
    state: &mut State,
    id: &SurfaceId,
    had_cell: Option<String>,
    tx: &mut Tx,
) {
    let Some(prev_cell) = had_cell else {
        return;
    };
    if tx.focused() != Some(prev_cell.as_str()) {
        return;
    }
    let key = view::key(id, "editor");
    let Some(editor) = editor_of_mut(state, &key) else {
        return;
    };
    match editor.active_table_cell_key(&key) {
        Some(next) if next != prev_cell => tx.focus_when_shown(next, false),
        Some(_) => {}
        None => {
            editor.focused = true;
            tx.focus(key, false);
        }
    }
}

/// The refinements menu and the sessions list of each note that has one open, for the window's
/// layers.
pub(crate) fn refine_menus(state: &State, t: &attn_ui::Tokens) -> Vec<rune::El> {
    let mut layers = editor::margin::menus(state, t);
    layers.extend(agent::menus(state, t));
    layers.extend(collab::menus(state, t));
    layers
}

/// Whether the keys act inside the Notebook: its fullscreen page, or an editor tile that holds
/// the keyboard.
pub(crate) fn in_notebook(state: &State, tx: &Tx) -> bool {
    state.window.layer == Some(crate::shell::Layer::Notebook)
        || tx
            .focused()
            .is_some_and(|f| f.starts_with("notebook.tile."))
}

/// Opens the comment bar on the selection of the editor keyed `key`.
pub(crate) fn comment_in(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(id) = surface_of_editor(key) {
        agent::start(state, &id, tx);
    }
}

pub(crate) fn mark_in(
    state: &mut State,
    key: &str,
    saying: crate::markdown::marks::Saying,
    tx: &mut Tx,
) {
    if let Some(id) = surface_of_editor(key) {
        agent::queue_mark(state, &id, saying, tx);
    }
}

pub(crate) fn remove_mark_in(state: &mut State, key: &str, mark_id: &str, tx: &mut Tx) {
    if let Some(id) = surface_of_editor(key) {
        agent::remove_marks(state, &id, &[mark_id.to_owned()], tx);
    }
}

pub(crate) fn reveal_mark(state: &mut State, tile: &str, mark_id: &str, tx: &mut Tx) -> bool {
    let id = SurfaceId::Tile(tile.to_owned());
    let key = view::key(&id, "editor");
    let pos = agent::open_file_uri(&state.facts, &state.notebook, &id)
        .and_then(|uri| state.drafts.get(&uri))
        .zip(editor_of(state, &key))
        .and_then(|(draft, editor)| editor.first_mark_pos(Some(draft), mark_id));
    let Some(editor) = editor_of_mut(state, &key) else {
        return false;
    };
    if let Some(pos) = pos {
        if let Some(lines) = editor.composite_block(pos.line) {
            if matches!(
                editor.kinds().get(lines.start),
                Some(editor::markdown::LineKind::Table { .. })
            ) {
                editor.open_table_raw(lines.start, pos);
            } else {
                editor.open_block_at(lines.start, pos);
            }
        } else {
            editor.focused = true;
            editor.move_to(pos, false);
        }
        let row = format!("{key}.line.{}", editor.doc.id(pos.line));
        tx.scroll_into_view(row);
        tx.focus(key, false);
        state.notebook.revision += 1;
    }
    true
}

/// The surface whose editor is keyed `key`.
fn surface_of_editor(key: &str) -> Option<SurfaceId> {
    let rest = key.strip_suffix(".editor")?;
    if rest == "notebook" {
        return Some(SurfaceId::Fullscreen);
    }
    rest.strip_prefix("notebook.tile.")
        .map(|tile| SurfaceId::Tile(tile.to_owned()))
}

pub(crate) fn editor_of<'a>(state: &'a State, key: &str) -> Option<&'a editor::Editor> {
    let id = surface_of_editor(key)?;
    match &state.notebook.surface(&id)?.open()?.draft {
        model::Draft::Note(editor) => Some(editor),
        model::Draft::Field(_) => None,
    }
}

pub(crate) fn editor_of_mut<'a>(state: &'a mut State, key: &str) -> Option<&'a mut editor::Editor> {
    let id = surface_of_editor(key)?;
    match &mut state.notebook.surface_mut(&id)?.open_mut()?.draft {
        model::Draft::Note(editor) => Some(editor),
        model::Draft::Field(_) => None,
    }
}

/// The editor keyed `key` changed: its surface saves once typing pauses.
pub(crate) fn edited_editor(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key)
        && editor::margin::selected_range(editor).is_none()
    {
        editor.margin.menu = None;
    }
    let Some(id) = surface_of_editor(key) else {
        return;
    };
    live_docs::flush(state, &id);
    let dirty = state
        .notebook
        .surface(&id)
        .and_then(Surface::open)
        .is_some_and(model::Open::dirty);
    if dirty {
        edited(state, &id, tx);
    } else {
        state.notebook.revision += 1;
    }
}

/// Follows `href` from the note the editor keyed `key` shows: another note opens in the same
/// surface, an anchor scrolls to its heading, anything else opens outside.
pub(crate) fn follow_link(state: &mut State, key: &str, href: &str, tx: &mut Tx) {
    let Some(id) = surface_of_editor(key) else {
        return;
    };
    let Some(path) = state
        .notebook
        .surface(&id)
        .and_then(Surface::open)
        .map(|o| o.path.clone())
    else {
        return;
    };
    let (pinned, on_notebook, host, root) = match state.notebook.surface(&id) {
        Some(surface) => {
            let root = if surface.host.is_some() {
                surface.root.clone().or_else(|| Some("/".to_owned()))
            } else {
                io::root(state, surface).or_else(|| notebook_root(state))
            };
            (
                surface.pinned,
                surface.on_notebook(),
                surface.host.clone(),
                root,
            )
        }
        None => return,
    };
    if pinned {
        let Some(root) = root else {
            return;
        };
        let doc_abs = model::join_posix(&root, &path);
        match crate::markdown::links::resolve_with_root(
            &doc_abs,
            on_notebook.then_some(root.as_str()),
            href,
        ) {
            Some(crate::markdown::links::Target::Fragment(anchor)) => {
                scroll_to_heading(state, key, &anchor, tx);
            }
            Some(crate::markdown::links::Target::External(url)) => {
                let in_tile = crate::markdown::links::wants_browser_tile(tx);
                crate::markdown::links::open_external(state, &url, in_tile, tx)
            }
            Some(crate::markdown::links::Target::Artifact { id, state: at }) => {
                crate::asks::artifacts::open(state, id, at, true, tx)
            }
            Some(crate::markdown::links::Target::Local(abs)) => {
                let session = agent::of(state, &id).map(|s| s.id.clone());
                let machines = crate::machine::Machines::of(&state.facts);
                let away = crate::markdown::links::Away::of(&machines, host.as_deref());
                if crate::markdown::links::is_markdown(&abs) {
                    if away.is_some() {
                        crate::markdown::links::open_file(state, abs, away.as_ref(), session, tx);
                    } else {
                        crate::opener::open_markdown(state, abs, None, session, tx);
                    }
                } else if let Some(away) = away {
                    state.window.notify(
                        format!(
                            "{abs} is on {}; only markdown files open from there",
                            away.name
                        ),
                        tx,
                    );
                } else {
                    crate::markdown::links::open_file(state, abs, None, session, tx);
                }
            }
            None => {}
        }
        return;
    }
    match links::resolve(href, links::note_dir(&path)) {
        links::NoteLink::Note { path: target, .. } if target != path => {
            io::open(state, &id, target, tx);
        }
        links::NoteLink::Note {
            anchor: Some(anchor),
            ..
        }
        | links::NoteLink::Fragment(anchor) => {
            scroll_to_heading(state, key, &anchor, tx);
        }
        links::NoteLink::Note { .. } => {}
        links::NoteLink::External(url)
            if crate::markdown::links::is_web(&url)
                && crate::markdown::links::wants_browser_tile(tx) =>
        {
            crate::markdown::links::open_external(state, &url, true, tx)
        }
        links::NoteLink::External(url) if !url.is_empty() => {
            let machines = crate::machine::Machines::of(&state.facts);
            match crate::markdown::links::file_url(&url)
                .and_then(|path| machines.refuse_open(&path, None))
            {
                Some(refusal) => state.window.notify(refusal, tx),
                None => drop(tx.open_uri(&url)),
            }
        }
        links::NoteLink::External(_) => {}
    }
}

/// Follows a link from a context menu or inactive link run inside the editor keyed `document.view`.
pub(crate) fn follow_document_link(
    state: &mut State,
    document: &crate::markdown::links::Document,
    href: &str,
    tx: &mut Tx,
) {
    if let Some(target) = crate::markdown::ids::subject(href) {
        crate::markdown::ids::open(state, target, tx);
        return;
    }
    let is_notebook_note = surface_of_editor(&document.view)
        .and_then(|id| state.notebook.surface(&id))
        .filter(|s| !s.pinned)
        .and_then(|s| s.open())
        .is_some_and(|o| {
            matches!(
                links::resolve(href, links::note_dir(&o.path)),
                links::NoteLink::Note { .. }
            )
        });
    if !is_notebook_note && !document.verdict(href).follows {
        return;
    }
    follow_link(state, &document.view, href, tx);
}

/// Link metadata for the note in the editor keyed `key`, and whether the surface is a pinned
/// single-file markdown tile (where plain clicks follow links).
pub(crate) fn document_of_editor(
    state: &State,
    key: &str,
) -> Option<(crate::markdown::links::Document, bool)> {
    let id = surface_of_editor(key)?;
    let surface = state.notebook.surface(&id)?;
    let open = surface.open()?;
    let on_notebook = surface.on_notebook();
    let root = if surface.host.is_some() {
        surface.root.clone().unwrap_or_else(|| "/".to_owned())
    } else {
        io::root(state, surface).or_else(|| notebook_root(state))?
    };
    let path = model::join_posix(&root, &open.path);
    let machines = crate::machine::Machines::of(&state.facts);
    let away = crate::markdown::links::Away::of(&machines, surface.host.as_deref());
    let doc = crate::markdown::links::Document {
        path,
        session: None,
        away,
        view: key.to_owned(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: state.readings.ids.clone(),
        placed: Vec::new(),
        notebook_root: on_notebook.then_some(root),
    };
    Some((doc, surface.pinned))
}

/// Puts the caret on the heading `anchor` names and scrolls it to the top, counting repeated
/// headings identically to `markdown::anchors::heading_keys` (`setup`, `setup-1`, `setup-2`).
fn scroll_to_heading(state: &mut State, key: &str, anchor: &str, tx: &mut Tx) {
    let Some(editor) = editor_of(state, key) else {
        return;
    };
    let source = editor.text();
    let decoded = percent_encoding::percent_decode_str(anchor).decode_utf8_lossy();
    let want = decoded.as_ref();
    let slug = crate::markdown::anchors::slug(want);
    let line = crate::markdown::anchors::heading_keys(&source)
        .into_iter()
        .find(|(_, key_slug)| key_slug == want || *key_slug == slug)
        .map(|(offset, _)| source[..offset].bytes().filter(|&b| b == b'\n').count() + 1)
        .or_else(|| {
            outline::outline(&source)
                .into_iter()
                .find(|h| links::heading_slug(&h.text) == slug || h.text.eq_ignore_ascii_case(want))
                .map(|h| h.line)
        });
    reveal_line(state, key, line, tx);
}

/// Scrolls tile `tile`'s editor to the next (`forward`) or previous visible top-level heading,
/// including headings outside the mounted virtual window and skipping collapsed `<details>` bodies.
pub(crate) fn step_tile_heading(state: &State, tile: &str, forward: bool, tx: &mut Tx) {
    let Some(surface) = state.notebook.tiles.get(tile) else {
        return;
    };
    let key = view::key(&SurfaceId::Tile(tile.to_owned()), "editor");
    let Some(editor) = editor_of(state, &key) else {
        return;
    };
    let source = editor.text();
    let kinds = editor.kinds();
    let headings: Vec<usize> = crate::markdown::anchors::heading_keys(&source)
        .into_iter()
        .map(|(offset, _)| source[..offset].bytes().filter(|&b| b == b'\n').count())
        .filter(|&line| {
            !matches!(
                kinds.get(line),
                Some(editor::markdown::LineKind::Details { lines, .. }) if !editor.touches(lines)
            )
        })
        .collect();
    if headings.is_empty() {
        return;
    }
    let top = editor.visible_rows.start;
    let target = if forward {
        if headings[0] == 0 && surface.scroll_y.get() <= 1.0 {
            Some(0)
        } else {
            headings.into_iter().find(|&line| line > top)
        }
    } else {
        headings.into_iter().rev().find(|&line| line < top)
    };
    if let Some(line) = target {
        tx.scroll_key_to(format!("{key}.line.{}", editor.doc.id(line)), 0.0);
    }
}

pub(crate) fn open_tile_find(state: &mut State, tile: &str, tx: &mut Tx) -> bool {
    let key = view::key(&SurfaceId::Tile(tile.to_owned()), "editor");
    let Some(editor) = editor_of_mut(state, &key) else {
        return false;
    };
    if editor.focused || editor.table_grid_active() {
        editor::find::open(editor, &key, tx);
    } else {
        editor::find::open_for_reader(editor, &key, tx);
    }
    state.notebook.revision += 1;
    true
}

pub(crate) fn step_tile_find(state: &mut State, tile: &str, forward: bool, tx: &mut Tx) -> bool {
    let key = view::key(&SurfaceId::Tile(tile.to_owned()), "editor");
    let Some(editor) = editor_of_mut(state, &key) else {
        return false;
    };
    if editor.find.is_none() {
        return false;
    }
    editor.find_next(!forward);
    let id = editor.doc.id(editor.doc.caret.line);
    tx.scroll_into_view(format!("{key}.line.{id}"));
    state.notebook.revision += 1;
    true
}

pub(crate) fn close_tile_find(state: &mut State, tile: &str, tx: &mut Tx) -> bool {
    let key = view::key(&SurfaceId::Tile(tile.to_owned()), "editor");
    if editor_of(state, &key).is_none_or(|e| e.find.is_none()) {
        return false;
    }
    editor::find::close(state, &key, editor_of_mut, tx);
    true
}

pub(crate) fn focus_tile_editor(state: &mut State, tile: &str, tx: &mut Tx) -> bool {
    let key = view::key(&SurfaceId::Tile(tile.to_owned()), "editor");
    let Some(editor) = editor_of_mut(state, &key) else {
        return false;
    };
    editor.focused = true;
    tx.focus(key, false);
    state.notebook.revision += 1;
    true
}

/// Puts the caret on the surface's `index`th outline heading and scrolls it to the top.
pub(crate) fn reveal_heading(state: &mut State, id: &SurfaceId, index: usize, tx: &mut Tx) {
    let key = view::key(id, "editor");
    let line = editor_of(state, &key)
        .and_then(|editor| outline::outline(&editor.text()).into_iter().nth(index))
        .map(|h| h.line);
    reveal_line(state, &key, line, tx);
}

fn reveal_line(state: &mut State, key: &str, line: Option<usize>, tx: &mut Tx) {
    if let (Some(line), Some(editor)) = (line, editor_of_mut(state, key)) {
        let line = line - 1;
        editor.move_to(editor::Pos::new(line, 0), false);
        editor.focused = true;
        let row = format!("{key}.line.{}", editor.doc.id(line));
        tx.scroll_into_view(row.clone());
        tx.scroll_key_to(row, 0.0);
        tx.focus(key.to_owned(), false);
    }
    state.notebook.revision += 1;
}

/// A paste while a notebook editor has the keyboard goes into it.
pub(crate) fn paste(state: &mut State, text: &str, tx: &mut Tx) -> bool {
    let Some(key) = tx.focused().map(str::to_owned) else {
        return false;
    };
    let now = tx.clock();
    let Some(editor) = editor_of_mut(state, &key) else {
        return false;
    };
    editor::paste(editor, text, now);
    edited_editor(state, &key, tx);
    true
}

/// What an input method composes while a notebook editor has the keyboard.
pub(crate) fn ime(state: &mut State, ime: &rune::Ime, tx: &mut Tx) -> bool {
    let Some(key) = tx.focused().map(str::to_owned) else {
        return false;
    };
    let now = tx.clock();
    let Some(editor) = editor_of_mut(state, &key) else {
        return false;
    };
    match ime {
        rune::Ime::Preedit(text, _, _) => {
            editor.preedit = Some(text.clone()).filter(|t| !t.is_empty())
        }
        rune::Ime::Commit(text) => {
            editor.preedit = None;
            editor.doc.replace(text, editor::Kind::Typing, now);
            editor.refresh();
        }
        rune::Ime::Select(_) | rune::Ime::Enabled | rune::Ime::Disabled => return false,
    }
    edited_editor(state, &key, tx);
    true
}

/// Asks in one request whether each note the open note links to exists, once per note,
/// after the note changes; a link to a missing note shows as broken.
fn follow_links(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    if state
        .notebook
        .surface(id)
        .is_some_and(|s| s.pinned && !s.on_notebook())
    {
        return;
    }
    let root = state.notebook.surface(id).and_then(|s| io::root(state, s));
    let Some(model::Open {
        draft: model::Draft::Note(editor),
        path: note,
        ..
    }) = state.notebook.surface(id).and_then(Surface::open)
    else {
        return;
    };
    if editor.links_revision == Some(editor.doc.revision) {
        return;
    }
    let (asked, note) = (editor.unchecked_links(), note.clone());
    let generation = editor.links_generation;
    if let Some(model::Open {
        draft: model::Draft::Note(editor),
        ..
    }) = state.notebook.surface_mut(id).and_then(Surface::open_mut)
    {
        editor.links_revision = Some(editor.doc.revision);
        editor.checked.extend(asked.iter().cloned());
    }
    if asked.is_empty() {
        return;
    }
    let (id, paths) = (id.clone(), asked.clone());
    state.ask(
        move |request_id| attn_protocol::FsExistsManyMessage {
            paths,
            root,
            request_id: Some(request_id),
            ..attn_protocol::FsExistsManyMessage::new()
        },
        move |state, answer, _| {
            let missing: std::collections::BTreeSet<String> = answer
                .parse::<attn_protocol::FsExistsManyResultMessage>()
                .filter(|r| r.success)
                .and_then(|r| r.results)
                .into_iter()
                .flatten()
                .filter(|r| !r.exists)
                .map(|r| r.path)
                .collect();
            if let Some(model::Open {
                draft: model::Draft::Note(editor),
                ..
            }) = state
                .notebook
                .surface_mut(&id)
                .and_then(Surface::open_mut)
                .filter(|o| o.path == note)
                && editor.links_generation == generation
            {
                for path in asked {
                    if missing.contains(&path) {
                        editor.missing.insert(path);
                    } else {
                        editor.missing.remove(&path);
                    }
                }
            }
        },
        tx,
    );
}

/// The images the open notes show, with the folder each is read from and how many times files
/// there changed, for the window's pictures to read and read again.
pub(crate) fn images(state: &State) -> Vec<(Option<String>, String, u64)> {
    open_notes(state)
        .flat_map(|(root, editor, changes)| {
            editor
                .images()
                .into_iter()
                .map(move |p| (root.clone(), p, changes))
        })
        .collect()
}

/// The widest an open note under each folder draws its images, in points.
pub(crate) fn image_widths(state: &State) -> std::collections::HashMap<Option<String>, f32> {
    let mut widths = std::collections::HashMap::new();
    for (root, editor, _) in open_notes(state) {
        let widest: &mut f32 = widths.entry(root).or_default();
        *widest = widest.max(editor.width);
    }
    widths
}

/// Allocation-free fingerprint of open pinned plain markdown tiles for image tracking.
pub(crate) fn tile_images_key(state: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for (tile, surface) in &state.notebook.tiles {
        if !surface.is_tile_doc() {
            continue;
        }
        let Some(open) = surface.open() else {
            continue;
        };
        let model::Draft::Note(editor) = &open.draft else {
            continue;
        };
        tile.hash(&mut hasher);
        surface.host.hash(&mut hasher);
        surface.root.hash(&mut hasher);
        open.path.hash(&mut hasher);
        let mut count = 0usize;
        for src in editor.image_sources() {
            src.hash(&mut hasher);
            count += 1;
        }
        count.hash(&mut hasher);
    }
    hasher.finish()
}

/// Last saved content hash for a pinned markdown editor tile (home or outpost), if loaded.
pub(crate) fn tile_saved_hash<'a>(state: &'a State, tile: &str) -> Option<&'a str> {
    let surface = state.notebook.tiles.get(tile)?;
    if !surface.pinned {
        return None;
    }
    let open = surface.open()?;
    (!open.hash.is_empty()).then_some(open.hash.as_str())
}

/// Images referenced by open pinned markdown editors outside the home's Notebook (home or outpost),
/// loaded via `tile_asset_read`.
pub(crate) fn tile_images(state: &State) -> Vec<(String, Option<String>, String)> {
    let mut out = Vec::new();
    for (tile, surface) in &state.notebook.tiles {
        if !surface.is_tile_doc() {
            continue;
        }
        let Some(open) = surface.open() else {
            continue;
        };
        let model::Draft::Note(editor) = &open.draft else {
            continue;
        };
        let root = surface.root.as_deref().unwrap_or("/");
        let doc_abs = model::join_posix(root, &open.path);
        for line_src in editor.image_sources() {
            if let Some(crate::markdown::links::Target::Local(abs)) =
                crate::markdown::links::resolve(&doc_abs, line_src)
                && crate::markdown::links::is_image(&abs)
            {
                out.push((tile.clone(), surface.host.clone(), abs));
            }
        }
    }
    out
}

fn open_notes(state: &State) -> impl Iterator<Item = (Option<String>, &editor::Editor, u64)> {
    let notebook = &state.notebook;
    notebook
        .fullscreen
        .iter()
        .chain(notebook.tiles.values())
        .filter(|s| !s.is_tile_doc())
        .filter_map(|s| match &s.open()?.draft {
            model::Draft::Note(editor) => Some((io::root(state, s), &**editor, s.changes)),
            model::Draft::Field(_) => None,
        })
}

/// Where a note in the editor reads its images from.
#[derive(Default)]
pub(crate) struct EditorPlace {
    pub(crate) host: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) notebook_root: Option<String>,
    pub(crate) on_notebook: bool,
    pub(crate) dir: String,
    pub(crate) doc_abs: Option<String>,
}

/// Where the note in the editor keyed `key` reads its images from, and its folder.
pub(crate) fn place_of_editor(state: &State, key: &str) -> Option<EditorPlace> {
    let surface = state.notebook.surface(&surface_of_editor(key)?)?;
    let open = surface.open()?;
    let root = io::root(state, surface);
    let on_notebook = surface.on_notebook();
    let nb_root = on_notebook.then(|| notebook_root(state)).flatten();
    let doc_abs = if surface.host.is_some() {
        Some(model::join_posix(
            surface.root.as_deref().unwrap_or("/"),
            &open.path,
        ))
    } else if surface.pinned {
        root.as_deref()
            .or(nb_root.as_deref())
            .map(|r| model::join_posix(r, &open.path))
    } else {
        None
    };
    Some(EditorPlace {
        host: surface.host.clone(),
        root,
        notebook_root: nb_root,
        on_notebook,
        dir: links::note_dir(&open.path).to_owned(),
        doc_abs,
    })
}
