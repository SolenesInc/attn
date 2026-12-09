//! Explicit per-document collaboration mode: header presence toggle, invite popover, daemon
//! `doc_collab_*` / `doc_thread_act` wiring, and the steady right margin rail holding both
//! suggestions and two-way anchored threads. Treats Notebook, local folder, and outpost files
//! identically through `(path, host)` resolved by `doc_wire_target`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use attn_protocol::{
    DocCollabGetMessage, DocCollabSetMessage, DocThreadActMessage, DocThreadActResultMessage,
};
use attn_ui::Tokens;
use attn_ui::blocks::{Card, Inline, Standing};
use attn_ui::system::{
    Button, FieldState, Look, Radius, Size, Type, area_box, collab_menu_frame, collab_quote_bar,
    collab_rail_frame, collab_rail_list, collab_rail_section, collab_stack, raised, words,
};
use rune::{Align, El, Key, Side, TextEdit, Tx, col, row};
use rune_kit::{ScrollBar, TextArea};
use serde::Deserialize;

use super::editor::{Editor, Pos, margin};
use super::live::{AuthorKind, Collab, Suggestion, Thread};
use super::model::{Draft, Surface, SurfaceId};
use super::{live_docs, view};
use crate::State;
use crate::requests::Answer;

/// Fixed width reserved by the steady right margin rail while Collab is open on wide surfaces.
pub(crate) const RAIL_W: f32 = 300.0;
/// Minimum surface width at which the Collab rail opens persistently beside the document card
/// without squeezing prose past a readable column (leaves >= 560 pt for text beside `RAIL_W`).
pub(crate) const WIDE_MIN_W: f32 = 860.0;
const MENU_W: f32 = 280.0;
const POLICIES: [(&str, &str); 3] = [
    ("suggest_on_yours", "Suggest on yours"),
    ("suggest_all", "Suggest all"),
    ("apply_all", "Apply all"),
];

/// Draft state restored when queuing a new Collab thread fails before the daemon sequences it.
pub(crate) enum OpenRestore {
    None,
    Overall(String),
    Comment(Box<super::agent::Comment>),
}

/// Per-surface transient Collab popover and reply-draft editor state.
#[derive(Default)]
pub(crate) struct CollabUi {
    /// Owning `(profile_id, desktop_id)` for tile surfaces so deterministic tile IDs never leak
    /// transient popover selections or drafts across profiles or sibling desktops.
    pub(crate) owner: Option<(String, String)>,
    menu_open: bool,
    selected: BTreeSet<String>,
    policy: String,
    replies: BTreeMap<String, TextEdit>,
    show_resolved: bool,
    rail_open_narrow: bool,
    overall_open: bool,
    overall: TextEdit,
    busy: bool,
    publishing: bool,
    error: Option<String>,
}

#[derive(Deserialize)]
struct CollabWire {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    path: String,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    collab: Option<Collab>,
    #[serde(default)]
    hash: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct CollabChangedWire {
    path: String,
    #[serde(default)]
    host: Option<String>,
    collab: Collab,
    #[serde(default)]
    hash: Option<String>,
}

fn normalized_host(host: Option<&str>) -> Option<&str> {
    host.filter(|h| !h.is_empty())
}

fn policy_label(wire: &str) -> &'static str {
    POLICIES
        .iter()
        .find(|(id, _)| *id == wire)
        .map_or("Suggest on yours", |(_, label)| *label)
}

fn default_policy(state: &State) -> String {
    let configured = state
        .facts
        .settings
        .get("notebook.agent_edits")
        .map(|s| s.trim())
        .unwrap_or("");
    if POLICIES.iter().any(|(id, _)| *id == configured) {
        configured.to_owned()
    } else {
        "suggest_on_yours".to_owned()
    }
}

pub(crate) fn active_collab(surface: &Surface) -> Option<&Collab> {
    let Draft::Note(editor) = &surface.open()?.draft else {
        return None;
    };
    editor.margin.collab.as_ref().filter(|c| c.active)
}

pub(crate) fn is_active_on(state: &State, id: &SurfaceId) -> bool {
    state.notebook.surface(id).and_then(active_collab).is_some()
}

pub(crate) fn is_wide(surface: &Surface) -> bool {
    surface.gutter_w.is_none_or(|w| w >= WIDE_MIN_W)
}

pub(crate) fn rail_shown(surface: &Surface, ui: Option<&CollabUi>) -> bool {
    active_collab(surface).is_some() && (is_wide(surface) || ui.is_some_and(|u| u.rail_open_narrow))
}

pub(crate) fn forget(state: &mut State, id: &SurfaceId) {
    state.notebook.collab.remove(id);
}

pub(crate) fn hide_popovers(state: &mut State, id: &SurfaceId, owner: Option<(String, String)>) {
    if let Some(ui) = state.notebook.collab.get_mut(id) {
        ui.menu_open = false;
        if owner.is_some() {
            ui.owner = owner;
        }
    }
}

pub(crate) fn on_detached(state: &mut State, id: &SurfaceId) {
    if let Some(ui) = state.notebook.collab.get_mut(id) {
        ui.rail_open_narrow = false;
        ui.overall_open = false;
        ui.overall.clear();
        ui.overall.focused = false;
        ui.replies.clear();
        ui.publishing = false;
    }
}

pub(crate) fn active_summary(surface: &Surface) -> Option<String> {
    active_collab(surface).map(collaborator_summary)
}

fn live_session_ids(state: &State) -> BTreeSet<String> {
    state
        .facts
        .sessions
        .iter()
        .filter(|s| super::agent::of_selected_profile(&state.facts, s))
        .map(|s| s.id.clone())
        .collect()
}

/// Checks whether `id`'s open markdown document already has an active Collab session and joins
/// its live document if so.
pub(crate) fn probe(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let Some(surface) = state.notebook.surface(id) else {
        return;
    };
    if surface.open().and_then(|o| o.live).is_some() {
        return;
    }
    let load = surface.load;
    let Some((path, host)) = super::doc_wire_target(state, id) else {
        return;
    };
    let (id, ask_path, ask_host) = (id.clone(), path.clone(), host.clone());
    state.ask(
        move |request_id| DocCollabGetMessage {
            request_id,
            path: ask_path,
            host: ask_host,
            ..DocCollabGetMessage::new()
        },
        move |state, answer, tx| {
            let Ok(reply) = reply_of(answer) else {
                return;
            };
            let Ok(parsed) = serde_json::from_value::<CollabWire>(reply.body) else {
                return;
            };
            let Some(collab) = parsed.collab.filter(|_| parsed.ok) else {
                return;
            };
            if collab.active {
                let target_path = if parsed.path.is_empty() {
                    path
                } else {
                    parsed.path
                };
                let target_host = parsed.host.filter(|h| !h.is_empty()).or(host);
                live_docs::attach(state, &id, target_path, target_host, collab, load, tx);
            }
        },
        tx,
    );
}

/// Applies a daemon `doc_collab_changed` broadcast to every matching open editor surface.
pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply, tx: &mut Tx) -> bool {
    if reply.request_id != attn_client::LIVE_DOC_ID || reply.event != "doc_collab_changed" {
        return false;
    }
    let Ok(msg) = serde_json::from_value::<CollabChangedWire>(reply.body.clone()) else {
        return false;
    };
    let msg_host = normalized_host(msg.host.as_deref()).map(str::to_owned);
    let ids: Vec<SurfaceId> = state.notebook.surfaces().map(|(id, _)| id).collect();
    for id in ids {
        let Some((target_path, target_host)) = super::doc_wire_target(state, &id) else {
            continue;
        };
        if normalized_host(target_host.as_deref()) != msg_host.as_deref() {
            continue;
        }
        let matches_path = target_path == msg.path
            || state
                .notebook
                .surface(&id)
                .and_then(Surface::open)
                .is_some_and(|o| o.path == msg.path);
        if !matches_path {
            continue;
        }
        let Some(surface) = state.notebook.surface(&id) else {
            continue;
        };
        let load = surface.load;
        let is_live = surface.open().and_then(|o| o.live).is_some();
        if msg.collab.active {
            if !is_live {
                live_docs::attach(
                    state,
                    &id,
                    msg.path.clone(),
                    msg_host.clone(),
                    msg.collab.clone(),
                    load,
                    tx,
                );
            }
        } else {
            live_docs::detach(state, &id, msg.hash.clone(), tx);
        }
    }
    true
}

fn collaborator_summary(collab: &Collab) -> String {
    let mut names = collab
        .collaborators
        .iter()
        .map(margin::author_label)
        .filter(|n| !n.is_empty());
    let Some(first) = names.next() else {
        return "Collab".to_owned();
    };
    let rest = names.count();
    if rest == 0 {
        first
    } else {
        format!("{first} +{rest}")
    }
}

/// Compact header control (`+ Collab` in Solo mode, active collaborator pill in Collab mode,
/// plus a narrow-width rail toggle when the rail does not stay pinned open).
pub(crate) fn button(notebook: &super::Notebook, id: &SurfaceId, t: &Tokens) -> El {
    let surface = notebook.surface(id);
    let active = surface.and_then(active_collab);
    let ui = notebook.collab.get(id);
    let (label, look) = match active {
        Some(collab) => (
            format!("Collab: {}", collaborator_summary(collab)),
            Look::Plain,
        ),
        None => ("+ Collab".to_owned(), Look::Quiet),
    };
    let toggle_id = id.clone();
    let was_open = ui.is_some_and(|u| u.menu_open);
    let main = El::from(
        Button::new(label)
            .size(Size::Compact)
            .look(look)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                toggle_menu(state, &toggle_id, was_open, tx)
            })
            .build(t)
            .key(view::key(id, "collab.button")),
    );
    let narrow_toggle = surface
        .filter(|s| active.is_some() && !is_wide(s))
        .map(|s| {
            let open_now = ui.is_some_and(|u| u.rail_open_narrow);
            let count = match &s.open().map(|o| &o.draft) {
                Some(Draft::Note(e)) => {
                    e.margin.suggestions.len()
                        + e.margin.threads.iter().filter(|th| !th.resolved).count()
                }
                _ => 0,
            };
            let title = if count > 0 {
                format!("Rail ({count})")
            } else if open_now {
                "Hide rail".to_owned()
            } else {
                "Rail".to_owned()
            };
            let rail_id = id.clone();
            El::from(
                Button::new(title)
                    .size(Size::Compact)
                    .look(Look::Quiet)
                    .on_press_tx(move |state: &mut State, _: &mut Tx| {
                        let entry = state.notebook.collab.entry(rail_id.clone()).or_default();
                        entry.rail_open_narrow = !entry.rail_open_narrow;
                        state.notebook.revision += 1;
                    })
                    .build(t)
                    .key(view::key(id, "collab.rail-toggle")),
            )
        });
    Inline::joined().child(main).children(narrow_toggle)
}

/// Header control wrapper for pinned markdown tiles inside `desktop/view.rs`.
pub(crate) fn button_for_tile(notebook: &super::Notebook, tile: &str, t: &Tokens) -> Option<El> {
    let id = SurfaceId::Tile(tile.to_owned());
    let surface = notebook.surface(&id)?;
    matches!(surface.open()?.draft, Draft::Note(_)).then(|| button(notebook, &id, t))
}

fn toggle_menu(state: &mut State, id: &SurfaceId, was_open: bool, tx: &mut Tx) {
    let opening = !was_open;
    for other in state.notebook.collab.values_mut() {
        other.menu_open = false;
    }
    if opening {
        let active = state.notebook.surface(id).and_then(active_collab).cloned();
        let fallback_policy = default_policy(state);
        let bound_id = super::agent::of(state, id).map(|s| s.id.clone());
        let live_ids = live_session_ids(state);
        let ui = state.notebook.collab.entry(id.clone()).or_default();
        ui.menu_open = true;
        ui.error = None;
        if let Some(collab) = active {
            ui.selected = collab
                .collaborators
                .into_iter()
                .filter(|a| !a.session_id.is_empty() && live_ids.contains(&a.session_id))
                .map(|a| a.session_id)
                .collect();
            ui.policy = if collab.policy.is_empty() {
                fallback_policy
            } else {
                collab.policy
            };
        } else {
            ui.selected.retain(|sid| live_ids.contains(sid));
            if ui.policy.is_empty() {
                ui.policy = fallback_policy;
            }
            if ui.selected.is_empty()
                && let Some(sid) = bound_id.filter(|sid| live_ids.contains(sid))
            {
                ui.selected.insert(sid);
            }
        }
        tx.focus_when_shown(view::key(id, "collab.menu"), false);
    }
    state.notebook.revision += 1;
}

/// Anchored Collab setup popovers for whichever notebook surfaces currently have theirs open.
pub(crate) fn menus(state: &State, t: &Tokens) -> Vec<El> {
    if !state.notebook.collab.values().any(|ui| ui.menu_open) {
        return Vec::new();
    }
    let sessions: Vec<(String, String)> = state
        .facts
        .sessions
        .iter()
        .filter(|s| super::agent::of_selected_profile(&state.facts, s))
        .map(|s| {
            (
                s.id.clone(),
                crate::sidebar::model::display_name(s, &state.facts.harnesses),
            )
        })
        .collect();
    let mut layers = Vec::new();
    for (id, ui) in &state.notebook.collab {
        if !ui.menu_open {
            continue;
        }
        let Some(surface) = state.notebook.surface(id) else {
            continue;
        };
        let active = active_collab(surface).is_some();
        let mut session_rows = collab_stack(col(), false);
        if sessions.is_empty() {
            session_rows = session_rows.child(words(
                "No open sessions in this profile.",
                Type::Small,
                t.text_tertiary,
            ));
        } else {
            for (sid, name) in &sessions {
                let picked = ui.selected.contains(sid);
                let label = if picked {
                    format!("[x] {name}")
                } else {
                    format!("[ ] {name}")
                };
                let (pick_id, pick_sid) = (id.clone(), sid.clone());
                session_rows = session_rows.child(
                    El::from(
                        Button::new(label)
                            .size(Size::Compact)
                            .look(if picked { Look::Plain } else { Look::Quiet })
                            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                                let ui = state.notebook.collab.entry(pick_id.clone()).or_default();
                                if !ui.selected.remove(&pick_sid) {
                                    ui.selected.insert(pick_sid.clone());
                                }
                                ui.error = None;
                                state.notebook.revision += 1;
                            })
                            .build(t)
                            .key(view::key(id, &format!("collab.session.{sid}"))),
                    )
                    .w_full(),
                );
            }
        }
        let mut policy_rows = collab_stack(col(), false);
        for (policy_id, label) in POLICIES {
            let chosen = ui.policy == policy_id;
            let (surf_id, next_policy) = (id.clone(), policy_id.to_owned());
            policy_rows = policy_rows.child(
                El::from(
                    Button::new(if chosen {
                        format!("* {label}")
                    } else {
                        label.to_owned()
                    })
                    .size(Size::Compact)
                    .look(if chosen { Look::Plain } else { Look::Quiet })
                    .on_press_tx(move |state: &mut State, _: &mut Tx| {
                        let ui = state.notebook.collab.entry(surf_id.clone()).or_default();
                        ui.policy.clone_from(&next_policy);
                        state.notebook.revision += 1;
                    })
                    .build(t)
                    .key(view::key(id, &format!("collab.policy.{policy_id}"))),
                )
                .w_full(),
            );
        }
        let has_live_selected = sessions.iter().any(|(sid, _)| ui.selected.contains(sid));
        let start_id = id.clone();
        let primary = El::from(
            Button::new(if active { "Update" } else { "Start collab" })
                .size(Size::Compact)
                .look(Look::Primary)
                .disabled(ui.busy || !has_live_selected)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    apply_collab(state, &start_id, true, tx)
                })
                .build(t)
                .key(view::key(id, "collab.start")),
        );
        let end = active.then(|| {
            let end_id = id.clone();
            El::from(
                Button::new("End collab")
                    .size(Size::Compact)
                    .look(Look::Danger)
                    .disabled(ui.busy)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        apply_collab(state, &end_id, false, tx)
                    })
                    .build(t)
                    .key(view::key(id, "collab.end")),
            )
        });
        let body = collab_menu_frame(
            col()
                .child(words("Collaborators", Type::Name, t.text_primary))
                .child(session_rows)
                .child(words("Agent edits", Type::Name, t.text_primary))
                .child(policy_rows)
                .children(
                    ui.error
                        .as_ref()
                        .map(|err| words(err.clone(), Type::Small, t.error).wrap()),
                )
                .child(Inline::loose().child(primary).children(end)),
            MENU_W,
        );
        let close_outside = id.clone();
        let close_esc = id.clone();
        let anchor_key = view::key(id, "collab.button");
        let panel = raised(body, Radius::Card, t)
            .key(view::key(id, "collab.menu"))
            .focusable(true)
            .role("dialog")
            .label("Document collaboration")
            .anchored(anchor_key, Side::Bottom, Align::End, 6.0)
            .on_press_outside(move |state: &mut State, _: &mut Tx| {
                hide_popovers(state, &close_outside, None);
                state.notebook.revision += 1;
            })
            .on_key(move |state: &mut State, ev, _: &mut Tx| {
                if ev.key == Key::Escape {
                    hide_popovers(state, &close_esc, None);
                    state.notebook.revision += 1;
                    return true;
                }
                false
            });
        layers.push(panel);
    }
    layers
}

fn apply_collab(state: &mut State, id: &SurfaceId, active: bool, tx: &mut Tx) {
    let live_ids = live_session_ids(state);
    let (collaborators, policy) = {
        let ui = state.notebook.collab.entry(id.clone()).or_default();
        ui.selected.retain(|sid| live_ids.contains(sid));
        if active && ui.selected.is_empty() {
            ui.error = Some("Pick at least one open session.".to_owned());
            state.notebook.revision += 1;
            return;
        }
        ui.error = None;
        (
            ui.selected.iter().cloned().collect::<Vec<_>>(),
            ui.policy.clone(),
        )
    };
    state.notebook.revision += 1;
    if active {
        let wait_solo = state
            .notebook
            .surface(id)
            .and_then(Surface::open)
            .is_some_and(|o| o.live.is_none() && (o.dirty() || o.save.writing.is_some()));
        if wait_solo {
            let send_id = id.clone();
            super::io::leave_then(state, id, tx, move |state, tx| {
                send_collab_set(state, &send_id, active, collaborators, policy, tx);
            });
            return;
        }
    } else {
        live_docs::flush(state, id);
        if live_docs::active_ids(state, id).is_some() && !live_docs::is_settled_on(state, id) {
            let send_id = id.clone();
            super::io::leave_then(state, id, tx, move |state, tx| {
                send_collab_set(state, &send_id, active, collaborators, policy, tx);
            });
            return;
        }
    }
    send_collab_set(state, id, active, collaborators, policy, tx);
}

fn send_collab_set(
    state: &mut State,
    id: &SurfaceId,
    active: bool,
    collaborators: Vec<String>,
    policy: String,
    tx: &mut Tx,
) {
    let Some(load) = state.notebook.surface(id).map(|s| s.load) else {
        return;
    };
    let Some((path, host)) = super::doc_wire_target(state, id) else {
        if let Some(ui) = state.notebook.collab.get_mut(id) {
            ui.busy = false;
            ui.error = Some("Document path is not ready yet.".to_owned());
        }
        state.notebook.revision += 1;
        return;
    };
    let ui = state.notebook.collab.entry(id.clone()).or_default();
    if ui.busy {
        return;
    }
    ui.busy = true;
    state.notebook.revision += 1;
    let (id, req_path, req_host) = (id.clone(), path.clone(), host.clone());
    let collaborators_wire = active.then_some(collaborators);
    let policy_wire = (active && !policy.is_empty()).then_some(policy);
    state.ask(
        move |request_id| DocCollabSetMessage {
            request_id,
            path: req_path,
            host: req_host,
            active,
            collaborators: collaborators_wire,
            policy: policy_wire,
            ..DocCollabSetMessage::new()
        },
        move |state, answer, tx| {
            let parsed = parse_collab(answer);
            let still_current = state.notebook.surface(&id).is_some_and(|s| s.load == load);
            if let Some(ui) = state.notebook.collab.get_mut(&id) {
                ui.busy = false;
            }
            if !still_current {
                return;
            }
            match parsed {
                Ok((wire_path, wire_host, collab, hash)) => {
                    if let Some(ui) = state.notebook.collab.get_mut(&id) {
                        ui.menu_open = false;
                        ui.error = None;
                    }
                    if collab.active {
                        if state
                            .notebook
                            .surface(&id)
                            .and_then(Surface::open)
                            .and_then(|o| o.live)
                            .is_none()
                        {
                            live_docs::attach(
                                state,
                                &id,
                                if wire_path.is_empty() {
                                    path
                                } else {
                                    wire_path
                                },
                                wire_host.or(host),
                                collab,
                                load,
                                tx,
                            );
                        }
                    } else {
                        live_docs::detach(state, &id, hash, tx);
                    }
                }
                Err(err) => {
                    if let Some(ui) = state.notebook.collab.get_mut(&id) {
                        ui.error = Some(err.clone());
                    }
                    state.window.notify(err, tx);
                }
            }
            state.notebook.revision += 1;
        },
        tx,
    );
}

fn reply_of(answer: Answer) -> Result<attn_client::Reply, String> {
    match answer {
        Answer::Reply(reply) => Ok(reply),
        Answer::NotSent => Err("not connected to the daemon".to_owned()),
        Answer::Dropped => Err("the daemon did not answer".to_owned()),
    }
}

fn parse_collab(
    answer: Answer,
) -> Result<(String, Option<String>, Collab, Option<String>), String> {
    let reply = reply_of(answer)?;
    let parsed: CollabWire =
        serde_json::from_value(reply.body).map_err(|e| format!("Invalid collab reply: {e}"))?;
    if !parsed.ok {
        return Err(parsed
            .error
            .unwrap_or_else(|| "Could not update collaboration state".to_owned()));
    }
    Ok((
        parsed.path,
        parsed.host.filter(|h| !h.is_empty()),
        parsed.collab.unwrap_or_default(),
        parsed.hash.filter(|h| !h.is_empty()),
    ))
}

pub(super) fn finish_thread_answer(
    state: &mut State,
    answer: Answer,
    tx: &mut Tx,
) -> Result<(), (String, bool)> {
    let reply = reply_of(answer).map_err(|e| {
        state.window.notify(e.clone(), tx);
        (e, false)
    })?;
    let parsed = reply.parse::<DocThreadActResultMessage>().ok_or_else(|| {
        let e = "Invalid thread reply".to_owned();
        state.window.notify(e.clone(), tx);
        (e, false)
    })?;
    if !parsed.ok {
        let err = parsed
            .error
            .unwrap_or_else(|| "Could not update thread".to_owned());
        state.window.notify(err.clone(), tx);
        return Err((err, parsed.sequenced.unwrap_or(false)));
    }
    if let Some(warning) = parsed.error.filter(|w| !w.is_empty()) {
        state.window.notify(warning, tx);
    }
    Ok(())
}

pub(super) fn restore_open(
    state: &mut State,
    id: &SurfaceId,
    restore: OpenRestore,
    error: String,
    tx: &mut Tx,
) {
    match restore {
        OpenRestore::None => {}
        OpenRestore::Overall(text) => {
            if is_active_on(state, id) {
                let ui = state.notebook.collab.entry(id.clone()).or_default();
                if ui.overall.text.is_empty() {
                    ui.overall.text = text;
                }
                ui.overall_open = true;
                ui.overall.focused = true;
                state.notebook.revision += 1;
            }
        }
        OpenRestore::Comment(comment) => {
            super::agent::restore_comment(state, id, *comment);
        }
    }
    if !error.is_empty() {
        state.window.notify(error, tx);
    }
}

/// Opens a new draft anchored (or overall when `quote` is empty) comment thread in Collab mode.
pub(crate) fn open_thread(
    state: &mut State,
    id: &SurfaceId,
    range: Range<usize>,
    quote: String,
    text: String,
    restore: OpenRestore,
    tx: &mut Tx,
) {
    let text = text.trim().to_owned();
    if text.is_empty() {
        return;
    }
    live_docs::queue_thread(state, id, range, quote, text, restore, tx);
}

fn reply_thread(state: &mut State, id: &SurfaceId, thread_id: String, send_now: bool, tx: &mut Tx) {
    let text = state
        .notebook
        .collab
        .get(id)
        .and_then(|ui| ui.replies.get(&thread_id))
        .map(|edit| edit.text.trim().to_owned())
        .unwrap_or_default();
    if text.is_empty() {
        return;
    }
    let Some(load) = state.notebook.surface(id).map(|s| s.load) else {
        return;
    };
    let Some((doc, client)) = live_docs::active_ids(state, id) else {
        state
            .window
            .notify("Collab session is not connected.".to_owned(), tx);
        return;
    };
    if let Some(ui) = state.notebook.collab.get_mut(id) {
        ui.replies.remove(&thread_id);
    }
    let restore_id = id.clone();
    let restore_thread = thread_id.clone();
    let restore_text = text.clone();
    state.ask(
        move |request_id| DocThreadActMessage {
            request_id,
            doc,
            client,
            act: "reply".to_owned(),
            thread_id: Some(thread_id),
            text: Some(text),
            pending: Some(!send_now),
            send_now: Some(send_now),
            ..DocThreadActMessage::new()
        },
        move |state, answer, tx| {
            if let Err((_, sequenced)) = finish_thread_answer(state, answer, tx)
                && !sequenced
                && state
                    .notebook
                    .surface(&restore_id)
                    .is_some_and(|s| s.load == load)
                && is_active_on(state, &restore_id)
                && let Some(ui) = state.notebook.collab.get_mut(&restore_id)
            {
                let edit = ui.replies.entry(restore_thread).or_default();
                if edit.text.is_empty() {
                    edit.text = restore_text;
                }
                state.notebook.revision += 1;
            }
        },
        tx,
    );
    state.notebook.revision += 1;
}

fn resolve_thread(
    state: &mut State,
    id: &SurfaceId,
    thread_id: String,
    resolved: bool,
    tx: &mut Tx,
) {
    let Some((doc, client)) = live_docs::active_ids(state, id) else {
        return;
    };
    state.ask(
        move |request_id| DocThreadActMessage {
            request_id,
            doc,
            client,
            act: "resolve".to_owned(),
            thread_id: Some(thread_id),
            resolved: Some(resolved),
            ..DocThreadActMessage::new()
        },
        move |state, answer, tx| {
            let _ = finish_thread_answer(state, answer, tx);
        },
        tx,
    );
}

/// Flushes queued draft comments and thread replies to every invited collaborator in one batch.
pub(crate) fn publish_drafts(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    if state
        .notebook
        .collab
        .get(id)
        .is_some_and(|ui| ui.publishing)
    {
        return;
    }
    let Some((doc, client)) = live_docs::active_ids(state, id) else {
        return;
    };
    state
        .notebook
        .collab
        .entry(id.clone())
        .or_default()
        .publishing = true;
    state.notebook.revision += 1;
    let done_id = id.clone();
    state.ask(
        move |request_id| DocThreadActMessage {
            request_id,
            doc,
            client,
            act: "publish".to_owned(),
            ..DocThreadActMessage::new()
        },
        move |state, answer, tx| {
            if let Some(ui) = state.notebook.collab.get_mut(&done_id) {
                ui.publishing = false;
                state.notebook.revision += 1;
            }
            let _ = finish_thread_answer(state, answer, tx);
        },
        tx,
    );
}

enum RailItem<'a> {
    Suggestion(&'a Suggestion),
    Thread(&'a Thread),
}

impl RailItem<'_> {
    fn sort_key(&self) -> (usize, u8, &str) {
        match self {
            RailItem::Suggestion(s) => (s.start, 0, s.id.as_str()),
            RailItem::Thread(th) => (th.start, 1, th.id.as_str()),
        }
    }
}

fn reply_edit<'a>(state: &'a mut State, id: &SurfaceId, thread_id: &str) -> &'a mut TextEdit {
    let open_thread = state
        .notebook
        .surface(id)
        .filter(|s| active_collab(s).is_some())
        .and_then(Surface::open)
        .is_some_and(|o| match &o.draft {
            Draft::Note(editor) => editor
                .margin
                .threads
                .iter()
                .any(|t| t.id == thread_id && !t.resolved),
            Draft::Field(_) => false,
        });
    if !open_thread {
        state.notebook.closed_input.clear();
        return &mut state.notebook.closed_input;
    }
    state
        .notebook
        .collab
        .entry(id.clone())
        .or_default()
        .replies
        .entry(thread_id.to_owned())
        .or_default()
}

fn overall_edit<'a>(state: &'a mut State, id: &SurfaceId) -> &'a mut TextEdit {
    if !is_active_on(state, id)
        || state
            .notebook
            .collab
            .get(id)
            .is_none_or(|ui| !ui.overall_open)
    {
        state.notebook.closed_input.clear();
        return &mut state.notebook.closed_input;
    }
    &mut state.notebook.collab.entry(id.clone()).or_default().overall
}

fn jump_to_thread(state: &mut State, editor_key: &str, offset: usize, tx: &mut Tx) {
    let Some(editor) = super::editor_of_mut(state, editor_key) else {
        return;
    };
    let clamped = offset.min(editor.doc.text().len());
    let pos: Pos = editor.doc.pos(clamped);
    let line_id = editor.doc.id(pos.line);
    editor.move_to(pos, false);
    editor.refresh();
    tx.scroll_into_view(format!("{editor_key}.line.{line_id}"));
    state.notebook.revision += 1;
}

fn thread_card(
    id: &SurfaceId,
    editor_key: &str,
    th: &Thread,
    reply_state: &TextEdit,
    t: &Tokens,
) -> El {
    let is_agent = th
        .messages
        .first()
        .is_some_and(|m| m.author.kind == AuthorKind::Agent);
    let has_draft = th.messages.iter().any(|m| m.pending);
    let quote_label = if th.quote.is_empty() {
        "Overall note".to_owned()
    } else {
        super::agent::quoted(&th.quote)
    };
    let mut header = collab_quote_bar(
        collab_stack(col(), true).child(
            words(quote_label, Type::Small, t.text_secondary)
                .single_line()
                .truncate(),
        ),
        is_agent,
        t,
    );
    if !th.quote.is_empty() && !th.orphan {
        let jump_key = editor_key.to_owned();
        let jump_at = th.start;
        header = header.on_press_tx(move |state: &mut State, tx: &mut Tx| {
            jump_to_thread(state, &jump_key, jump_at, tx);
        });
    }
    let mut badges = Inline::joined();
    if th.kind == "question" {
        badges = badges.child(words("Question", Type::Small, t.accent));
    }
    if th.orphan {
        badges = badges.child(words("Unanchored", Type::Small, t.text_tertiary));
    }
    if has_draft {
        badges = badges.child(words("Draft", Type::Small, t.warning));
    }
    let mut messages = collab_stack(col(), false);
    for m in &th.messages {
        let who = if m.author.kind == AuthorKind::User {
            "You".to_owned()
        } else {
            margin::author_label(&m.author)
        };
        let mut byline = Inline::joined().child(words(who, Type::Name, t.text_primary));
        if m.pending {
            byline = byline.child(words("draft", Type::Small, t.warning));
        }
        messages = messages.child(
            collab_stack(col(), true)
                .child(byline)
                .child(words(m.text.clone(), Type::Small, t.text_secondary).wrap()),
        );
    }
    let card_key = view::key(id, &format!("collab.thread.{}", th.id));
    let mut card = Card::new(card_key.clone())
        .standing(if has_draft {
            Standing::Picked
        } else {
            Standing::Resting
        })
        .push(header)
        .push(badges)
        .push(messages);
    if th.resolved {
        let (reopen_id, reopen_tid) = (id.clone(), th.id.clone());
        card = card.push(El::from(
            Button::new("Reopen")
                .size(Size::Compact)
                .look(Look::Plain)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    resolve_thread(state, &reopen_id, reopen_tid.clone(), false, tx);
                })
                .build(t)
                .key(format!("{card_key}.reopen")),
        ));
    } else {
        let (edit_id, edit_tid) = (id.clone(), th.id.clone());
        let (enter_id, enter_tid) = (id.clone(), th.id.clone());
        let input = El::from(area_box(
            TextArea::new(reply_state)
                .key(format!("{card_key}.reply"))
                .label("Reply to thread")
                .placeholder("Reply (Enter queues draft)…")
                .auto_grow(1, 6)
                .on_edit(move |state: &mut State| reply_edit(state, &edit_id, &edit_tid))
                .on_change(|state: &mut State, _: &mut Tx| state.notebook.revision += 1)
                .on_key(move |state: &mut State, ev, tx: &mut Tx| {
                    let submit = !ev.mods.shift && !ev.mods.alt;
                    if ev.key == Key::Enter && submit {
                        reply_thread(state, &enter_id, enter_tid.clone(), false, tx);
                        return true;
                    }
                    false
                }),
            FieldState::Ready,
            t,
        ))
        .w_full()
        .min_w(0.0);
        let has_text = !reply_state.text.trim().is_empty();
        let (send_id, send_tid) = (id.clone(), th.id.clone());
        let (resolve_id, resolve_tid) = (id.clone(), th.id.clone());
        let actions = Inline::loose()
            .child(El::from(
                Button::new("Send")
                    .size(Size::Compact)
                    .look(Look::Plain)
                    .disabled(!has_text)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        reply_thread(state, &send_id, send_tid.clone(), true, tx);
                    })
                    .build(t)
                    .key(format!("{card_key}.send")),
            ))
            .child(El::from(
                Button::new("Resolve")
                    .size(Size::Compact)
                    .look(Look::Quiet)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        resolve_thread(state, &resolve_id, resolve_tid.clone(), true, tx);
                    })
                    .build(t)
                    .key(format!("{card_key}.resolve")),
            ));
        card = card.push(input).push(actions);
    }
    card.build(t).role("group")
}

/// Steady independently scrollable right margin rail shown beside the document card during Collab.
pub(crate) fn rail(
    id: &SurfaceId,
    surface: &Surface,
    editor: &Editor,
    ui: Option<&CollabUi>,
    now_ms: i64,
    t: &Tokens,
) -> Option<El> {
    if !rail_shown(surface, ui) {
        return None;
    }
    let collab = active_collab(surface)?;
    let editor_key = view::key(id, "editor");
    let overall_toggle_id = id.clone();
    let header = collab_rail_section(
        col()
            .child(
                row()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(words(
                        collaborator_summary(collab),
                        Type::Name,
                        t.text_primary,
                    ))
                    .child(El::from(
                        Button::new("+ Note")
                            .size(Size::Compact)
                            .look(Look::Quiet)
                            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                                let ui = state
                                    .notebook
                                    .collab
                                    .entry(overall_toggle_id.clone())
                                    .or_default();
                                ui.overall_open = !ui.overall_open;
                                ui.overall.focused = ui.overall_open;
                                if ui.overall_open {
                                    tx.focus_when_shown(
                                        view::key(&overall_toggle_id, "collab.overall-input"),
                                        false,
                                    );
                                }
                                state.notebook.revision += 1;
                            })
                            .build(t)
                            .key(view::key(id, "collab.overall-toggle")),
                    )),
            )
            .child(words(
                policy_label(&collab.policy),
                Type::Small,
                t.text_tertiary,
            )),
        true,
        t,
    );
    let empty_edit = TextEdit::default();
    let overall_box = ui.filter(|u| u.overall_open).map(|u| {
        let edit_id = id.clone();
        let save_id = id.clone();
        let btn_save_id = id.clone();
        let cancel_id = id.clone();
        let input = El::from(area_box(
            TextArea::new(&u.overall)
                .key(view::key(id, "collab.overall-input"))
                .label("Overall note")
                .placeholder("Add an overall note…")
                .auto_grow(2, 8)
                .on_edit(move |state: &mut State| overall_edit(state, &edit_id))
                .on_change(|state: &mut State, _: &mut Tx| state.notebook.revision += 1)
                .on_key(move |state: &mut State, ev, tx: &mut Tx| {
                    let submit = !ev.mods.shift && !ev.mods.alt;
                    if ev.key == Key::Enter && submit {
                        submit_overall(state, &save_id, tx);
                        return true;
                    }
                    if ev.key == Key::Escape {
                        if let Some(ui) = state.notebook.collab.get_mut(&save_id) {
                            ui.overall_open = false;
                            ui.overall.clear();
                            ui.overall.focused = false;
                        }
                        state.notebook.revision += 1;
                        return true;
                    }
                    false
                }),
            FieldState::Ready,
            t,
        ))
        .w_full()
        .min_w(0.0);
        collab_rail_section(
            col().child(input).child(
                Inline::loose()
                    .child(El::from(
                        Button::new("Queue")
                            .size(Size::Compact)
                            .look(Look::Primary)
                            .disabled(u.overall.text.trim().is_empty())
                            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                                submit_overall(state, &btn_save_id, tx);
                            })
                            .build(t)
                            .key(view::key(id, "collab.overall-save")),
                    ))
                    .child(El::from(
                        Button::new("Cancel")
                            .size(Size::Compact)
                            .look(Look::Quiet)
                            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                                if let Some(ui) = state.notebook.collab.get_mut(&cancel_id) {
                                    ui.overall_open = false;
                                    ui.overall.clear();
                                    ui.overall.focused = false;
                                }
                                state.notebook.revision += 1;
                            })
                            .build(t),
                    )),
            ),
            true,
            t,
        )
    });
    let mut open_items: Vec<RailItem<'_>> = editor
        .margin
        .suggestions
        .iter()
        .map(RailItem::Suggestion)
        .chain(
            editor
                .margin
                .threads
                .iter()
                .filter(|th| !th.resolved)
                .map(RailItem::Thread),
        )
        .collect();
    open_items.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    let resolved: Vec<&Thread> = editor
        .margin
        .threads
        .iter()
        .filter(|th| th.resolved)
        .collect();
    let review_card = margin::review_card(editor, &editor_key, now_ms, t);
    let mut list = collab_rail_list(col()).children(review_card);
    if open_items.is_empty() {
        list = list.child(words(
            "No suggestions or threads yet.",
            Type::Small,
            t.text_tertiary,
        ));
    } else {
        for item in open_items {
            let el = match item {
                RailItem::Suggestion(s) => margin::suggestion_card(editor, &editor_key, s, t),
                RailItem::Thread(th) => {
                    let reply_state = ui
                        .and_then(|u| u.replies.get(&th.id))
                        .unwrap_or(&empty_edit);
                    thread_card(id, &editor_key, th, reply_state, t)
                }
            };
            list = list.child(el);
        }
    }
    if !resolved.is_empty() {
        let expanded = ui.is_some_and(|u| u.show_resolved);
        let toggle_id = id.clone();
        list = list.child(El::from(
            Button::new(format!("Resolved ({})", resolved.len()))
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press_tx(move |state: &mut State, _: &mut Tx| {
                    let ui = state.notebook.collab.entry(toggle_id.clone()).or_default();
                    ui.show_resolved = !ui.show_resolved;
                    state.notebook.revision += 1;
                })
                .build(t)
                .key(view::key(id, "collab.resolved-toggle")),
        ));
        if expanded {
            for th in resolved {
                list = list.child(thread_card(id, &editor_key, th, &empty_edit, t));
            }
        }
    }
    let body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(list)
        .scroll_bar_styled(attn_ui::document_scroll_bar(t));
    let pending = editor.margin.pending_draft_count();
    let publishing = ui.is_some_and(|u| u.publishing);
    let footer = (pending > 0).then(|| {
        let send_id = id.clone();
        collab_rail_section(
            row().w_full().justify_end().child(El::from(
                Button::new(format!("Send {pending}"))
                    .size(Size::Compact)
                    .look(Look::Primary)
                    .disabled(publishing)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        publish_drafts(state, &send_id, tx);
                    })
                    .build(t)
                    .key(view::key(id, "collab.send")),
            )),
            false,
            t,
        )
    });
    Some(
        collab_rail_frame(
            col()
                .child(header)
                .children(overall_box)
                .child(body)
                .children(footer),
            RAIL_W,
            t,
        )
        .key(view::key(id, "collab.rail"))
        .role("complementary")
        .label("Collaboration rail"),
    )
}

fn submit_overall(state: &mut State, id: &SurfaceId, tx: &mut Tx) {
    let text = {
        let Some(ui) = state.notebook.collab.get_mut(id) else {
            return;
        };
        let text = ui.overall.text.trim().to_owned();
        if text.is_empty() {
            return;
        }
        ui.overall.clear();
        ui.overall.focused = false;
        ui.overall_open = false;
        text
    };
    let restore = OpenRestore::Overall(text.clone());
    open_thread(state, id, 0..0, String::new(), text, restore, tx);
    state.notebook.revision += 1;
}
