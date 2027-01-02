//! The dialogs over the window: what each asks, those that wait for it, and its answer. A module's
//! screen draws the panel; the dim layer, the focus inside it, Escape and the press outside are
//! attn's.

mod asked;
mod draw;

use std::collections::VecDeque;

use attn_client::TileKey;
use rune::Tx;

use crate::State;
use crate::focus::{FocusReturn, Overlay};

pub(crate) use asked::Dialog;
pub(crate) use draw::{is_shipped, keys, layers};

pub(crate) const ANSWER: &str = "dialog.answer";
pub(crate) const CANCEL: &str = "dialog.cancel";
pub(crate) const OPEN: &str = "dialog.open";

type Asks = Box<dyn Fn(&State) -> Option<Dialog>>;
type Answered = Box<dyn FnOnce(&mut State, Option<String>, &mut Tx)>;

/// The dialog a window shows and those that wait for it.
#[derive(Default)]
pub(crate) struct Dialogs {
    open: Option<Open>,
    waiting: VecDeque<Open>,
    opened: u64,
    /// The screen that failed to draw the last dialog, kept so that the home goes on saying why.
    broken: Option<draw::Broken>,
}

impl Dialogs {
    /// Whether attn itself, not a module's screen, asks in the open dialog.
    pub(crate) fn asked_by_attn(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.asker.is_none())
    }
}

struct Open {
    id: u64,
    /// The start of the script that asked, none for attn itself.
    asker: Option<u64>,
    asks: Asks,
    answered: Answered,
    back: FocusReturn,
}

impl Open {
    fn stands(&self, state: &State) -> bool {
        let asker_runs = |start| state.scripts.running_since(start).is_some();
        self.asker.is_none_or(asker_runs) && (self.asks)(state).is_some()
    }
}

/// Opens the dialog that `asks` gives, or puts it behind the open one. attn calls `asks` at each
/// draw, and closes the dialog once it gives none. `answered` gets the key of the pressed button,
/// or none when the dialog closed without one.
pub(crate) fn open(
    state: &mut State,
    asks: impl Fn(&State) -> Option<Dialog> + 'static,
    answered: impl FnOnce(&mut State, Option<String>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    push(state, None, FocusReturn::Modal, asks, answered, tx);
}

/// [`open`] for the screen at `place`, whose dialog closes when its script ends or starts again.
pub(crate) fn open_for(
    state: &mut State,
    place: &TileKey,
    asks: impl Fn(&State) -> Option<Dialog> + 'static,
    answered: impl FnOnce(&mut State, Option<String>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let Some(start) = state.scripts.start_at(place) else {
        return answered(state, None, tx);
    };
    let back = match crate::module::commands::keyboard_of(place) {
        Some(key) => FocusReturn::Control { key, ring: true },
        None => FocusReturn::None,
    };
    push(state, Some(start), back, asks, answered, tx);
}

fn push(
    state: &mut State,
    asker: Option<u64>,
    back: FocusReturn,
    asks: impl Fn(&State) -> Option<Dialog> + 'static,
    answered: impl FnOnce(&mut State, Option<String>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let dialogs = &mut state.dialogs;
    dialogs.opened += 1;
    dialogs.waiting.push_back(Open {
        id: dialogs.opened,
        asker,
        asks: Box::new(asks),
        answered: Box::new(answered),
        back,
    });
    show_next(state, tx);
}

fn show_next(state: &mut State, tx: &mut Tx) {
    if state.dialogs.open.is_some() {
        return;
    }
    let Some(next) = state.dialogs.waiting.pop_front() else {
        return;
    };
    crate::sidebar::bar_peek::dismiss(state);
    state
        .window
        .push_overlay(Overlay::Dialog, next.back.clone());
    state.dialogs.open = Some(next);
    tx.wake_after(std::time::Duration::ZERO);
}

fn close(state: &mut State, answer: Option<String>, tx: &mut Tx) {
    let Some(open) = state.dialogs.open.take() else {
        return;
    };
    draw::leave(state, open.id);
    state.window.pop_overlay(Overlay::Dialog, tx);
    crate::focus::sync_tile_keyboard(state, tx);
    crate::follow_terminals(state, tx);
    (open.answered)(state, answer, tx);
    show_next(state, tx);
}

pub(crate) fn cancel(state: &mut State, tx: &mut Tx) {
    close(state, None, tx);
}

/// The answer that the screen at `place` gives to the dialog it draws.
pub(crate) fn answer(
    state: &mut State,
    place: &TileKey,
    button: Option<&str>,
    tx: &mut Tx,
) -> Result<(), String> {
    let asked = draws_it(state, place, ANSWER)?;
    let Some(button) = button else {
        return Err(format!(
            "{ANSWER} needs button: \"yes\", or the key of one of buttons"
        ));
    };
    if !asked.has_button(button) {
        return Err(format!("{ANSWER}: the dialog has no button {button:?}"));
    }
    close(state, Some(button.to_owned()), tx);
    Ok(())
}

pub(crate) fn cancel_from(state: &mut State, place: &TileKey, tx: &mut Tx) -> Result<(), String> {
    draws_it(state, place, CANCEL)?;
    cancel(state, tx);
    Ok(())
}

fn draws_it(state: &State, place: &TileKey, command: &str) -> Result<Dialog, String> {
    let open = state.dialogs.open.as_ref();
    open.filter(|open| draw::drawer(state, open.id).as_ref() == Some(place))
        .and_then(|open| (open.asks)(state))
        .ok_or_else(|| format!("only the screen that draws the open dialog can run {command}"))
}

/// Closes the dialogs whose asker went away or asks nothing more, and hands the open one to the
/// shipped screen when the screen that draws it is at fault. Whether anything changed.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) -> bool {
    let waiting = std::mem::take(&mut state.dialogs.waiting);
    let (stand, gone): (VecDeque<Open>, VecDeque<Open>) =
        waiting.into_iter().partition(|open| open.stands(state));
    state.dialogs.waiting = stand;
    let mut changed = !gone.is_empty();
    for open in gone {
        (open.answered)(state, None, tx);
    }
    if (state.dialogs.open.as_ref()).is_some_and(|open| !open.stands(state)) {
        cancel(state, tx);
        changed = true;
    }
    changed | draw::follow(state)
}

/// Cancels every dialog of the window, which starts over.
pub(crate) fn clear(state: &mut State, tx: &mut Tx) {
    state.window.leave_overlay(Overlay::Dialog);
    let dialogs = std::mem::take(&mut state.dialogs);
    state.dialogs.opened = dialogs.opened;
    for open in dialogs.open.into_iter().chain(dialogs.waiting) {
        draw::forget(state, open.id);
        (open.answered)(state, None, tx);
    }
}
