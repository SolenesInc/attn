pub(crate) mod agent;
mod aside;
mod block_docs;
pub(crate) mod boards;
pub(crate) mod collab;
pub(crate) mod convert;
pub(crate) mod editor;
pub(crate) mod file_kind;
pub(crate) mod finder;
mod io;
pub(crate) mod links;
pub(crate) mod live;
mod live_docs;
mod model;
mod outline;
mod params;
pub(crate) mod review;
mod root_picker;
mod view;

use attn_client::{Connection, TileKey};
use attn_protocol::{
    DesktopDockTileMessage, FsUnwatchMessage, FsWatchMessage, FsWatchResultMessage,
};
use rune::Tx;

pub(crate) use finder::take_keyboard as finder_takes_keyboard;
pub use model::Notebook;
pub(crate) use root_picker::{
    machine_and_folder, overlay as root_picker_overlay, read_only_copy, switch as switch_root,
    trigger as root_picker,
};
pub(crate) use view::{fullscreen, tile_body};

use io::{Place, write};
pub(crate) use model::SurfaceId;
use model::{Doc, Home, Site, Surface};
pub(crate) use params::Params;

use crate::State;
use crate::files::place::{self, From, Thing};
use crate::opener::NOTEBOOK_ROOT;
use crate::requests::Refused;
use crate::shell::Layer;

pub(crate) struct SharedReread {
    pub(crate) tile: String,
    pub(crate) host: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) path: String,
    pub(crate) content: String,
    pub(crate) hash: String,
}

pub(crate) struct SharedSettled {
    pub(crate) tile: String,
    pub(crate) host: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) open: model::Handed,
}

pub(crate) struct SharedStoppedLive {
    pub(crate) home: Home,
    pub(crate) path: String,
    pub(crate) target_path: String,
    pub(crate) target_host: Option<String>,
    pub(crate) notebook: Option<String>,
    pub(crate) doc: String,
    pub(crate) client: String,
    pub(crate) text: String,
    pub(crate) why: String,
}

const AUTOSAVE_S: f64 = attn_protocol::go_values::LIVE_DOC_WRITE_OUT_DELAY_MS as f64 / 1000.0;
/// How long "Saved" shows after a save.
const SAVED_S: f64 = 2.5;
/// The share of the desktop a new editor tile takes.
const TILE_SHARE: f64 = 0.4;

pub(crate) fn doc_target_of(
    facts: &attn_client::Facts,
    open: &model::Open,
) -> Option<(String, Option<String>)> {
    match &open.home.site {
        Site::Folder(root) => Some((model::join_posix(root, &open.path), None)),
        Site::Notebook(root) => {
            let root = root.clone().or_else(|| notebook_root_of(facts))?;
            Some((model::join_posix(&root, &open.path), None))
        }
        Site::Tile { host, root } => Some((model::join_posix(root, &open.path), host.clone())),
    }
}

pub(crate) fn doc_wire_target(state: &State, id: &SurfaceId) -> Option<(String, Option<String>)> {
    let open = state.notebook.surface(id)?.open()?;
    if let Some(target) = doc_target_of(&state.facts, open) {
        return Some(target);
    }
    matches!(open.home.site, Site::Notebook(_)).then(|| (open.path.clone(), None))
}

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

pub(crate) fn open_fullscreen(state: &mut State, tx: &mut Tx) {
    state.window.open_layer(Layer::Notebook);
    if state.notebook.fullscreen.is_none() {
        start_fullscreen(state, tx);
    }
}

fn start_fullscreen(state: &mut State, tx: &mut Tx) {
    let id = SurfaceId::Fullscreen;
    collab::forget(state, &id);
    live_docs::cancel_attach(state, &id);
    block_docs::detach(state, &id);
    let changes = changes_of(state, None);
    state.notebook.fullscreen = Some(Surface::new(None, notebook_root(state), changes));
    io::list(state, &id, "", tx);
    let last_path = state.shared.notebook.lock().unwrap().last_path.clone();
    match last_path {
        Some(path) => io::read(state, &id, path, tx),
        None => open_preferred(state, tx),
    }
}

pub(crate) fn close_fullscreen(state: &mut State, tx: &mut Tx) {
    close_fullscreen_then(state, |_, _| {}, tx);
}

fn close_fullscreen_then(
    state: &mut State,
    then: impl FnOnce(&mut State, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    io::leave_then(state, &SurfaceId::Fullscreen, tx, |state, tx| {
        collab::forget(state, &SurfaceId::Fullscreen);
        live_docs::cancel_attach(state, &SurfaceId::Fullscreen);
        block_docs::detach(state, &SurfaceId::Fullscreen);
        state.notebook.fullscreen = None;
        crate::focus::close_layer(state, Layer::Notebook, tx);
        then(state, tx);
    });
}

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

pub(crate) fn open_tile(state: &mut State, tx: &mut Tx) {
    let root = tile_root(state);
    let params = Params {
        root,
        ..Params::default()
    };
    open_tile_at(state, params, tx);
}

pub(crate) fn file_params(host: Option<String>, path: &str) -> Params {
    let (root, name) = path.rsplit_once('/').unwrap_or(("", path));
    Params {
        host,
        root: Some(if root.is_empty() { "/" } else { root }.to_owned()),
        path: Some(name.to_owned()),
    }
}

pub(crate) fn unsaved(state: &State, tile: &str) -> bool {
    let open = state.notebook.tiles.get(tile).and_then(Surface::open);
    open.is_some_and(model::Open::unsaved)
}

pub(crate) fn hand_over(state: &mut State, from: &str, to: &str, tx: &mut Tx) {
    let id = SurfaceId::Tile(from.to_owned());
    agent::forget(state, &id, tx);
    collab::forget(state, &id);
    state.notebook.after_save.remove(&id);
    state.notebook.shelf.rename(from, to);
    if let Some(surface) = state.notebook.tiles.remove(from)
        && let Doc::Open(open) = surface.doc
    {
        shelve(state, to.to_owned(), surface.host, surface.root, *open, tx);
    }
}

pub(crate) fn open_file_tile(
    state: &mut State,
    host: Option<String>,
    path: &str,
    line: Option<u32>,
    tx: &mut Tx,
) {
    if let Some(line) = line {
        let at = (host.clone(), path.to_owned());
        land_caret(state, at, line.max(1) as usize);
    }
    let params = file_params(host, path);
    let shown = state.facts.current_desktop().and_then(|desktop| {
        let leaf = desktop.leaves().into_iter().find(|leaf| {
            leaf.tile()
                .is_some_and(|(kind, p)| kind == "notebook" && Params::parse(p) == params)
        })?;
        Some((desktop.id.clone(), leaf.id.clone()))
    });
    match shown {
        Some((desktop, tile)) => {
            crate::shell::show_desktop(state, tx);
            crate::desktop::show_leaf(state, &desktop, &tile, tx);
        }
        None => open_tile_at(state, params, tx),
    }
}

pub(crate) fn open_tile_at(state: &mut State, params: Params, tx: &mut Tx) {
    let Some(desktop) = state.facts.current_desktop().map(|d| d.id.clone()) else {
        return;
    };
    let docked = TileKey {
        desktop,
        tile: new_tile(),
    };
    dock_tile(state, docked, params, |_, _| {}, tx);
}

pub(crate) fn new_tile() -> String {
    format!("notebook-tile-{}", uuid::Uuid::new_v4())
}

pub(crate) fn dock_tile(
    state: &mut State,
    docked: TileKey,
    params: Params,
    refused: impl FnOnce(&mut State, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let TileKey {
        desktop,
        tile: tile_id,
    } = docked.clone();
    state.ask(
        move |request_id| DesktopDockTileMessage {
            request_id,
            desktop_id: desktop,
            tile_id,
            tile_kind: "notebook".into(),
            tile_params: (params.root.is_some() || params.path.is_some()).then(|| params.wire()),
            tile_session_id: None,
            anchor_id: None,
            edge: attn_protocol::LayoutDockEdge::Right,
            tile_share: Some(TILE_SHARE),
            ..DesktopDockTileMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => {
                crate::shell::show_desktop(state, tx);
                crate::desktop::show_leaf(state, &docked.desktop, &docked.tile, tx);
            }
            Err(why) => {
                let said = Refused::Prefixed("Could not open the notebook").say(why);
                if let Some(said) = said {
                    state.window.notify(said, tx);
                }
                refused(state, tx);
            }
        },
        tx,
    );
}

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
            ..Params::default()
        },
        Some((dir, name)) => Params {
            root: Some(dir.to_owned()),
            path: Some(name.to_owned()),
            ..Params::default()
        },
        None => Params {
            path: Some(path.to_owned()),
            ..Params::default()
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
            && (rel.ends_with(".md") || rel.ends_with(".attndoc"))
        {
            return Params {
                path: Some(rel.to_owned()),
                ..Params::default()
            };
        }
    }
    split_markdown_path(path)
}

pub(crate) fn enter_when_read(state: &mut State, tile: String, line: Option<u32>) {
    let line = line.map(|line| line.max(1) as usize);
    state.notebook.entering.insert(tile, line);
}

pub(crate) fn focus_text(state: &State, tile: &str, tx: &mut Tx) -> bool {
    let read = (state.notebook.tiles.get(tile)).is_some_and(|surface| surface.open().is_some());
    if read {
        tx.focus_when_shown(
            view::key(&SurfaceId::Tile(tile.to_owned()), "editor"),
            false,
        );
    }
    read
}

pub(crate) fn read_text_again(state: &mut State) {
    state.notebook.text_beside = None;
}

fn follow_text_beside(state: &mut State, tx: &mut Tx) {
    let shown = crate::asks::panel::shown_text(state);
    if state.notebook.text_beside == shown {
        return;
    }
    state.notebook.text_beside.clone_from(&shown);
    let Some(tile) = shown else {
        return;
    };
    match state.notebook.tiles.get(&tile).map(|surface| &surface.doc) {
        Some(Doc::Open(_)) => io::refresh_tile_document(state, &SurfaceId::Tile(tile), tx),
        Some(Doc::Failed { .. }) => {
            state.notebook.tiles.remove(&tile);
        }
        _ => {}
    }
}

fn enter_text(state: &mut State, tx: &mut Tx) -> bool {
    let read: Vec<(String, Option<usize>)> = (state.notebook.entering.iter())
        .filter(|(tile, _)| {
            (state.notebook.tiles.get(*tile)).is_some_and(|surface| surface.open().is_some())
        })
        .map(|(tile, line)| (tile.clone(), *line))
        .collect();
    for (tile, line) in &read {
        state.notebook.entering.remove(tile);
        let holds_keys = crate::asks::panel::shown_text(state).as_ref() == Some(tile)
            && tx.focus_within(crate::asks::panel::TEXT);
        let key = view::key(&SurfaceId::Tile(tile.clone()), "editor");
        if let Some(line) = line {
            put_caret(state, &key, *line);
        }
        if holds_keys {
            focus_text(state, tile, tx);
        }
    }
    !read.is_empty()
}

pub(crate) type FileOn = (Option<String>, String);

pub(crate) fn land_caret(state: &mut State, at: FileOn, line: usize) {
    {
        let mut shared = state.shared.notebook.lock().unwrap();
        shared.landing.insert(at, line);
        shared.revision += 1;
    }
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
}

fn land_carets(state: &mut State, tx: &mut Tx) -> bool {
    let pending: std::collections::BTreeMap<FileOn, usize> = {
        let shared = state.shared.notebook.lock().unwrap();
        if shared.landing.is_empty() {
            return false;
        }
        shared.landing.clone()
    };
    let landed: Vec<(FileOn, String, usize)> = state
        .notebook
        .surfaces()
        .filter_map(|(id, surface)| {
            let open = surface.open()?;
            let named = match &open.home.site {
                Site::Notebook(_) => (None, open.path.clone()),
                Site::Folder(root) => (None, model::join_posix(root, &open.path)),
                Site::Tile { host: None, .. } if !open.is_copy() => return None,
                Site::Tile { host, root } => (host.clone(), model::join_posix(root, &open.path)),
            };
            let line = *pending.get(&named)?;
            let here = !matches!(open.home.site, Site::Notebook(_));
            let line = match &open.draft {
                model::Draft::Note(editor) if here => line.min(editor.doc.len()),
                model::Draft::Note(editor) if line > editor.doc.len() => return None,
                _ => line,
            };
            Some((named, view::key(&id, "editor"), line))
        })
        .collect();
    if landed.is_empty() {
        return false;
    }
    {
        let mut shared = state.shared.notebook.lock().unwrap();
        for (at, _, _) in &landed {
            shared.landing.remove(at);
        }
        shared.revision += 1;
    }
    for (_, key, line) in &landed {
        reveal_line(state, key, Some(*line), tx);
    }
    true
}

fn tile_root(state: &State) -> Option<String> {
    let session = crate::opener::behind_screen(state)?;
    if session.host.as_deref().is_some_and(|h| !h.is_empty()) {
        return None;
    }
    let directory = session.directory.trimmed().into_unverified_string();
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

fn shown_tiles(state: &State) -> Vec<(String, Params, bool, Option<String>)> {
    let mut shown = desktop_tiles(state);
    shown.extend(
        (crate::asks::panel::text_tiles(state).into_iter()).map(|(tile, file)| {
            let params = Params {
                host: file.host.clone(),
                ..split_markdown_path(&file.path)
            };
            (tile, params, true, file.host)
        }),
    );
    shown
}

fn desktop_tiles(state: &State) -> Vec<(String, Params, bool, Option<String>)> {
    let vis = crate::visibility::SurfaceVisibility::layout(state);
    let Some((desktop, on_screen)) = vis.screen(&state.facts) else {
        return Vec::new();
    };
    let leaves: Vec<&String> = on_screen.iter().chain(&vis.unseen_leaves).collect();
    if leaves.is_empty() {
        return Vec::new();
    }
    desktop
        .leaves()
        .into_iter()
        .filter_map(|leaf| {
            if !leaves.contains(&&leaf.id) {
                return None;
            }
            match leaf.tile()? {
                ("notebook", params) => {
                    let params = Params::parse(params);
                    let host = params.host.clone();
                    let pinned = host.is_some() || params.is_copy();
                    Some((leaf.id.clone(), params, pinned, host))
                }
                ("markdown", params) => {
                    let key = attn_client::TileKey {
                        desktop: desktop.id.clone(),
                        tile: leaf.id.clone(),
                    };
                    let content = state.facts.tile_contents.get(&key);
                    let existing = state.notebook.tiles.get(&leaf.id);
                    let keep_dirty = existing.and_then(Surface::open).is_some_and(|o| {
                        o.live.is_some()
                            || o.block_ot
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

pub(crate) fn has_pending_work(state: &State) -> bool {
    state.notebook.fullscreen.is_some()
        || crate::asks::panel::has_text(state)
        || !state.notebook.tiles.is_empty()
        || !state.notebook.watches.is_empty()
        || !state.notebook.agents.is_empty()
        || !state.notebook.shelf.is_empty()
        || !state.notebook.live.is_idle()
        || !state.notebook.block_docs.is_idle()
        || (state.window.tile.is_none() && state.shared.notebook_has_pending())
}

pub(crate) fn follow(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    if state.facts.connection != Connection::Connected {
        state.notebook.watches.clear();
        return false;
    }
    let before = state.notebook.revision;
    follow_text_beside(state, tx);
    let mut changed = place_tiles(state, tx);
    changed |= sync_shared(state, tx);
    changed |= hand_settled_to_shared(state);
    changed |= bring_forward(state, tx);
    changed |= follow_watches(state, tx);
    changed |= follow_notebook(state, tx);
    changed |= aside::give_back(state, tx);
    changed |= land_carets(state, tx);
    changed |= enter_text(state, tx);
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
    block_docs::follow(state, tx);
    changed |= agent::follow(state, now);
    state.notebook.revision = before + u64::from(changed);
    changed
}

pub(crate) struct ReadHere {
    pub(crate) document: String,
    pub(crate) view: String,
    pub(crate) editor: Option<String>,
    pub(crate) edition: u64,
    pub(crate) laid_out: bool,
}

pub(crate) fn read_here(state: &State, id: &SurfaceId) -> Option<ReadHere> {
    let surface = state.notebook.surface(id)?;
    let open = surface.open()?;
    let folder = surface.root.as_deref().or(surface.notebook.as_deref());
    let on = surface.host.as_deref().unwrap_or_default();
    Some(ReadHere {
        document: format!("{on}:{}/{}", folder.unwrap_or_default(), open.path),
        view: view::key(id, "scroll"),
        editor: matches!(open.draft, model::Draft::Note(_)).then(|| view::key(id, "editor")),
        edition: surface.edition,
        laid_out: match &open.draft {
            model::Draft::Note(editor) => editor.laid_out,
            _ => true,
        },
    })
}

pub(crate) fn tile_loading(state: &State, tile: &str) -> bool {
    (state.notebook.tiles.get(tile))
        .is_none_or(|surface| matches!(surface.doc, Doc::Loading { shown: None, .. }))
}

fn place_tiles(state: &mut State, tx: &mut Tx) -> bool {
    if !state.notebook.aside.is_empty() {
        aside::forget_closed(state);
    }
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
    let has_text = crate::asks::panel::has_text(state);
    if state.notebook.tiles.is_empty() && !may_show && !has_text && !has_tile_agent {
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
        let leaving_sid = SurfaceId::Tile(tile.clone());
        live_docs::flush(state, &leaving_sid);
        block_docs::detach(state, &leaving_sid);
        let still_in_desktops = state
            .facts
            .desktops
            .iter()
            .any(|d| d.leaves().iter().any(|l| l.id == tile));
        let owner = {
            let mut shared = state.shared.notebook.lock().unwrap();
            if still_in_desktops {
                shared.tile_owners.get(&tile).cloned()
            } else {
                shared.tile_owners.remove(&tile)
            }
        };
        let document = read_here(state, &leaving_sid).map(|read| read.document);
        let Some(mut surface) = state.notebook.tiles.remove(&tile) else {
            let sid = SurfaceId::Tile(tile);
            agent::forget(state, &sid, tx);
            collab::forget(state, &sid);
            continue;
        };
        let keep_agent = tile_exists_same_file(state, &tile, &surface, owner.as_ref());
        let sid = SurfaceId::Tile(tile.clone());
        let profile_left =
            (owner.as_ref()).is_some_and(|(profile, _)| *profile != state.facts.profiles.selected);
        if (keep_agent || profile_left)
            && !surface.returning
            && let (Some(owner), Some(document)) = (owner.clone(), document)
        {
            aside::put(state, owner, &tile, document, &mut surface);
        }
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
        let in_panel = crate::asks::panel::ask_of_text(state, &tile).is_some();
        if let Some(owner) = drawn_owner.as_ref().filter(|_| !in_panel) {
            state
                .shared
                .notebook
                .lock()
                .unwrap()
                .tile_owners
                .insert(tile.clone(), owner.clone());
        }
        if state.notebook.tiles.contains_key(&tile) || !state.facts.profile_settings_ready {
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
        let aside = (drawn_owner.clone().filter(|_| !in_panel))
            .and_then(|owner| state.notebook.aside.get(&(owner, tile.clone())));
        surface.returning = aside.is_some();
        surface.gutter_w = aside.and_then(|aside| aside.gutter_w);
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
                    let kind = file_kind::file_kind(&path);
                    if kind == file_kind::FileKind::Markdown {
                        collab::probe(state, &id, tx);
                    } else if kind == file_kind::FileKind::AttnDoc {
                        block_docs::attach(state, &id, tx);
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
            .is_some_and(|a| a.owner.as_ref() == drawn_owner.as_ref())
        {
            focus_comment(state, &tile, tx);
        }
    }
    changed
}

fn focus_comment(state: &State, tile: &str, tx: &mut Tx) {
    let id = SurfaceId::Tile(tile.to_owned());
    if (state.notebook.agents.get(&id)).is_some_and(|agent| agent.comment.is_some())
        && crate::desktop::drawn_desktop(state).is_some_and(|d| d.active_pane_id == tile)
    {
        tx.focus_when_shown(view::key(&id, "comment.field"), false);
    }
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
            ("notebook", pinned) => {
                let params = Params::parse(params);
                params.host == surface.host
                    && params.root == surface.root
                    && (!pinned || params.path.as_deref() == surface.path())
            }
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
    if surface
        .open()
        .is_some_and(|o| o.live.is_some() || o.block_ot)
    {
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
    let home = Home {
        profile: state.facts.profiles.selected.clone(),
        site: Site::Tile {
            host: host.map(str::to_owned),
            root: root_str.to_owned(),
        },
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

fn shelve(
    state: &mut State,
    tile: String,
    host: Option<String>,
    root: Option<String>,
    open: model::Open,
    tx: &mut Tx,
) {
    if !open.unsaved() {
        return;
    }
    let (writing, conflict) = (open.save.writing.is_some(), open.save.conflict.is_some());
    let save = open.dirty() && !writing && !conflict;
    let id = state.notebook.shelf.put(tile, host, root, open);
    if save {
        write(state, Place::Shelf(id), None, tx);
    }
}

fn show_returning(state: &mut State, tile: &str, mut open: model::Open, tx: &mut Tx) {
    if !matches!(open.home.site, Site::Notebook(_)) {
        open.home.site = io::site_of(state, &SurfaceId::Tile(tile.to_owned()));
    }
    let Some(surface) = state.notebook.tiles.get_mut(tile) else {
        return;
    };
    if let Site::Notebook(read_in) = &open.home.site {
        surface.notebook.clone_from(read_in);
    }
    surface.load += 1;
    let is_markdown = open.kind == file_kind::FileKind::Markdown;
    let is_attndoc = open.kind == file_kind::FileKind::AttnDoc;
    let has_backlinks = matches!(
        open.kind,
        file_kind::FileKind::Markdown | file_kind::FileKind::AttnDoc
    );
    let backlinks = (has_backlinks && surface.on_notebook()).then(|| open.path.clone());
    surface.show(open);
    let sid = SurfaceId::Tile(tile.to_owned());
    if let Some(path) = backlinks {
        io::backlinks(state, &sid, path, tx);
    }
    if is_markdown {
        collab::probe(state, &sid, tx);
    } else if is_attndoc {
        block_docs::attach(state, &sid, tx);
    }
}

fn sync_shared(state: &mut State, tx: &mut Tx) -> bool {
    if state.window.tile.is_some() {
        return false;
    }
    let (rereads, settled, stopped_live, unkept) = {
        let mut shared = state.shared.notebook.lock().unwrap();
        if shared.rereads.is_empty()
            && shared.settled.is_empty()
            && shared.stopped_live.is_empty()
            && shared.unkept.is_empty()
        {
            return false;
        }
        (
            std::mem::take(&mut shared.rereads),
            std::mem::take(&mut shared.settled),
            std::mem::take(&mut shared.stopped_live),
            std::mem::take(&mut shared.unkept),
        )
    };
    let mut changed = false;
    for reread in rereads {
        let sid = SurfaceId::Tile(reread.tile);
        if !block_docs::has_session(state, &sid)
            && let Some(surface) = state.notebook.surface_mut(&sid)
            && surface.host == reread.host
            && surface.root == reread.root
            && let Some(shown) = surface.open_mut()
            && shown.path == reread.path
            && shown.live.is_none()
            && !shown.block_ot
            && !shown.dirty()
            && shown.save.writing.is_none()
            && (shown.disk != reread.content || shown.hash != reread.hash)
        {
            shown.reread(reread.content, reread.hash);
            changed = true;
        }
    }
    for entry in settled {
        take(
            state,
            entry.tile,
            entry.host,
            entry.root,
            entry.open.open(),
            tx,
        );
        changed = true;
    }
    for stopped in stopped_live {
        live_docs::accept_stopped(state, stopped, tx);
        changed = true;
    }
    for said in unkept {
        state.window.notify(said, tx);
        changed = true;
    }
    changed
}

fn hand_settled_to_shared(state: &mut State) -> bool {
    if state.window.tile.is_none() {
        return false;
    }
    let settled = state.notebook.shelf.settled();
    if settled.is_empty() {
        return false;
    }
    let mut moved = Vec::with_capacity(settled.len());
    for id in settled {
        if let Some(shelved) = state.notebook.shelf.remove(id) {
            let (tile, host, root, open) = shelved.into_parts();
            moved.push(SharedSettled {
                tile,
                host,
                root,
                open: open.hand(),
            });
        }
    }
    if moved.is_empty() {
        return false;
    }
    {
        let mut shared = state.shared.notebook.lock().unwrap();
        shared.settled.extend(moved);
        shared.revision += 1;
    }
    state.shared.wake_main();
    true
}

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

fn bring_forward(state: &mut State, tx: &mut Tx) -> bool {
    let tiles: Vec<String> = state.notebook.tiles.keys().cloned().collect();
    let mut changed = false;
    for tile in tiles {
        changed |= show_settled(state, &tile, tx);
    }
    changed
}

fn show_settled(state: &mut State, tile: &str, tx: &mut Tx) -> bool {
    let Some(surface) = state.notebook.tiles.get(tile) else {
        return false;
    };
    let shows_disk = surface.open().is_none_or(|o| {
        o.live.is_none()
            && !o.block_ot
            && !o.dirty()
            && o.save.writing.is_none()
            && o.save.conflict.is_none()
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

fn follow_notebook(state: &mut State, tx: &mut Tx) -> bool {
    let now = notebook_root(state);
    let profile = &state.facts.profiles.selected;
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
                && (s.notebook != now
                    || (*id == SurfaceId::Fullscreen
                        && s.open().is_some_and(|o| o.home.profile != *profile)))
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
                block_docs::detach(state, &sid);
                state.notebook.tiles.remove(&tile);
                place_tiles(state, tx);
            }
        });
    }
    changed
}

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
    let has_session = block_docs::has_session(state, id);
    let Some(surface) = state.notebook.surface_mut(id) else {
        return false;
    };
    surface.tile_content_rev = cached.revision;
    if surface
        .open()
        .is_some_and(|o| o.live.is_some() || o.block_ot)
    {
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
                block_docs::detach(state, id);
            }
        }
        return true;
    }
    let hash = cached.message.hash.clone().unwrap_or_default();
    match &mut surface.doc {
        Doc::Open(open) => {
            if open.live.is_some() || open.block_ot {
                return false;
            }
            let had_error = open.save.error.take().is_some();
            if !has_session
                && !open.dirty()
                && open.save.writing.is_none()
                && open.save.conflict.is_none()
                && (!hash.is_empty() && open.hash != hash
                    || hash.is_empty() && open.disk != cached.message.content)
            {
                let editor_key = view::key(id, "editor");
                let had_cell = match &open.draft {
                    model::Draft::Note(editor) => editor.active_table_cell_key(&editor_key),
                    model::Draft::Field(_) | model::Draft::AttnDoc(_) => None,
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
            let home = Home {
                profile: state.facts.profiles.selected.clone(),
                site: Site::Tile { host, root },
            };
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
            } else if kind == file_kind::FileKind::AttnDoc {
                block_docs::attach(state, id, tx);
            }
            true
        }
        _ => false,
    }
}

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

pub(crate) fn edited(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let now = tx.clock();
    if let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut) {
        open.edited_at = Some(now);
        open.save.saved_at = None;
        open.refresh_attndoc();
    }
    tx.wake_at(now + AUTOSAVE_S);
}

pub(crate) fn overwrite(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(open) = state.notebook.surface(id).and_then(Surface::open) else {
        return;
    };
    let base = open.save.conflict.clone().unwrap_or(None);
    write(state, Place::Surface(id.clone()), Some(base), tx);
}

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

pub(crate) fn find_note(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = finder::target(state) else {
        return false;
    };
    finder::open(state, id, tx);
    true
}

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

pub(crate) fn show_unkept(state: &mut State, slot: u64, tx: &mut Tx) {
    live_docs::show_unkept(state, slot, tx);
}

pub(crate) fn disconnected(state: &mut State) {
    live_docs::disconnected(state);
    block_docs::disconnected(state);
}

pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    collab::receive(state, reply, tx)
        || live_docs::receive(state, reply, tx)
        || block_docs::receive(state, reply, tx)
}

pub(crate) fn keys_act_on_one(state: &State) -> bool {
    finder::active_surface(state).is_some()
}

pub(crate) fn can_browse_files(state: &State) -> bool {
    finder::target(state).is_some()
}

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
            tx.focus_when_shown_and_reveal(into, true);
        }
        None if !shown => surface.folds.tree = Some(true),
        _ => {
            surface.folds.tree = Some(false);
            back_to_the_note(state, &editor, tx);
        }
    }
    true
}

fn back_to_the_note(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key) {
        if let Some(cell) = editor.active_table_cell_key(key) {
            editor.focused = false;
            tx.focus_when_shown_and_reveal(cell, false);
        } else {
            editor.focused = true;
            tx.focus(key.to_owned(), false);
        }
    }
    state.notebook.revision += 1;
}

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
        Some(next) if next != prev_cell => tx.focus_when_shown_and_reveal(next, false),
        Some(_) => {}
        None => {
            editor.focused = true;
            tx.focus(key, false);
        }
    }
}

pub(crate) fn refine_menus(state: &State, t: &attn_ui::Tokens) -> Vec<rune::El> {
    let mut layers = editor::margin::menus(state, t);
    layers.extend(agent::menus(state, t));
    layers.extend(collab::menus(state, t));
    let notebook = &state.notebook;
    let fullscreen = notebook.fullscreen.iter();
    let surfaces = fullscreen
        .map(|s| (SurfaceId::Fullscreen, s))
        .chain((notebook.tiles.iter()).map(|(tile, s)| (SurfaceId::Tile(tile.clone()), s)));
    for (id, surface) in surfaces {
        if let Some(model::Draft::AttnDoc(editor)) = surface.open().map(|open| &open.draft) {
            crate::attndoc::editor::view::menus(
                editor,
                (&view::key(&id, "editor"), &view::key(&id, "scroll")),
                attndoc_editor_of_mut,
                edited_attndoc,
                t,
                &mut layers,
            );
        }
    }
    layers
}

pub(crate) fn in_notebook(state: &State, tx: &Tx) -> bool {
    state.window.layer() == Some(crate::shell::Layer::Notebook)
        || tx
            .focused()
            .is_some_and(|f| f.starts_with("notebook.tile."))
}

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

pub(crate) fn is_editor(key: &str) -> bool {
    surface_of_editor(key).is_some() || attn_tile::is_editor_part(key)
}

fn surface_of_editor(key: &str) -> Option<SurfaceId> {
    let rest = key.strip_suffix(".editor")?;
    if rest == "notebook" {
        return Some(SurfaceId::Fullscreen);
    }
    rest.strip_prefix("notebook.tile.")
        .map(|tile| SurfaceId::Tile(tile.to_owned()))
}

pub(crate) fn editor_of<'a>(state: &'a State, key: &str) -> Option<&'a editor::Editor> {
    if attn_tile::is_editor_part(key) {
        return crate::module::editor::editor(state, key);
    }
    let id = surface_of_editor(key)?;
    match &state.notebook.surface(&id)?.open()?.draft {
        model::Draft::Note(editor) => Some(editor),
        model::Draft::Field(_) | model::Draft::AttnDoc(_) => None,
    }
}

pub(crate) fn editor_of_mut<'a>(state: &'a mut State, key: &str) -> Option<&'a mut editor::Editor> {
    if attn_tile::is_editor_part(key) {
        return crate::module::editor::editor_mut(state, key);
    }
    let id = surface_of_editor(key)?;
    match &mut state.notebook.surface_mut(&id)?.open_mut()?.draft {
        model::Draft::Note(editor) => Some(editor),
        model::Draft::Field(_) | model::Draft::AttnDoc(_) => None,
    }
}

pub(crate) fn attndoc_editor_of<'a>(
    state: &'a State,
    key: &str,
) -> Option<&'a crate::attndoc::editor::AttnDocEditor> {
    let id = surface_of_editor(key)?;
    match &state.notebook.surface(&id)?.open()?.draft {
        model::Draft::AttnDoc(editor) => Some(editor),
        model::Draft::Note(_) | model::Draft::Field(_) => None,
    }
}

pub(crate) fn attndoc_editor_of_mut<'a>(
    state: &'a mut State,
    key: &str,
) -> Option<&'a mut crate::attndoc::editor::AttnDocEditor> {
    let id = surface_of_editor(key)?;
    match &mut state.notebook.surface_mut(&id)?.open_mut()?.draft {
        model::Draft::AttnDoc(editor) => Some(editor),
        model::Draft::Note(_) | model::Draft::Field(_) => None,
    }
}

pub(crate) fn open_doc_chip(state: &mut State, editor_key: &str, path: &str, tx: &mut Tx) {
    if let Some(id) = surface_of_editor(editor_key)
        && state
            .notebook
            .surface(&id)
            .is_some_and(|s| !s.pinned && s.on_notebook())
    {
        io::open(state, &id, path.to_owned(), tx);
        return;
    }
    if state
        .notebook
        .fullscreen
        .as_ref()
        .is_some_and(Surface::on_notebook)
    {
        io::open(state, &SurfaceId::Fullscreen, path.to_owned(), tx);
    } else if let Some(tile) = state
        .notebook
        .tiles
        .iter()
        .find(|(_, s)| !s.pinned && s.on_notebook())
        .map(|(t, _)| t.clone())
    {
        io::open(state, &SurfaceId::Tile(tile), path.to_owned(), tx);
    } else {
        open_tile_at(
            state,
            Params {
                path: Some(path.to_owned()),
                ..Params::default()
            },
            tx,
        );
    }
}

pub(crate) fn open_attndoc_link(state: &mut State, editor_key: &str, href: &str, tx: &mut Tx) {
    follow_link(state, editor_key, href, tx);
}

pub(crate) fn edited_attndoc(state: &mut State, key: &str, tx: &mut Tx) {
    let Some(id) = surface_of_editor(key) else {
        return;
    };
    let ops = attndoc_editor_of_mut(state, key)
        .map(crate::attndoc::editor::AttnDocEditor::drain_ops)
        .unwrap_or_default();
    if block_docs::has_session(state, &id) {
        block_docs::push_ops(state, &id, ops);
        state.notebook.revision += 1;
        return;
    }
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

pub(crate) fn edited_editor(state: &mut State, key: &str, tx: &mut Tx) {
    if let Some(editor) = editor_of_mut(state, key) {
        if editor::margin::selected_range(editor).is_none() {
            editor.margin.menu = None;
        }
        if editor.focused {
            editor.scroll_caret_into_box();
        }
    }
    if attn_tile::is_editor_part(key) {
        return crate::module::editor::edited(state, key, tx);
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

pub(crate) fn follow_link(state: &mut State, key: &str, href: &str, tx: &mut Tx) {
    if let Some(document) = crate::module::editor::document(state, key) {
        return crate::markdown::links::follow_pressed(state, &document, href, tx);
    }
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
        let root = root.unwrap_or_else(|| "/".to_owned());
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
                crate::markdown::links::open_held(state, &url, tx.mods(), tx)
            }
            Some(crate::markdown::links::Target::Artifact {
                id: artifact,
                state: at,
            }) if tx.mods().cmd => {
                crate::artifact::open_in_browser(state, &artifact, at.as_deref(), tx)
            }
            Some(crate::markdown::links::Target::Artifact {
                id: artifact,
                state: at,
            }) => {
                let thing = Thing::Artifact { id: artifact, at };
                place::show(state, thing, place_of(state, &id), tx)
            }
            Some(crate::markdown::links::Target::Surface { id: surface }) => {
                place::show(state, Thing::Surface(surface), place_of(state, &id), tx)
            }
            Some(crate::markdown::links::Target::Local(abs)) => {
                let link = crate::files::Link {
                    line: crate::markdown::links::line_of(href),
                    start: crate::markdown::links::start_of(href),
                    session: agent::of(state, &id).map(|s| s.id.as_str().to_owned()),
                    from: place_of(state, &id),
                    ..crate::files::Link::to(crate::files::on_machine(host, abs))
                };
                crate::files::open(state, link, tx);
            }
            None => state
                .window
                .notify(format!("attn cannot open {}", href.trim()), tx),
        }
        return;
    }
    let link = links::resolve(href, links::note_dir(&path));
    let linked = match &link {
        links::NoteLink::Note { path: target, .. }
            if *target != path && !is_a_note(state, target) =>
        {
            root.as_deref().map(|root| model::join_posix(root, target))
        }
        links::NoteLink::External(url) => crate::markdown::links::file_url(url),
        _ => None,
    };
    if let Some(linked) = linked {
        let linked = crate::markdown::links::without_line(&linked).to_owned();
        let link = crate::files::Link {
            line: crate::markdown::links::line_of(href),
            start: crate::markdown::links::start_of(href),
            from: place_of(state, &id),
            ..crate::files::Link::to(crate::files::on_machine(host, linked))
        };
        return crate::files::open(state, link, tx);
    }
    match link {
        links::NoteLink::Note { path: target, .. } if target != path => {
            if !crate::markdown::links::is_markdown(&target)
                && let Some(line) = crate::markdown::links::line_of(href)
            {
                let folder = root.filter(|_| !on_notebook);
                let at = folder.map_or(target.clone(), |root| model::join_posix(&root, &target));
                land_caret(state, (None, at), line.max(1) as usize);
            }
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
                && crate::markdown::links::wants_browser_tile(tx.mods()) =>
        {
            crate::markdown::links::open_external(state, &url, true, tx)
        }
        links::NoteLink::External(url) => {
            if let Err(why) = crate::system_links::open(&url, tx) {
                let said = format!("Could not open {}: {why}", href.trim());
                state.window.notify(said, tx);
            }
        }
    }
}

fn is_a_note(state: &State, path: &str) -> bool {
    use crate::files::With;
    matches!(
        With::of(path, &state.readings.openers),
        With::Reader | With::Editor
    )
}

fn place_of(state: &State, id: &SurfaceId) -> From {
    if let SurfaceId::Tile(tile) = id
        && let Some(ask) = crate::asks::panel::ask_of_text(state, tile)
    {
        return From::Ask(ask);
    }
    tile_desktop(state, id).map_or(From::Desktop, |(desktop, tile)| {
        From::Beside(attn_client::TileKey { desktop, tile })
    })
}

fn tile_desktop(state: &State, id: &SurfaceId) -> Option<(String, String)> {
    let SurfaceId::Tile(tile) = id else {
        return None;
    };
    let shared = state.shared.notebook.lock().unwrap();
    let (_, desktop) = shared.tile_owners.get(tile)?;
    Some((desktop.clone(), tile.clone()))
}

pub(crate) fn follow_document_link(
    state: &mut State,
    document: &crate::markdown::links::Document,
    href: &str,
    tx: &mut Tx,
) {
    if let Some(mention) = crate::markdown::ids::mention(href) {
        crate::markdown::ids::open(state, href, mention, document.from.clone(), tx);
        return;
    }
    follow_link(state, &document.view, href, tx);
}

pub(crate) fn document_of_editor(
    state: &State,
    key: &str,
) -> Option<(crate::markdown::links::Document, bool)> {
    if let Some(document) = crate::module::editor::document(state, key) {
        return Some((document, false));
    }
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
    let away = machines.away(surface.host.as_deref());
    let doc = crate::markdown::links::Document {
        path,
        session: None,
        host: surface.host.clone(),
        away,
        view: key.to_owned(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: state.readings.ids.clone(),
        ask: None,
        placed: Vec::new(),
        notebook_root: on_notebook.then_some(root),
        from: place_of(state, &id),
    };
    Some((doc, surface.pinned))
}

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

pub(crate) fn reveal_heading(state: &mut State, id: &SurfaceId, index: usize, tx: &mut Tx) {
    let key = view::key(id, "editor");
    let line = editor_of(state, &key)
        .and_then(|editor| outline::outline(&editor.text()).into_iter().nth(index))
        .map(|h| h.line);
    reveal_line(state, &key, line, tx);
}

fn put_caret<'a>(state: &'a mut State, key: &str, line: usize) -> Option<&'a mut rune::TextEdit> {
    let id = surface_of_editor(key)?;
    let open = state.notebook.surface_mut(&id)?.open_mut()?;
    let model::Draft::Field(field) = &mut open.draft else {
        return None;
    };
    let above = field.text.split_inclusive('\n').take(line - 1);
    field.set_caret(above.map(str::len).sum());
    Some(field)
}

fn reveal_line(state: &mut State, key: &str, line: Option<usize>, tx: &mut Tx) {
    if let Some(line) = line
        && let Some(field) = put_caret(state, key, line)
    {
        field.focused = true;
        tx.focus(key.to_owned(), false);
    }
    if line.is_some()
        && let Some(id) = surface_of_editor(key)
    {
        crate::places::sent(state, view::key(&id, "scroll"));
    }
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

pub(crate) fn image_widths(state: &State) -> std::collections::HashMap<Option<String>, f32> {
    let mut widths = std::collections::HashMap::new();
    for (root, editor, _) in open_notes(state) {
        let widest: &mut f32 = widths.entry(root).or_default();
        *widest = widest.max(editor.width);
    }
    widths
}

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

pub(crate) fn tile_saved_hash<'a>(state: &'a State, tile: &str) -> Option<&'a str> {
    let surface = state.notebook.tiles.get(tile)?;
    if !surface.pinned {
        return None;
    }
    let open = surface.open()?;
    (!open.hash.is_empty()).then_some(open.hash.as_str())
}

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
            model::Draft::Field(_) | model::Draft::AttnDoc(_) => None,
        })
}

#[derive(Default)]
pub(crate) struct EditorPlace {
    pub(crate) host: Option<String>,
    pub(crate) root: Option<String>,
    pub(crate) notebook_root: Option<String>,
    pub(crate) on_notebook: bool,
    pub(crate) dir: String,
    pub(crate) doc_abs: Option<String>,
}

pub(crate) fn place_of_editor(state: &State, key: &str) -> Option<EditorPlace> {
    if attn_tile::is_editor_part(key) {
        return Some(crate::module::editor::place());
    }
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
