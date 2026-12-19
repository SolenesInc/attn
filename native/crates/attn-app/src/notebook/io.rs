use attn_protocol::{
    DesktopUpdateTileMessage, FsListMessage, FsListResultMessage, FsReadMessage,
    FsReadResultMessage, FsWriteMessage, FsWriteResultMessage, NotebookBacklinksMessage,
    NotebookBacklinksResultMessage, TileDocumentReadMessage, TileDocumentReadResultMessage,
    TileDocumentWriteMessage, TileDocumentWriteResultMessage,
};
use rune::Tx;

use super::file_kind::{FileKind, file_kind};
use super::model::{Backlinks, Doc, Home, Listing, Open, Surface, SurfaceId};
use super::params::Params;
use crate::State;
use crate::requests::Refused;

pub(crate) const PREFERRED: [&str; 2] = ["knowledge/index.md", "index.md"];

pub(crate) fn root(state: &State, surface: &Surface) -> Option<String> {
    let root = surface.root.as_deref()?;
    if surface.is_tile_doc() {
        return Some(root.to_owned());
    }
    Some(super::resolved_watch_root(state, root))
}

fn root_of(state: &State, id: &SurfaceId) -> Option<String> {
    state.notebook.surface(id).and_then(|s| root(state, s))
}

fn home_of(state: &State, id: &SurfaceId) -> Home {
    if let Some(surface) = state.notebook.surface(id)
        && surface.is_tile_doc()
    {
        return Home::Tile {
            host: surface.host.clone(),
            root: surface.root.clone().unwrap_or_else(|| "/".to_owned()),
        };
    }
    match root_of(state, id) {
        Some(root) => Home::Folder(root),
        None => Home::Notebook(super::notebook_root(state)),
    }
}

fn home_root(state: &State, home: &Home) -> Option<String> {
    match home {
        Home::Folder(root) => Some(root.clone()),
        Home::Notebook(read_in) => read_in
            .clone()
            .filter(|r| Some(r) != super::notebook_root(state).as_ref()),
        Home::Tile { .. } => None,
    }
}

pub(crate) fn list(state: &mut State, id: &SurfaceId, folder: &str, tx: &mut Tx) {
    let root = root_of(state, id);
    let Some(surface) = state.notebook.surface_mut(id) else {
        return;
    };
    surface
        .tree
        .folders
        .entry(folder.to_owned())
        .or_insert(Listing::Loading);
    let (id, folder) = (id.clone(), folder.to_owned());
    let asked = folder.clone();
    state.ask(
        move |request_id| FsListMessage {
            path: Some(asked).filter(|p| !p.is_empty()),
            root,
            request_id: Some(request_id),
            ..FsListMessage::new()
        },
        move |state, answer, _| {
            let listing = match answer.outcome() {
                Ok(reply) => match reply.parse::<FsListResultMessage>() {
                    Some(result) => {
                        let mut entries = result.entries.unwrap_or_default();
                        entries.sort_by(|a, b| {
                            b.is_dir
                                .cmp(&a.is_dir)
                                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                        });
                        Listing::Listed(entries)
                    }
                    None => Listing::Failed("Filesystem list failed".into()),
                },
                Err(error) => Listing::Failed(error),
            };
            if let Some(surface) = state.notebook.surface_mut(&id) {
                surface.tree.folders.insert(folder, listing);
            }
        },
        tx,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Nav {
    Initial,
    Visit,
    History,
}

pub(crate) fn open(state: &mut State, id: &SurfaceId, path: String, tx: &mut Tx) {
    open_with(state, id, path, Nav::Visit, tx);
}

pub(crate) fn open_with(state: &mut State, id: &SurfaceId, path: String, nav: Nav, tx: &mut Tx) {
    let id = id.clone();
    leave_then(state, &id.clone(), tx, move |state, tx| {
        read_with(state, &id, path, nav, tx)
    });
}

pub(crate) fn leave_then(
    state: &mut State,
    id: &SurfaceId,
    tx: &mut Tx,
    then: impl FnOnce(&mut State, &mut Tx) + 'static,
) {
    super::live_docs::flush(state, id);
    let Some(open) = state.notebook.surface(id).and_then(Surface::open) else {
        return then(state, tx);
    };
    if open.save.conflict.is_some() {
        return;
    }
    if !open.dirty() && open.save.writing.is_none() {
        return then(state, tx);
    }
    let writing = open.save.writing.is_some();
    state.notebook.after_save.insert(id.clone(), Box::new(then));
    if !writing {
        write(state, Place::Surface(id.clone()), None, tx);
    }
}

pub(crate) fn read(state: &mut State, id: &SurfaceId, path: String, tx: &mut Tx) {
    read_with(state, id, path, Nav::Initial, tx);
}

pub(crate) fn read_with(state: &mut State, id: &SurfaceId, path: String, nav: Nav, tx: &mut Tx) {
    if matches!(id, SurfaceId::Fullscreen) {
        state.notebook.last_path = Some(path.clone());
    }
    remember_path(state, id, &path, tx);
    let root = root_of(state, id);
    let home = home_of(state, id);
    let abs_root = match &home {
        Home::Folder(r) => Some(r.clone()),
        Home::Notebook(r) => r.clone().or_else(|| super::notebook_root(state)),
        Home::Tile { .. } => None,
    };
    if let Some(abs_root) = abs_root {
        let now_ms = state.wall_ms();
        let profile = state.facts.profiles.selected.clone();
        state.notebook.record_visited(
            &profile,
            format!("{}/{}", abs_root.trim_end_matches('/'), path),
            now_ms,
        );
    }
    super::collab::forget(state, id);
    super::live_docs::cancel_attach(state, id);
    super::block_docs::detach(state, id);
    let Some(surface) = state.notebook.surface_mut(id) else {
        return;
    };
    if nav == Nav::Visit
        && !surface.pinned
        && let Some(previous) = surface.path().map(str::to_owned)
    {
        surface.history.visit(previous, &path);
    }
    surface.load += 1;
    surface.backlinks = Backlinks::None;
    let kind = file_kind(&path);
    if kind == FileKind::Binary {
        surface.doc = Doc::Binary { path };
        return;
    }
    let shown = match std::mem::replace(&mut surface.doc, Doc::Empty) {
        Doc::Open(open) => Some(open),
        Doc::Loading { shown, .. } => shown,
        _ => None,
    };
    surface.doc = Doc::Loading {
        path: path.clone(),
        shown,
    };
    let load = surface.load;
    if let Home::Tile { host, root } = home.clone() {
        let full = super::model::join_posix(&root, &path);
        let id = id.clone();
        state.ask(
            move |request_id| TileDocumentReadMessage {
                host,
                path: full,
                request_id: Some(request_id),
                ..TileDocumentReadMessage::new()
            },
            move |state, answer, tx| {
                let read = parse_remote_read(answer);
                let Some(surface) = state.notebook.surface_mut(&id).filter(|s| s.load == load)
                else {
                    return;
                };
                match read {
                    Ok((content, hash)) => {
                        surface.show(Open::read(home, path, kind, content, hash));
                        if kind == FileKind::Markdown {
                            super::collab::probe(state, &id, tx);
                        } else if kind == FileKind::AttnDoc {
                            super::block_docs::attach(state, &id, tx);
                        }
                    }
                    Err(error) => surface.doc = Doc::Failed { path, error },
                }
            },
            tx,
        );
        return;
    }
    let (id, asked) = (id.clone(), path.clone());
    state.ask(
        move |request_id| FsReadMessage {
            path: asked,
            root,
            request_id: Some(request_id),
            ..FsReadMessage::new()
        },
        move |state, answer, tx| {
            let read = answer.outcome().and_then(|reply| {
                reply
                    .parse::<FsReadResultMessage>()
                    .and_then(|r| r.result)
                    .ok_or_else(|| "Could not read this file".to_owned())
            });
            let Some(surface) = state.notebook.surface_mut(&id).filter(|s| s.load == load) else {
                return;
            };
            match read {
                Ok(file) => {
                    let open = Open::read(home, path.clone(), kind, file.content, file.hash);
                    surface.show(open);
                    if matches!(kind, FileKind::Markdown | FileKind::AttnDoc)
                        && surface.on_notebook()
                    {
                        backlinks(state, &id, path, tx);
                    }
                    if kind == FileKind::Markdown {
                        super::collab::probe(state, &id, tx);
                    } else if kind == FileKind::AttnDoc {
                        super::block_docs::attach(state, &id, tx);
                    }
                }
                Err(error) => surface.doc = Doc::Failed { path, error },
            }
        },
        tx,
    );
}

pub(crate) fn refresh_after_detach(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some((load, path, home)) = state.notebook.surface(id).and_then(|s| {
        let open = s.open()?;
        Some((s.load, open.path.clone(), open.home.clone()))
    }) else {
        return;
    };
    let Home::Tile { host, root } = home else {
        return follow_disk(state, id, tx);
    };
    let full = super::model::join_posix(&root, &path);
    let id = id.clone();
    state.ask(
        move |request_id| TileDocumentReadMessage {
            host,
            path: full,
            request_id: Some(request_id),
            ..TileDocumentReadMessage::new()
        },
        move |state, answer, _| {
            let Ok((content, hash)) = parse_remote_read(answer) else {
                return;
            };
            let Some(open) = state
                .notebook
                .surface_mut(&id)
                .filter(|s| s.load == load)
                .and_then(Surface::open_mut)
                .filter(|o| {
                    o.path == path
                        && o.live.is_none()
                        && !o.block_ot
                        && o.save.writing.is_none()
                        && o.save.conflict.is_none()
                })
            else {
                return;
            };
            if open.dirty() {
                if content == open.disk {
                    open.hash = hash;
                }
                return;
            }
            if hash == open.hash && content == open.disk {
                return;
            }
            open.reread(content, hash);
            state.notebook.revision += 1;
        },
        tx,
    );
}

pub(crate) fn follow_disk(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(surface) = state.notebook.surface(id) else {
        return;
    };
    let load = surface.load;
    let Doc::Open(open) = &surface.doc else {
        return;
    };
    if open.live.is_some()
        || open.block_ot
        || super::block_docs::has_session(state, id)
        || open.dirty()
        || open.save.writing.is_some()
        || open.save.conflict.is_some()
    {
        return;
    }
    let root = home_root(state, &open.home);
    let (id, path) = (id.clone(), open.path.clone());
    let asked = path.clone();
    state.ask(
        move |request_id| FsReadMessage {
            path: asked,
            root,
            request_id: Some(request_id),
            ..FsReadMessage::new()
        },
        move |state, answer, tx| {
            let read = answer.outcome().and_then(|reply| {
                reply
                    .parse::<FsReadResultMessage>()
                    .and_then(|r| r.result)
                    .ok_or_else(|| "Could not read this file".to_owned())
            });
            let Some(surface) = state.notebook.surface_mut(&id).filter(|s| s.load == load) else {
                return;
            };
            let on_notebook = surface.on_notebook();
            let Some(open) = surface.open_mut().filter(|o| o.path == path) else {
                return;
            };
            if open.live.is_some()
                || open.block_ot
                || open.save.writing.is_some()
                || open.save.conflict.is_some()
            {
                return;
            }
            if open.dirty() {
                if let Ok(file) = read
                    && file.content == open.disk
                {
                    open.hash = file.hash;
                }
                return;
            }
            match read {
                Ok(file) if file.hash == open.hash => {}
                Ok(file) => {
                    let editor_key = super::view::key(&id, "editor");
                    let had_cell = match &open.draft {
                        super::model::Draft::Note(editor) => {
                            editor.active_table_cell_key(&editor_key)
                        }
                        super::model::Draft::Field(_) | super::model::Draft::AttnDoc(_) => None,
                    };
                    let has_backlinks = matches!(open.kind, FileKind::Markdown | FileKind::AttnDoc);
                    open.reread(file.content, file.hash);
                    super::restore_table_focus(state, &id, had_cell, tx);
                    if has_backlinks && on_notebook {
                        backlinks(state, &id, path, tx);
                    }
                }
                Err(error) => surface.doc = Doc::Failed { path, error },
            }
        },
        tx,
    );
}

pub(crate) fn backlinks(state: &mut State, id: &SurfaceId, path: String, tx: &mut Tx) {
    if state.notebook.surface(id).is_some_and(|s| s.pinned) {
        return;
    }
    let Some(surface) = state.notebook.surface_mut(id) else {
        return;
    };
    surface.backlinks = Backlinks::Loading;
    let (load, id) = (surface.load, id.clone());
    state.ask(
        move |request_id| NotebookBacklinksMessage {
            path,
            request_id: Some(request_id),
            ..NotebookBacklinksMessage::new()
        },
        move |state, answer, _| {
            let entries = answer
                .parse::<NotebookBacklinksResultMessage>()
                .filter(|r| r.success)
                .and_then(|r| r.entries)
                .unwrap_or_default();
            if let Some(surface) = state.notebook.surface_mut(&id).filter(|s| s.load == load) {
                surface.backlinks = Backlinks::Listed(entries);
            }
        },
        tx,
    );
}

#[derive(Clone)]
pub(crate) enum Place {
    Surface(SurfaceId),
    Shelf(u64),
}

pub(crate) type Then = Box<dyn FnOnce(&mut State, &mut Tx)>;

fn open_at<'a>(state: &'a mut State, place: &Place) -> Option<&'a mut Open> {
    match place {
        Place::Surface(id) => state.notebook.surface_mut(id)?.open_mut(),
        Place::Shelf(id) => state.notebook.shelf.get_mut(*id),
    }
}

fn writing(state: &State, write_id: u64) -> Option<Place> {
    let notebook = &state.notebook;
    let sends = |surface: &Surface| {
        surface
            .open()
            .and_then(|o| o.save.writing.as_ref())
            .is_some_and(|(id, _)| *id == write_id)
    };
    if notebook.fullscreen.as_ref().is_some_and(sends) {
        return Some(Place::Surface(SurfaceId::Fullscreen));
    }
    if let Some(tile) = notebook
        .tiles
        .iter()
        .find(|(_, s)| sends(s))
        .map(|(t, _)| t)
    {
        return Some(Place::Surface(SurfaceId::Tile(tile.clone())));
    }
    notebook.shelf.writing(write_id).map(Place::Shelf)
}

pub(crate) fn write(state: &mut State, place: Place, over: Option<Option<String>>, tx: &mut Tx) {
    let write_id = state.notebook.next_write();
    let Some(open) = open_at(state, &place) else {
        return;
    };
    if open.save.writing.is_some() && over.is_none() {
        return;
    }
    let base = match over {
        Some(base) => base,
        None => Some(open.hash.clone()).filter(|h| !h.is_empty()),
    };
    let content = open.draft.text();
    let sent_rev = match &open.draft {
        super::model::Draft::AttnDoc(ed) => ed.edit_rev,
        super::model::Draft::Field(_) | super::model::Draft::Note(_) => 0,
    };
    let notice_stood = open.save.error.is_some() || open.save.conflict.is_some();
    open.save.writing = Some((write_id, content.clone()));
    open.save.error = None;
    open.save.conflict = None;
    let (path, home) = (open.path.clone(), open.home.clone());
    if notice_stood && let Place::Surface(id) = &place {
        notice_moves(state, id, tx);
    }
    let sent = content.clone();
    if let Home::Tile { host, root } = home {
        let full = super::model::join_posix(&root, &path);
        state.ask(
            move |request_id| TileDocumentWriteMessage {
                host,
                path: full,
                content,
                base_hash: base,
                request_id: Some(request_id),
                ..TileDocumentWriteMessage::new()
            },
            move |state, answer, tx| {
                let outcome = answer.outcome().and_then(|reply| {
                    let result = reply
                        .parse::<TileDocumentWriteResultMessage>()
                        .ok_or_else(|| "Could not save this file".to_owned())?;
                    Ok(WriteOutcome {
                        conflict: result.conflict.unwrap_or(false),
                        current_hash: result.current_hash,
                        hash: result.hash,
                    })
                });
                finish_write(state, write_id, sent, sent_rev, outcome, tx);
            },
            tx,
        );
        return;
    }
    let root = home_root(state, &home);
    let asked = path.clone();
    state.ask(
        move |request_id| FsWriteMessage {
            path: asked,
            content,
            base_hash: base,
            root,
            request_id: Some(request_id),
            ..FsWriteMessage::new()
        },
        move |state, answer, tx| {
            let outcome = answer.outcome().and_then(|reply| {
                let result = reply
                    .parse::<FsWriteResultMessage>()
                    .and_then(|r| r.result)
                    .ok_or_else(|| "Could not save this file".to_owned())?;
                Ok(WriteOutcome {
                    conflict: result.conflict,
                    current_hash: result.current_hash,
                    hash: result.hash,
                })
            });
            finish_write(state, write_id, sent, sent_rev, outcome, tx);
        },
        tx,
    );
}

struct WriteOutcome {
    conflict: bool,
    current_hash: Option<String>,
    hash: Option<String>,
}

fn parse_remote_read(answer: crate::requests::Answer) -> Result<(String, String), String> {
    answer.outcome().and_then(|reply| {
        let result = reply
            .parse::<TileDocumentReadResultMessage>()
            .ok_or_else(|| "Could not read this file".to_owned())?;
        let content = result
            .content
            .ok_or_else(|| "Could not read this file".to_owned())?;
        Ok((content, result.hash.unwrap_or_default()))
    })
}

fn finish_write(
    state: &mut State,
    write_id: u64,
    sent: String,
    sent_rev: u64,
    result: Result<WriteOutcome, String>,
    tx: &mut Tx,
) {
    let now = tx.clock();
    let Some(place) = writing(state, write_id) else {
        return;
    };
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let Some(open) = open_at(state, &place) else {
        return;
    };
    open.save.writing = None;
    match result {
        Ok(result) if result.conflict => {
            open.save.conflict = Some(result.current_hash.filter(|h| !h.is_empty()));
            failed(state, &place, tx);
        }
        Ok(result) => {
            open.disk = sent;
            open.clean_rev = sent_rev;
            open.hash = result.hash.unwrap_or_default();
            open.save.saved_at = Some(now);
            landed(state, &place, tx);
        }
        Err(error) => {
            open.save.error = Some(error);
            if !connected {
                open.edited_at = Some(now);
            }
            failed(state, &place, tx);
        }
    }
}

fn landed(state: &mut State, place: &Place, tx: &mut Tx) {
    match place {
        Place::Surface(id) => {
            if let Some(waiting) = state.notebook.after_save.remove(id) {
                leave_then(state, id, tx, waiting);
            } else if state
                .notebook
                .surface(id)
                .and_then(Surface::open)
                .is_some_and(|o| o.dirty() && o.edited_at.is_none())
            {
                super::edited(state, id, tx);
            }
        }
        Place::Shelf(id) => {
            if state.notebook.shelf.get(*id).is_some_and(Open::dirty) {
                write(state, place.clone(), None, tx);
            } else if let Some(shelved) = state.notebook.shelf.remove(*id)
                && state.window.tile.is_some()
            {
                let (tile, host, root, open) = shelved.into_parts();
                let (path, content, hash) = (open.path, open.disk, open.hash);
                crate::desktop::to_main(
                    state,
                    Box::new(move |state: &mut State, _: &mut Tx| {
                        let sid = SurfaceId::Tile(tile);
                        if let Some(surface) = state.notebook.surface_mut(&sid)
                            && surface.host == host
                            && surface.root == root
                            && let Some(shown) = surface.open_mut()
                            && shown.path == path
                            && shown.live.is_none()
                            && !shown.block_ot
                            && !shown.dirty()
                            && shown.save.writing.is_none()
                            && (shown.disk != content || shown.hash != hash)
                        {
                            shown.reread(content, hash);
                            state.notebook.revision += 1;
                        }
                    }),
                );
            }
        }
    }
}

fn failed(state: &mut State, place: &Place, tx: &mut Tx) {
    match place {
        Place::Surface(id) => {
            state.notebook.after_save.remove(id);
            notice_moves(state, id, tx);
        }
        Place::Shelf(id) => {
            let notice = state.notebook.shelf.get(*id).and_then(save_notice);
            if let Some(notice) = notice
                && state.window.tile.is_none()
            {
                state.window.notify(notice, tx);
            }
        }
    }
}

pub(crate) fn save_notice(open: &Open) -> Option<String> {
    let path = &open.path;
    match (&open.save.conflict, &open.save.error) {
        (Some(_), _) => Some(format!("Could not save {path}: it changed on disk")),
        (None, Some(error)) => Some(format!("Could not save {path}: {error}")),
        (None, None) => None,
    }
}

pub(super) fn remember_path(state: &mut State, id: &SurfaceId, path: &str, tx: &mut Tx) {
    let SurfaceId::Tile(tile) = id else {
        return;
    };
    let Some(root) = state.notebook.tiles.get(tile).map(|s| s.root.clone()) else {
        return;
    };
    let params = Params {
        root,
        path: Some(path.to_owned()),
    }
    .wire();
    update_tile(state, tile, params, tx);
}

pub(crate) fn update_tile(state: &mut State, tile: &str, params: String, tx: &mut Tx) {
    let Some((desktop, current)) = tile_params(state, tile) else {
        return;
    };
    if current == params {
        return;
    }
    let tile = tile.to_owned();
    state.act(
        move |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id: desktop,
            tile_id: tile,
            tile_params: Some(params),
            ..DesktopUpdateTileMessage::new()
        },
        Refused::Quiet,
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn update_markdown_tile(state: &mut State, tile: &str, params: String, tx: &mut Tx) {
    let Some((desktop, current)) = state.facts.desktops.iter().find_map(|desktop| {
        desktop
            .leaves()
            .into_iter()
            .find_map(|leaf| match leaf.tile() {
                Some(("markdown", params)) if leaf.id == tile => {
                    Some((desktop.id.clone(), params.to_owned()))
                }
                _ => None,
            })
    }) else {
        return;
    };
    if current == params {
        return;
    }
    let tile = tile.to_owned();
    state.act(
        move |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id: desktop,
            tile_id: tile,
            tile_params: Some(params),
            ..DesktopUpdateTileMessage::new()
        },
        Refused::Quiet,
        |_, _, _| {},
        tx,
    );
}

pub(crate) fn tile_params(state: &State, tile: &str) -> Option<(String, String)> {
    state.facts.desktops.iter().find_map(|desktop| {
        desktop
            .leaves()
            .into_iter()
            .find_map(|leaf| match leaf.tile() {
                Some(("notebook", params)) if leaf.id == tile => {
                    Some((desktop.id.clone(), params.to_owned()))
                }
                _ => None,
            })
    })
}

fn notice_moves(state: &State, id: &SurfaceId, tx: &mut Tx) {
    let key = super::view::key(id, "editor");
    if let Some(editor) = super::editor_of(state, &key) {
        tx.keep_on_screen(if editor.focused {
            format!("{key}.caret")
        } else {
            format!("{key}.line.{}", editor.doc.id(editor.doc.caret.line))
        });
    }
    tx.instant();
}
