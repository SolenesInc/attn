//! The boards of the Board in the Notebook, where a person finds, opens, renames and deletes them.

use attn_client::{Desktop, Facts};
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
use crate::launcher::board::{self, WORDS};
use crate::launcher::other::Kept;
use crate::sidebar::rename;

pub(crate) struct Deleting {
    id: String,
    name: String,
    profile: String,
}

pub(super) fn are_shown(facts: &Facts, surface: &Surface) -> bool {
    surface.on_notebook() && board::is_offered(facts)
}

/// The boards that the Notebook tiles of `desktop` show, so that drawing on one paints no list again.
pub(crate) fn reads(state: &State, desktop: Option<&Desktop>) -> Option<Vec<Kept>> {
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
        .then(|| board::found(&state.facts, ""))
}

pub(super) fn group(id: &SurfaceId, surface: &Surface, facts: &Facts, t: &Tokens) -> Block {
    let boards = board::found(facts, "");
    let count = boards.len();
    let making = id.clone();
    let new = ListRow::new(key(id, "board.new"), WORDS.new)
        .lead(icon(&icons::PLUS, IconSize::Small, t.text_secondary))
        .quiet_title(WORDS.new)
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            show(state, &making, "new:".to_owned(), tx)
        });
    let rows = std::iter::once(new).chain(boards.into_iter().map(|board| row(id, board, t)));
    let list = List::new(key(id, "boards.list"), WORDS.title)
        .led()
        .roving()
        .rows(rows.collect::<Vec<_>>());
    let open = !surface.folds.boards_closed;
    pane_part(id, Part::Boards, open, count, list, t)
}

fn row(id: &SurfaceId, board: Kept, t: &Tokens) -> El {
    let Kept {
        id: which, name, ..
    } = board;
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
        .lead(icon(WORDS.mark, IconSize::Small, t.text_secondary))
        .quiet_title(name)
        .hover_controls([rename, delete])
        .build(t)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            show(state, &id, format!("open:{which}"), tx)
        })
}

/// Shows the Board beside the agents, whose screen makes or opens the board that `action` names.
pub(super) fn show(state: &mut State, from: &SurfaceId, action: String, tx: &mut Tx) {
    let open = move |state: &mut State, tx: &mut Tx| board::show_tile(state, &action, tx);
    match from {
        SurfaceId::Fullscreen => super::close_fullscreen_then(state, open, tx),
        SurfaceId::Tile(_) if state.window.tile.is_some() => {
            crate::desktop::to_main(state, Box::new(open));
        }
        SurfaceId::Tile(_) => open(state, tx),
    }
}

fn ask_delete(state: &mut State, id: &str, under: String) {
    let Some(name) = board::name(&state.facts, id) else {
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
            || !board::is_offered(&state.facts)
            || board::name(&state.facts, &d.id).is_none()
    };
    if (state.window.ephemeral.deleting_board.as_ref()).is_some_and(is_gone) {
        state.window.ephemeral.deleting_board = None;
        state.window.leave_overlay(Overlay::DeleteBoard);
    }
}

fn change(profile: &str, path: Vec<String>, request_id: String) -> ChangeModuleDataMessage {
    ChangeModuleDataMessage {
        module: board::MODULE.into(),
        path,
        profile_id: profile.to_owned(),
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
    let belongings = board::belongings(&state.facts, &id);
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
    let pages = match board::pages(&state.facts, id).len() {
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
