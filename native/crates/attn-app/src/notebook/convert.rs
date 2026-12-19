use attn_protocol::{
    DocConvertMessage, DocConvertResultMessage, DocCopyBackMessage, DocCopyBackResultMessage,
    DocCopyToNotebookMessage, DocCopyToNotebookResultMessage, DocExportMarkdownMessage,
    DocExportMarkdownResultMessage,
};
use rune::Tx;
use serde_json::json;

use super::model::{DocActionNotice, Draft, Home, Surface, SurfaceId, join_posix};
use super::{block_docs, io, live_docs, params::Params, view};
use crate::State;

fn target_path_and_host(surface: &Surface) -> Option<(String, Option<String>, Home, bool)> {
    let open = surface.open()?;
    let (path, host) = match &open.home {
        Home::Notebook(_) => (open.path.clone(), None),
        Home::Folder(root) => (join_posix(root, &open.path), None),
        Home::Tile { host, root } => (join_posix(root, &open.path), host.clone()),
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
    open.action_notice = None;
    Some(load)
}

fn finish_action(
    state: &mut State,
    id: &SurfaceId,
    load: u64,
    notice: Option<DocActionNotice>,
) -> bool {
    if let Some(surface) = state.notebook.surface_mut(id)
        && surface.load == load
        && let Some(open) = surface.open_mut()
    {
        open.action_busy = false;
        open.action_notice = notice;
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
        open.action_notice = None;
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
    let req_host = host.clone();
    state.ask(
        move |request_id| DocConvertMessage {
            path,
            host: req_host,
            target: target.to_owned(),
            request_id,
            ..DocConvertMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(reply) => match reply.parse::<DocConvertResultMessage>() {
                Some(res) if res.success => {
                    if !finish_action(state, &sid, load, None) {
                        return;
                    }
                    if let Some(new_path) = res.path.filter(|p| !p.is_empty()) {
                        if pinned {
                            if let SurfaceId::Tile(tile) = &sid {
                                let abs_path = match &home {
                                    Home::Notebook(nb_root) => nb_root
                                        .clone()
                                        .or_else(|| super::notebook_root(state))
                                        .map(|r| join_posix(&r, &new_path))
                                        .unwrap_or(new_path),
                                    Home::Folder(root) => {
                                        if new_path.starts_with('/') {
                                            new_path
                                        } else {
                                            join_posix(root, &new_path)
                                        }
                                    }
                                    Home::Tile { .. } => new_path,
                                };
                                let params = match host.as_deref().filter(|h| !h.is_empty()) {
                                    Some(h) => json!({ "path": abs_path, "host": h }).to_string(),
                                    None => json!({ "path": abs_path }).to_string(),
                                };
                                io::update_markdown_tile(state, tile, params, tx);
                            }
                            return;
                        }
                        match home {
                            Home::Notebook(_) => {
                                io::open(state, &sid, new_path, tx);
                            }
                            Home::Folder(root) => {
                                let prefix = format!("{}/", root.trim_end_matches('/'));
                                let rel = new_path
                                    .strip_prefix(&prefix)
                                    .unwrap_or(&new_path)
                                    .to_owned();
                                io::open(state, &sid, rel, tx);
                            }
                            Home::Tile { .. } => {
                                let session = super::agent::of(state, &sid).map(|s| s.id.clone());
                                crate::opener::open_markdown(state, new_path, host, session, tx);
                            }
                        }
                    }
                }
                Some(res) => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some(DocActionNotice {
                            is_error: true,
                            message: res
                                .error
                                .unwrap_or_else(|| "Could not convert document".to_owned()),
                            diff: None,
                            confirm_full_export: false,
                        }),
                    );
                }
                None => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some(DocActionNotice {
                            is_error: true,
                            message: "Could not convert document".to_owned(),
                            diff: None,
                            confirm_full_export: false,
                        }),
                    );
                }
            },
            Err(msg) => {
                finish_action(
                    state,
                    &sid,
                    load,
                    Some(DocActionNotice {
                        is_error: true,
                        message: msg,
                        diff: None,
                        confirm_full_export: false,
                    }),
                );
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
            Ok(reply) => match reply.parse::<DocCopyToNotebookResultMessage>() {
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
                        Some(DocActionNotice {
                            is_error: true,
                            message: res.error.unwrap_or_else(|| {
                                "Could not copy document to Notebook".to_owned()
                            }),
                            diff: None,
                            confirm_full_export: false,
                        }),
                    );
                }
                None => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some(DocActionNotice {
                            is_error: true,
                            message: "Could not copy document to Notebook".to_owned(),
                            diff: None,
                            confirm_full_export: false,
                        }),
                    );
                }
            },
            Err(msg) => {
                finish_action(
                    state,
                    &sid,
                    load,
                    Some(DocActionNotice {
                        is_error: true,
                        message: msg,
                        diff: None,
                        confirm_full_export: false,
                    }),
                );
            }
        },
        tx,
    );
}

pub(crate) fn copy_back(state: &mut State, id: &SurfaceId, confirm_full_export: bool, tx: &mut Tx) {
    let sid = id.clone();
    run_after_flush(state, id, tx, move |state, tx| {
        copy_back_flushed(state, &sid, confirm_full_export, tx);
    });
}

fn copy_back_flushed(state: &mut State, id: &SurfaceId, confirm_full_export: bool, tx: &mut Tx) {
    let Some(notebook_path) = state
        .notebook
        .surface(id)
        .filter(|s| s.on_notebook())
        .and_then(Surface::open)
        .map(|o| o.path.clone())
    else {
        return;
    };
    let Some(load) = begin_action(state, id) else {
        return;
    };
    let sid = id.clone();
    state.ask(
        move |request_id| DocCopyBackMessage {
            notebook_path,
            confirm_full_export: confirm_full_export.then_some(true),
            request_id,
            ..DocCopyBackMessage::new()
        },
        move |state, answer, tx| {
            if let Some(res) = answer.parse::<DocCopyBackResultMessage>() {
                if res.success {
                    if !finish_action(state, &sid, load, None) {
                        return;
                    }
                    let dest = res
                        .source_path
                        .as_deref()
                        .and_then(|p| p.rsplit('/').next())
                        .unwrap_or("source file");
                    state.window.notify(format!("Copied back to {dest}"), tx);
                } else {
                    let needs_confirm = res.needs_confirmation == Some(true);
                    let msg = res.error.unwrap_or_else(|| {
                        if needs_confirm {
                            "Source slices are missing; confirm full Markdown export to overwrite."
                                .to_owned()
                        } else if res.conflict == Some(true) {
                            "Source Markdown file changed on disk; copy-back refused.".to_owned()
                        } else {
                            "Could not copy back to source file".to_owned()
                        }
                    });
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some(DocActionNotice {
                            is_error: !needs_confirm,
                            message: msg,
                            diff: res.diff.filter(|d| !d.is_empty()),
                            confirm_full_export: needs_confirm,
                        }),
                    );
                }
                return;
            }
            let msg = answer
                .outcome()
                .err()
                .unwrap_or_else(|| "Could not copy back to source file".to_owned());
            finish_action(
                state,
                &sid,
                load,
                Some(DocActionNotice {
                    is_error: true,
                    message: msg,
                    diff: None,
                    confirm_full_export: false,
                }),
            );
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
                        Some(DocActionNotice {
                            is_error: true,
                            message: res
                                .error
                                .unwrap_or_else(|| "Could not export Markdown".to_owned()),
                            diff: None,
                            confirm_full_export: false,
                        }),
                    );
                }
                None => {
                    finish_action(
                        state,
                        &sid,
                        load,
                        Some(DocActionNotice {
                            is_error: true,
                            message: "Could not export Markdown".to_owned(),
                            diff: None,
                            confirm_full_export: false,
                        }),
                    );
                }
            },
            Err(msg) => {
                finish_action(
                    state,
                    &sid,
                    load,
                    Some(DocActionNotice {
                        is_error: true,
                        message: msg,
                        diff: None,
                        confirm_full_export: false,
                    }),
                );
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
                root: None,
                path: Some(nb_path.to_owned()),
            },
            tx,
        );
    }
}
