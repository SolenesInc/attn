//! The boards of the Board in the Notebook, where a person finds, opens, renames and deletes them.

use std::cmp::Reverse;
use std::sync::Arc;

use attn_client::{Desktop, Facts, ModuleData};
use attn_protocol::ChangeModuleDataMessage;
use attn_ui::Tokens;
use attn_ui::blocks::{Actions, Block, Dialog, List};
use attn_ui::icon as icons;
use attn_ui::system::{Button, IconSize, ListRow, Look, icon, icon_button};
use rune::{El, Tx};

use super::model::{Surface, SurfaceId};
use super::view::{Part, key, pane_part};
use crate::State;
use crate::focus::{FocusReturn, Overlay};
use crate::module::offered;
use crate::sidebar::rename;

/// The built-in module whose boards these are, with its commands that open a board and make one.
pub(crate) const MODULE: &str = "draw";
const OPEN: &str = "open";
const NEW: &str = "new";

pub(super) const TITLE: &str = "Boards";
const NEW_BOARD: &str = "New board";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Board {
    pub(super) id: String,
    pub(super) name: String,
}

pub(crate) struct Deleting {
    id: String,
    name: String,
    profile: String,
}

/// Whether this profile runs the Board, so that its boards show.
pub(crate) fn is_offered(facts: &Facts) -> bool {
    offered::offer(facts, MODULE, OPEN).is_some()
}

fn at<'a>(data: &'a ModuleData, path: &[&str]) -> Option<&'a ModuleData> {
    path.iter().try_fold(data, |data, part| match data {
        ModuleData::Map(fields) => fields.get(*part).map(Arc::as_ref),
        ModuleData::Value(_) => None,
    })
}

fn text(data: &ModuleData, path: &[&str]) -> Option<String> {
    match at(data, path)? {
        ModuleData::Value(value) => value.as_str().map(str::to_owned),
        ModuleData::Map(_) => None,
    }
}

/// The boards of this profile, the one opened last first.
fn kept(facts: &Facts) -> Vec<Board> {
    let Some(data) = data(facts) else {
        return Vec::new();
    };
    let Some(ModuleData::Map(boards)) = at(data, &["boards"]) else {
        return Vec::new();
    };
    let latest = text(data, &["last", "board"]);
    let mut kept: Vec<(bool, String, Board)> = (boards.iter())
        .map(|(id, board)| {
            let used = text(data, &["last", "opened", id])
                .or_else(|| text(board, &["made"]))
                .unwrap_or_default();
            let named = Board {
                id: id.clone(),
                name: text(board, &["name"]).unwrap_or_else(|| id.clone()),
            };
            (latest.as_ref() == Some(id), used, named)
        })
        .collect();
    kept.sort_by_cached_key(|(is_latest, used, _)| Reverse((*is_latest, used.clone())));
    kept.into_iter().map(|(.., board)| board).collect()
}

fn data(facts: &Facts) -> Option<&ModuleData> {
    facts.module_data.get(MODULE).map(Arc::as_ref)
}

/// What the board `id` is called, while there is such a board.
pub(crate) fn name(facts: &Facts, id: &str) -> Option<String> {
    let board = at(data(facts)?, &["boards", id])?;
    Some(text(board, &["name"]).unwrap_or_else(|| id.to_owned()))
}

/// The pages of the board `id`. The first has the board's own id.
fn pages(facts: &Facts, id: &str) -> Vec<String> {
    let added = match data(facts).and_then(|data| at(data, &["pages", id])) {
        Some(ModuleData::Map(pages)) => pages.keys().filter(|page| *page != id).cloned().collect(),
        _ => Vec::new(),
    };
    std::iter::once(id.to_owned()).chain(added).collect()
}

/// Where the Board keeps what belongs to the board `id`, besides the board itself.
fn belongings(facts: &Facts, id: &str) -> Vec<Vec<String>> {
    let last = data(facts).and_then(|data| text(data, &["last", "board"]));
    let mut kept: Vec<Vec<String>> = (pages(facts, id).into_iter())
        .map(|page| vec!["items".to_owned(), page])
        .collect();
    kept.push(vec!["pages".to_owned(), id.to_owned()]);
    for name in ["opened", "pages"] {
        kept.push(vec!["last".to_owned(), name.to_owned(), id.to_owned()]);
    }
    if last.as_deref() == Some(id) {
        kept.push(vec!["last".to_owned(), "board".to_owned()]);
    }
    kept
}

/// The boards that `name` finds, the best match first, or all of them when it is empty.
pub(super) fn found(facts: &Facts, name: &str) -> Vec<Board> {
    let kept = kept(facts);
    if name.is_empty() {
        return kept;
    }
    let mut scored: Vec<(f64, Board)> = (kept.into_iter())
        .map(|board| (crate::opener::rank::score(&board.name, name), board))
        .filter(|(score, _)| *score > 0.0)
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    scored.into_iter().map(|(_, board)| board).collect()
}

pub(super) fn are_shown(facts: &Facts, surface: &Surface) -> bool {
    surface.on_notebook() && is_offered(facts)
}

/// The boards that the Notebook tiles of `desktop` show, so that drawing on one paints no list again.
pub(crate) fn reads(state: &State, desktop: Option<&Desktop>) -> Option<Vec<Board>> {
    let is_listing = |tile: &str| {
        let finding = (state.notebook.finder.as_ref())
            .is_some_and(|f| f.surface == SurfaceId::Tile(tile.to_owned()));
        (state.notebook.tiles.get(tile)).is_some_and(|surface| {
            (finding || surface.folds.tree == Some(true)) && are_shown(&state.facts, surface)
        })
    };
    desktop?
        .leaves()
        .iter()
        .any(|leaf| is_listing(&leaf.id))
        .then(|| found(&state.facts, ""))
}

pub(super) fn group(id: &SurfaceId, surface: &Surface, facts: &Facts, t: &Tokens) -> Block {
    let boards = found(facts, "");
    let count = boards.len();
    let making = id.clone();
    let new = ListRow::new(key(id, "board.new"), NEW_BOARD)
        .lead(icon(&icons::PLUS, IconSize::Small, t.text_secondary))
        .quiet_title(NEW_BOARD)
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| show(state, &making, NEW, None, tx));
    let rows = std::iter::once(new).chain(boards.into_iter().map(|board| row(id, board, t)));
    let list = List::new(key(id, "boards.list"), TITLE)
        .led()
        .roving()
        .rows(rows.collect::<Vec<_>>());
    let open = !surface.folds.boards_closed;
    pane_part(id, Part::Boards, open, count, list, t)
}

fn row(id: &SurfaceId, board: Board, t: &Tokens) -> El {
    let Board { id: which, name } = board;
    let row_key = format!("{}.{which}", key(id, "board"));
    let control = |part: &str, label: String, glyph| {
        icon_button(format!("{row_key}.{part}"), label, glyph, IconSize::Small)
    };
    let (renamed, under) = (which.clone(), row_key.clone());
    let rename = control("rename", format!("Rename {name}"), &icons::PENCIL).on_press(
        move |state: &mut State, tx: &mut Tx| {
            rename::board(state, &renamed, rename::Opener::Control(under.clone()), tx);
        },
    );
    let (deleted, under) = (which.clone(), row_key.clone());
    let delete = control("delete", format!("Delete {name}"), &icons::TRASH)
        .on_press(move |state: &mut State| ask_delete(state, &deleted, under.clone()));
    let id = id.clone();
    ListRow::new(row_key, name.clone())
        .role("link")
        .quiet_title(name)
        .hover_controls([rename, delete])
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| open(state, &id, which.clone(), tx))
}

/// Opens the board `id` beside the agents.
pub(super) fn open(state: &mut State, from: &SurfaceId, id: String, tx: &mut Tx) {
    show(state, from, OPEN, Some(id), tx);
}

/// Runs one of the Board's commands beside the agents, with `answer` to what it asks.
fn show(
    state: &mut State,
    from: &SurfaceId,
    command: &'static str,
    answer: Option<String>,
    tx: &mut Tx,
) {
    let open = move |state: &mut State, tx: &mut Tx| {
        if let Some(offer) = offered::offer(&state.facts, MODULE, command) {
            offered::carry_out(state, offer, answer, tx);
        }
    };
    match from {
        SurfaceId::Fullscreen => super::close_fullscreen_then(state, open, tx),
        SurfaceId::Tile(_) if state.window.tile.is_some() => {
            crate::desktop::to_main(state, Box::new(open));
        }
        SurfaceId::Tile(_) => open(state, tx),
    }
}

fn ask_delete(state: &mut State, id: &str, under: String) {
    let Some(name) = name(&state.facts, id) else {
        return;
    };
    state.window.ephemeral.deleting_board = Some(Deleting {
        id: id.to_owned(),
        name,
        profile: state.facts.profiles.selected.clone(),
    });
    let back = FocusReturn::Control {
        key: under,
        ring: true,
    };
    state.window.push_overlay(Overlay::DeleteBoard, back);
}

fn cancel(state: &mut State, tx: &mut Tx) {
    state.window.ephemeral.deleting_board = None;
    state.window.pop_overlay(Overlay::DeleteBoard, tx);
}

pub(crate) fn follow(state: &mut State) {
    let is_gone = |d: &Deleting| {
        d.profile != state.facts.profiles.selected
            || !is_offered(&state.facts)
            || name(&state.facts, &d.id).is_none()
    };
    if (state.window.ephemeral.deleting_board.as_ref()).is_some_and(is_gone) {
        state.window.ephemeral.deleting_board = None;
        state.window.leave_overlay(Overlay::DeleteBoard);
    }
}

fn change(profile: &str, path: Vec<String>, request_id: String) -> ChangeModuleDataMessage {
    ChangeModuleDataMessage {
        module: MODULE.into(),
        path,
        profile_id: attn_protocol::ProfileRef::new(profile),
        request_id: Some(request_id),
        ..ChangeModuleDataMessage::new()
    }
}

/// Removes the board itself first, so that every list and screen loses it at once, and then all that belonged to it.
fn confirm(state: &mut State, tx: &mut Tx) {
    let Some(Deleting { id, name, profile }) = state.window.ephemeral.deleting_board.take() else {
        return;
    };
    state.window.pop_overlay(Overlay::DeleteBoard, tx);
    let belongings = belongings(&state.facts, &id);
    let path = vec!["boards".to_owned(), id];
    let of = profile.clone();
    state.ask(
        move |request_id| change(&of, path, request_id),
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => remove_all(state, &profile, name, belongings, tx),
            Err(why) => {
                (state.window).notify(format!("“{name}” was not deleted: {why}"), tx);
            }
        },
        tx,
    );
}

fn remove_all(
    state: &mut State,
    profile: &str,
    name: String,
    belongings: Vec<Vec<String>>,
    tx: &mut Tx,
) {
    for path in belongings {
        let name = name.clone();
        state.ask(
            |request_id| change(profile, path, request_id),
            move |state, answer, tx| {
                if let Err(why) = answer.outcome() {
                    let said = format!("“{name}” is deleted, but some of its data stayed: {why}");
                    state.window.notify(said, tx);
                }
            },
            tx,
        );
    }
}

pub(crate) fn delete_confirmation(state: &State, t: &Tokens) -> Vec<El> {
    let Some(Deleting { id, name, .. }) = &state.window.ephemeral.deleting_board else {
        return Vec::new();
    };
    let pages = match pages(&state.facts, id).len() {
        1 => "its page and everything on it".to_owned(),
        n => format!("its {n} pages and everything on them"),
    };
    let mut layer = Vec::new();
    Dialog::new("delete_board", format!("Delete “{name}”?"))
        .lead(format!("Deletes {pages}. This cannot be undone."))
        .on_close_tx(cancel)
        .actions(
            Actions::new("delete_board.actions")
                .then_end()
                .push(
                    El::from(
                        Button::new("Cancel")
                            .on_press(cancel)
                            .build(t)
                            .key("delete_board.cancel"),
                    )
                    .autofocus(),
                )
                .push(
                    Button::new("Delete board")
                        .look(Look::Danger)
                        .on_press(confirm)
                        .build(t)
                        .key("delete_board.confirm"),
                ),
        )
        .build(t, &mut layer);
    layer
}
