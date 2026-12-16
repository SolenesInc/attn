//! Arrange mode: one chord hands the keys to the active tile's place on the desktop. The active
//! tile shows a dashed outline, the others dim, and a hint bar lists the keys, until Esc,
//! Return, the chord again, a click on a terminal, another desktop or another window ends it.

use attn_protocol::DesktopMoveInStackMessage;
use attn_ui::Tokens;
use attn_ui::blocks::{Foot, Inline, at_foot};
use attn_ui::system::{Type, keys_hint, words};
use rune::{El, Key, KeyEvent, Tx};

use super::drag::Side;
use super::layout::{self, Toward};
use super::shelf::{self, ActiveRow};
use crate::State;
use crate::action::{Resize, Stacking};
use crate::requests::Refused;
use crate::shell::{Layer, View, Window};

/// The keys the hint bar lists, each with what it does.
const HINTS: &[(&[&str], &str)] = &[
    (&["↑", "↓"], "move"),
    (&["←", "→"], "stack"),
    (&["⇧"], "+ arrows size"),
    (&["A"], "accordion"),
    (&["0"], "even"),
    (&["esc"], "done"),
];

/// Whether Arrange mode is on in this window: its layer is the window's, over the desktop it
/// started on, which the window still shows.
pub(crate) fn open(state: &State) -> bool {
    let window = &state.window;
    let arranged = window.desk.arranging.as_deref();
    window.layer == Some(Layer::Arrange)
        && window.view == View::Desktop
        && window.tile.is_none()
        && arranged.is_some()
        && arranged == state.facts.current_desktop().map(|d| d.id.as_str())
        && super::shown_alone(state).is_none()
}

/// Turns Arrange mode on over the current desktop's tiles, or off.
pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    if open(state) {
        end(&mut state.window);
        return;
    }
    let window = &state.window;
    let Some(desktop) = state.facts.current_desktop() else {
        return;
    };
    if window.view != View::Desktop
        || window.tile.is_some()
        || super::holds_nothing(desktop)
        || super::shown_alone(state).is_some()
    {
        return;
    }
    state.window.desk.arranging = Some(desktop.id.clone());
    state.window.layer = Some(Layer::Arrange);
    tx.blur();
}

/// Turns Arrange mode off; whether it was on.
pub(crate) fn end(window: &mut Window) -> bool {
    let was = window.layer == Some(Layer::Arrange);
    if was {
        window.layer = None;
    }
    window.desk.arranging = None;
    was
}

/// Ends Arrange mode once the window no longer shows the desktop it arranges.
pub(crate) fn follow(state: &mut State) {
    if !open(state) {
        end(&mut state.window);
    }
}

/// A key while Arrange mode is on: Esc and Return end it, 0 equalizes the active tile's stack,
/// and every other plain key does nothing, never reaching the terminal. Chords go on to the
/// keymap, so the walk keys choose another tile and the chord ends the mode.
pub(crate) fn key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if !open(state) || ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
        return false;
    }
    match &crate::vim::list_key(&state.facts.settings, ev) {
        Key::Escape | Key::Enter => {
            end(&mut state.window);
        }
        Key::Up if !ev.mods.shift => move_in_stack(state, false, tx),
        Key::Down if !ev.mods.shift => move_in_stack(state, true, tx),
        Key::Up => super::divider::resize(state, Resize::Shorter, tx),
        Key::Down => super::divider::resize(state, Resize::Taller, tx),
        Key::Right if ev.mods.shift => super::divider::resize(state, Resize::Wider, tx),
        Key::Left if ev.mods.shift => super::divider::resize(state, Resize::Narrower, tx),
        Key::Left => stack_key(state, false, tx),
        Key::Right => stack_key(state, true, tx),
        Key::Text(typed) if typed == "0" => super::divider::equalize_stack(state, tx),
        Key::Text(typed) if typed.eq_ignore_ascii_case("a") => super::accordion::toggle(state, tx),
        _ => {}
    }
    true
}

/// Trades the active tile's place with the tile above it in its stack, or below it when
/// `down`, keeping every height; at the stack's end, or alone in its column, it nudges.
pub(crate) fn move_in_stack(state: &mut State, down: bool, tx: &mut Tx) {
    if super::shown_alone(state).is_some() {
        return;
    }
    let Some((desktop, leaf)) = state.window.acting(&state.facts) else {
        return;
    };
    let stack = desktop
        .tree()
        .and_then(|tree| tree.main())
        .and_then(|tree| {
            let row = layout::read_row(&tree);
            Some(row[layout::column_index(&row, &leaf)?].leaf_ids.clone())
        })
        .unwrap_or_default();
    let room = stack
        .iter()
        .position(|l| *l == leaf)
        .is_some_and(|at| if down { at + 1 < stack.len() } else { at > 0 });
    if !room {
        let toward = if down { Toward::Down } else { Toward::Up };
        super::nudge::nudge(state, &leaf, toward, tx);
        return;
    }
    let desktop_id = desktop.id.clone();
    state.act(
        |request_id| DesktopMoveInStackMessage {
            request_id,
            desktop_id,
            leaf_id: leaf,
            down,
            ..DesktopMoveInStackMessage::new()
        },
        Refused::Prefixed("Could not move that tile"),
        |_, _, _| {},
        tx,
    );
}

/// ← and → in the mode: a stacked tile steps out into its own column on that side, and a tile
/// alone in its column joins the bottom of the column beside it, so repeated presses walk the
/// tile across the row.
fn stack_key(state: &mut State, right: bool, tx: &mut Tx) {
    let Some(r) = shelf::active_row(state) else {
        return;
    };
    if r.row[r.at].leaf_ids.len() > 1 {
        step_out(state, &r, right, tx);
    } else {
        join_beside(state, &r, right, tx);
    }
}

/// Moves the active tile between the columns of its row as `to` says.
pub(crate) fn restack(state: &mut State, to: Stacking, tx: &mut Tx) {
    let Some(r) = shelf::active_row(state) else {
        return;
    };
    match to {
        Stacking::IntoLeft => join_beside(state, &r, false, tx),
        Stacking::IntoRight => join_beside(state, &r, true, tx),
        Stacking::Out if r.row[r.at].leaf_ids.len() > 1 => step_out(state, &r, true, tx),
        Stacking::Out => state
            .window
            .notify("This tile is not in a stack.".into(), tx),
    }
}

/// Puts the active tile at the bottom of the column on its left, or right; at the row's end it
/// nudges.
fn join_beside(state: &mut State, r: &ActiveRow, right: bool, tx: &mut Tx) {
    let beside = if right {
        r.at.checked_add(1)
    } else {
        r.at.checked_sub(1)
    };
    let Some(column) = beside.and_then(|i| r.row.get(i)) else {
        let toward = if right { Toward::Right } else { Toward::Left };
        super::nudge::nudge(state, &r.active, toward, tx);
        return;
    };
    let Some(anchor) = column.leaf_ids.last() else {
        return;
    };
    let own = &r.row[r.at];
    match own.leaf_ids.iter().find(|l| **l != r.active) {
        Some(stays) => shelf::follow_screen_start(state, r, stays),
        None if right => shelf::follow_screen_start(state, r, column.first()),
        None => {}
    }
    let (desktop, active, anchor) = (r.desktop.clone(), r.active.clone(), anchor.clone());
    shelf::send_move(
        state,
        &desktop,
        &desktop,
        &active,
        &anchor,
        Side::Bottom.as_str(),
        None,
        false,
        true,
        "stack that tile",
        tx,
    );
}

/// Takes the active tile out of its stack into its own column on its left, or right.
fn step_out(state: &mut State, r: &ActiveRow, right: bool, tx: &mut Tx) {
    let Some(stays) = r.row[r.at].leaf_ids.iter().find(|l| **l != r.active) else {
        return;
    };
    shelf::follow_screen_start(state, r, stays);
    let side = if right { Side::Right } else { Side::Left };
    let (desktop, active, anchor) = (r.desktop.clone(), r.active.clone(), stays.clone());
    shelf::send_move(
        state,
        &desktop,
        &desktop,
        &active,
        &anchor,
        side.as_str(),
        None,
        false,
        true,
        "unstack that tile",
        tx,
    );
}

/// The bar at the window's foot that names the mode and lists its keys, while it is on.
pub(crate) fn hint_bar(state: &State, t: &Tokens) -> Option<El> {
    open(state).then(|| {
        let hints: Vec<(Vec<&str>, &str)> = HINTS
            .iter()
            .map(|(keys, what)| (crate::vim::hint_caps(&state.facts.settings, keys), *what))
            .collect();
        let said = hints
            .iter()
            .map(|(keys, what)| format!("{} {what}", keys.join("")))
            .collect::<Vec<_>>()
            .join(", ");
        let bar = Inline::loose()
            .child(words("Arrange".to_owned(), Type::Tag, t.text_primary).a11y_hidden())
            .children(
                hints
                    .iter()
                    .map(|(keys, what)| keys_hint(keys.iter().copied(), *what, t)),
            );
        at_foot(
            "arrange",
            attn_ui::Frame::panel(t)
                .draw_holding(bar)
                .key("arrange.hints")
                .role("status")
                .label(format!("Arrange mode: {said}")),
            Foot::Centre,
        )
        .inert()
    })
}
