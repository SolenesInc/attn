use attn_protocol::{
    DocConvertMessage, DocConvertResultMessage, DocCopyToNotebookMessage,
    DocCopyToNotebookResultMessage, DocExportMarkdownMessage, DocExportMarkdownResultMessage,
};
use rune::Tx;

use super::model::{Draft, Home, Site, Surface, SurfaceId, join_posix};
use super::{block_docs, io, live_docs, params::Params, view};
use crate::State;

fn target_path_and_host(surface: &Surface) -> Option<(String, Option<String>, Home, bool)> {
    let open = surface.open()?;
    let (path, host) = match &open.home.site {
        Site::Notebook(_) => (open.path.clone(), None),
        Site::Folder(root) => (join_posix(root, &open.path), None),
        Site::Tile { host, root } => (join_posix(root, &open.path), host.clone()),
    };
    Some((path, host, open.home.clone(), surface.pinned))
}

fn begin_action(state: &mut State, id: &SurfaceId) -> Option<u64> {
    let surface = state.notebook.surface_mut(id)?;
    let load = surface.load;
    let open = surface.open_mut()?;
    if open.action_busy {
        return None;
    }
    open.action_busy = true;
    open.action_error = None;
    Some(load)
}

fn finish_action(state: &mut State, id: &SurfaceId, load: u64, error: Option<String>) -> bool {
    if let Some(surface) = state.notebook.surface_mut(id)
        && surface.load == load
        && let Some(open) = surface.open_mut()
    {
        open.action_busy = false;
        open.action_error = error;
        return true;
    }
    false
}

fn run_after_flush(
    state: &mut State,
    id: &SurfaceId,
    tx: &mut Tx,
    run: impl FnOnce(&mut State, &mut Tx) + 'static,
) {
    live_docs::flush(state, id);
    let dirty = state
        .notebook
        .surface(id)
        .and_then(Surface::open)
        .is_some_and(super::model::Open::dirty);
    let has_ot = block_docs::has_session(state, id);
    if has_ot {
        block_docs::when_synced(state, id, tx, run);
    } else if dirty {
        io::leave_then(state, id, tx, run);
    } else {
        run(state, tx);
    }
}

pub(crate) fn dismiss_notice(state: &mut State, id: &SurfaceId) {
    if let Some(open) = state.notebook.surface_mut(id).and_then(Surface::open_mut) {
        open.action_error = None;
    }
}

pub(crate) fn resolve_sync_conflicts(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let cleared = state
        .notebook
        .surface_mut(id)
        .and_then(Surface::open_mut)
        .is_some_and(|open| {
            let changed = match &mut open.draft {
                Draft::AttnDoc(ed) => ed.clear_sync_conflicts(),
                Draft::Field(_) | Draft::Note(_) => false,
            };
            open.sync_conflict = false;
            changed
        });
    if cleared {
        let editor_key = view::key(id, "editor");
        super::edited_attndoc(state, &editor_key, tx);
    }
}

pub(crate) fn convert(state: &mut State, id: &SurfaceId, target: &'static str, tx: &mut Tx) {
    let sid = id.clone();
    run_after_flush(state, id, tx, move |state, tx| {
        convert_flushed(state, &sid, target, tx);
    });
}

fn convert_flushed(state: &mut State, id: &SurfaceId, target: &'static str, tx: &mut Tx) {
    let Some((path, host, home, pinned)) =
        state.notebook.surface(id).and_then(target_path_and_host)
    else {
        return;
    };
    let Some(load) = begin_action(state, id) else {
        return;
    };
    let sid = id.clone();
    state.ask(
        move |request_id| DocConvertMessage {
            path,
            host,
            target: attn_protocol::DocConvertTarget::from_wire(target),
            request_id,
            ..DocConvertMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(reply) => match reply.parse::<DocConvertResultMessage>() {
                Some(res) if res.success => {
                    if !finish_action(state, &sid, load, None) {
                        return;
                    }
                    let Some(new_path) = res.path.filter(|p| !p.is_empty() && !pinned) else {
                        return;
                    };
                    let shown_path = match &home.site {
                        Site::Notebook(_) => new_path,
                        Site::Folder(root) | Site::Tile { root, .. } => new_path
                            .strip_prefix(&format!("{}/", root.trim_end_matches('/')))
                            .unwrap_or(&new_path)
                            .to_owned(),
                    };
                    io::open(state, &sid, shown_path, tx);
                }
                Some(res) => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some(
                            res.error
                                .unwrap_or_else(|| "Could not convert document".to_owned()),
                        ),
                    );
                }
                None => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some("Could not convert document".to_owned()),
                    );
                }
            },
            Err(msg) => {
                finish_action(state, &sid, load, Some(msg));
            }
        },
        tx,
    );
}

pub(crate) fn copy_to_notebook(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let sid = id.clone();
    run_after_flush(state, id, tx, move |state, tx| {
        copy_to_notebook_flushed(state, &sid, tx);
    });
}

fn copy_to_notebook_flushed(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some((path, host, _, _)) = state.notebook.surface(id).and_then(target_path_and_host) else {
        return;
    };
    let Some(load) = begin_action(state, id) else {
        return;
    };
    let sid = id.clone();
    state.ask(
        move |request_id| DocCopyToNotebookMessage {
            path,
            host,
            notebook_path: None,
            request_id,
            ..DocCopyToNotebookMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(reply) => {
                match reply.parse::<DocCopyToNotebookResultMessage>() {
                    Some(res) if res.success => {
                        if !finish_action(state, &sid, load, None) {
                            return;
                        }
                        if let Some(nb_path) = res.notebook_path.filter(|p| !p.is_empty()) {
                            open_notebook_doc(state, &nb_path, tx);
                        }
                    }
                    Some(res) => {
                        finish_action(
                            state,
                            &sid,
                            load,
                            Some(res.error.unwrap_or_else(|| {
                                "Could not copy document to Notebook".to_owned()
                            })),
                        );
                    }
                    None => {
                        finish_action(
                            state,
                            &sid,
                            load,
                            Some("Could not copy document to Notebook".to_owned()),
                        );
                    }
                }
            }
            Err(msg) => {
                finish_action(state, &sid, load, Some(msg));
            }
        },
        tx,
    );
}

pub(crate) fn export_markdown(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let sid = id.clone();
    run_after_flush(state, id, tx, move |state, tx| {
        export_markdown_flushed(state, &sid, tx);
    });
}

fn export_markdown_flushed(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some((path, host, _, _)) = state.notebook.surface(id).and_then(target_path_and_host) else {
        return;
    };
    let Some(load) = begin_action(state, id) else {
        return;
    };
    let sid = id.clone();
    state.ask(
        move |request_id| DocExportMarkdownMessage {
            path,
            host,
            request_id,
            ..DocExportMarkdownMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(reply) => match reply.parse::<DocExportMarkdownResultMessage>() {
                Some(res) if res.success => {
                    if !finish_action(state, &sid, load, None) {
                        return;
                    }
                    if let Some(md) = res.markdown {
                        tx.copy(md);
                        state
                            .window
                            .notify("Copied Markdown to clipboard".to_owned(), tx);
                    }
                }
                Some(res) => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some(
                            res.error
                                .unwrap_or_else(|| "Could not export Markdown".to_owned()),
                        ),
                    );
                }
                None => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some("Could not export Markdown".to_owned()),
                    );
                }
            },
            Err(msg) => {
                finish_action(state, &sid, load, Some(msg));
            }
        },
        tx,
    );
}

fn open_notebook_doc(state: &mut State, nb_path: &str, tx: &mut Tx) {
    if state
        .notebook
        .fullscreen
        .as_ref()
        .is_some_and(Surface::on_notebook)
    {
        io::open(state, &SurfaceId::Fullscreen, nb_path.to_owned(), tx);
    } else if let Some(tile) = state
        .notebook
        .tiles
        .iter()
        .find(|(_, s)| !s.pinned && s.on_notebook())
        .map(|(t, _)| t.clone())
    {
        io::open(state, &SurfaceId::Tile(tile), nb_path.to_owned(), tx);
    } else {
        super::open_tile_at(
            state,
            Params {
                path: Some(nb_path.to_owned()),
                ..Params::default()
            },
            tx,
        );
    }
}
