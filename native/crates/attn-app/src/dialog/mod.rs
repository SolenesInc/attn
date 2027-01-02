//! The dialogs over the window: what each asks, those that wait for it, and its answer. A module's
//! screen draws the panel; the dim layer, the focus inside it, Escape and the press outside are
//! attn's.

mod asked;
mod draw;

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use attn_client::TileKey;
use attn_tile::{Body, Data, Outcome};
use rune::Tx;

use crate::State;
use crate::focus::{FocusReturn, Overlay};

pub(crate) use asked::Dialog;
pub(crate) use draw::{is_shipped, keys, layers};

pub(crate) const ANSWER: &str = "dialog.answer";
pub(crate) const CANCEL: &str = "dialog.cancel";
pub(crate) const OPEN: &str = "dialog.open";
pub(crate) const REPLY: &str = "dialog.reply";

/// What the person answered: the key of the button, and what the body's inputs hold.
#[derive(Clone)]
pub(crate) struct Answer {
    pub(crate) button: String,
    pub(crate) values: BTreeMap<String, Data>,
}

impl Answer {
    /// What the one field of [`Dialog::field`] holds.
    pub(crate) fn value(&self) -> &Data {
        self.values.get(asked::VALUE).unwrap_or(&Data::Nil)
    }
}

/// What an asker makes of an answer. The dialog stays busy while it waits for [`reply`].
pub(crate) enum Check {
    Accept,
    Wait,
}

/// The dialog that waits for a [`reply`], which may have closed meanwhile.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ticket(u64);

type Asks = Box<dyn Fn(&State) -> Option<Dialog>>;
type Checks = Rc<dyn Fn(&mut State, Ticket, &Answer, &mut Tx) -> Check>;
type Answered = Box<dyn FnOnce(&mut State, Option<Answer>, &mut Tx)>;

/// The call of the asking script that waits for the person, none while the script checks an answer.
type Hears = Rc<RefCell<Option<Outcome>>>;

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
    /// Whether the body of the open dialog takes no typing, as the asker checks the answer. None
    /// while that dialog has no body.
    pub(crate) fn body_held(&self) -> Option<bool> {
        let open = self.open.as_ref()?;
        open.body.as_ref().map(|_| open.checked.is_some())
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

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
    check: Option<Checks>,
    answered: Answered,
    back: FocusReturn,
    hears: Option<Hears>,
    /// The answer that the asker checks.
    checked: Option<Answer>,
    /// Why the asker refused the last answer, where no field of the body shows it.
    reason: Option<String>,
    body: Option<Body>,
    /// The screen in which the body took the keyboard.
    started_in: Option<TileKey>,
}

impl Open {
    fn stands(&self, state: &State) -> bool {
        let asker_runs = |start| state.scripts.running_since(start).is_some();
        self.asker.is_none_or(asker_runs) && (self.asks)(state).is_some()
    }

    /// What attn has in hand for it, so that closing it would not take the answer back.
    fn is_held(&self) -> bool {
        self.asker.is_none() && self.checked.is_some()
    }
}

/// Opens the dialog that `asks` gives, or puts it behind the open one. attn calls `asks` at each
/// draw, and closes the dialog once it gives none. `answered` gets what the person answered, or
/// none when the dialog closed without an answer. The keyboard goes `back` once it closed.
pub(crate) fn open(
    state: &mut State,
    back: FocusReturn,
    asks: impl Fn(&State) -> Option<Dialog> + 'static,
    answered: impl FnOnce(&mut State, Option<Answer>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    push(state, opening(None, back, asks, answered), tx);
}

/// [`open`] for a dialog that closes with an answer only once [`reply`] took what `check` made of
/// it.
pub(crate) fn open_checked(
    state: &mut State,
    back: FocusReturn,
    asks: impl Fn(&State) -> Option<Dialog> + 'static,
    check: impl Fn(&mut State, Ticket, &Answer, &mut Tx) -> Check + 'static,
    tx: &mut Tx,
) {
    let open = Open {
        check: Some(Rc::new(check)),
        ..opening(None, back, asks, |_, _, _| {})
    };
    push(state, open, tx);
}

/// [`open`] for the screen at `place`, whose dialog closes when its script ends or starts again.
pub(crate) fn open_for(
    state: &mut State,
    place: &TileKey,
    asks: impl Fn(&State) -> Option<Dialog> + 'static,
    answered: impl FnOnce(&mut State, Option<Answer>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let Some(start) = state.scripts.start_at(place) else {
        return answered(state, None, tx);
    };
    let back = back_to(place);
    push(state, opening(Some(start), back, asks, answered), tx);
}

/// Asks `dialog` for the script at `place`, whose call `outcome` gets the answer. When the script
/// `checks` an answer, the dialog stays until the script replies to it.
pub(crate) fn ask_for(
    state: &mut State,
    place: &TileKey,
    dialog: Dialog,
    checks: bool,
    outcome: Outcome,
    tx: &mut Tx,
) {
    let Some(start) = state.scripts.start_at(place) else {
        return outcome.ok();
    };
    let hears: Hears = Rc::new(RefCell::new(Some(outcome)));
    let (checking, ending) = (hears.clone(), hears.clone());
    let check = move |_: &mut State, ticket: Ticket, answer: &Answer, _: &mut Tx| {
        if let Some(outcome) = checking.take() {
            outcome.answered(told(answer, Some(ticket)));
        }
        Check::Wait
    };
    let answered = move |_: &mut State, answer: Option<Answer>, _: &mut Tx| {
        if let Some(outcome) = ending.take() {
            match answer {
                Some(answer) => outcome.answered(told(&answer, None)),
                None => outcome.ok(),
            }
        }
    };
    let asks = move |_: &State| Some(dialog.clone());
    let open = Open {
        check: checks.then(|| Rc::new(check) as Checks),
        hears: Some(hears),
        ..opening(Some(start), back_to(place), asks, answered)
    };
    push(state, open, tx);
}

fn told(answer: &Answer, ticket: Option<Ticket>) -> Data {
    let mut told = BTreeMap::from([
        ("button".to_owned(), Data::from(answer.button.as_str())),
        ("values".to_owned(), Data::Map(answer.values.clone())),
    ]);
    if let Some(Ticket(id)) = ticket {
        told.insert("ticket".to_owned(), Data::Integer(id.cast_signed()));
    }
    Data::Map(told)
}

fn back_to(place: &TileKey) -> FocusReturn {
    match crate::module::commands::keyboard_of(place) {
        Some(key) => FocusReturn::Control { key, ring: true },
        None => FocusReturn::None,
    }
}

fn opening(
    asker: Option<u64>,
    back: FocusReturn,
    asks: impl Fn(&State) -> Option<Dialog> + 'static,
    answered: impl FnOnce(&mut State, Option<Answer>, &mut Tx) + 'static,
) -> Open {
    Open {
        id: 0,
        asker,
        asks: Box::new(asks),
        check: None,
        answered: Box::new(answered),
        back,
        hears: None,
        checked: None,
        reason: None,
        body: None,
        started_in: None,
    }
}

fn push(state: &mut State, open: Open, tx: &mut Tx) {
    let dialogs = &mut state.dialogs;
    dialogs.opened += 1;
    let id = dialogs.opened;
    dialogs.waiting.push_back(Open { id, ..open });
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
    follow_body(state);
    tx.wake_after(std::time::Duration::ZERO);
}

/// Puts the body that the open dialog asks for now where its screen draws it, and hands it the
/// keyboard once that screen runs.
fn follow_body(state: &mut State) {
    let Some(open) = &state.dialogs.open else {
        return;
    };
    let asked = (open.asks)(state);
    let starts = asked.as_ref().is_some_and(Dialog::starts_in_body);
    let body = asked.and_then(|asked| asked.body().cloned());
    if body != open.body {
        state.scripts.put_body(body.as_ref());
    }
    let place = draw::drawer(state, open.id);
    let begins = starts && place.is_some() && place != open.started_in;
    if let (true, Some(place), Some(body)) = (begins, &place, &body) {
        state.scripts.start_in_body(place, body);
    }
    let Some(open) = &mut state.dialogs.open else {
        return;
    };
    open.body = body;
    if begins {
        open.started_in = place;
    }
}

fn close(state: &mut State, answer: Option<Answer>, tx: &mut Tx) {
    let Some(open) = state.dialogs.open.take() else {
        return;
    };
    draw::leave(state, open.id);
    if open.body.is_some() {
        state.scripts.put_body(None);
    }
    state.window.pop_overlay(Overlay::Dialog, tx);
    crate::focus::sync_tile_keyboard(state, tx);
    crate::follow_terminals(state, tx);
    (open.answered)(state, answer, tx);
    show_next(state, tx);
}

/// Closes the open dialog without an answer, unless attn has the answer in hand already.
pub(crate) fn cancel(state: &mut State, tx: &mut Tx) {
    if !state.dialogs.open.as_ref().is_some_and(Open::is_held) {
        close(state, None, tx);
    }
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
    if (state.dialogs.open.as_ref()).is_some_and(|open| open.checked.is_some()) {
        return Ok(());
    }
    let button = button.to_owned();
    let values = match asked.body() {
        None => BTreeMap::new(),
        Some(_) => match (state.scripts).answers(place, button == asked::YES, tx) {
            Ok(values) => values,
            Err(_) => return Ok(()),
        },
    };
    settle(state, Answer { button, values }, tx);
    Ok(())
}

fn settle(state: &mut State, answer: Answer, tx: &mut Tx) {
    let Some(open) = &mut state.dialogs.open else {
        return;
    };
    let Some(check) = open.check.clone() else {
        return close(state, Some(answer), tx);
    };
    let ticket = Ticket(open.id);
    open.reason = None;
    open.checked = Some(answer.clone());
    match check(state, ticket, &answer, tx) {
        Check::Accept => _ = reply(state, ticket, Ok(()), tx),
        Check::Wait => {}
    }
}

/// Closes the dialog whose answer an asker checked, or keeps it open and says why it was refused:
/// under the field when that is all the body asks for, and else above the buttons. The keyboard
/// stays in the body, or goes to its first input. Nothing once the dialog closed.
pub(crate) fn reply(
    state: &mut State,
    ticket: Ticket,
    made: Result<(), String>,
    tx: &mut Tx,
) -> bool {
    let Some(open) = (state.dialogs.open.as_mut()).filter(|open| Ticket(open.id) == ticket) else {
        return false;
    };
    let Some(answer) = open.checked.take() else {
        return false;
    };
    tx.wake_after(std::time::Duration::ZERO);
    let why = match made {
        Ok(()) => {
            close(state, Some(answer), tx);
            return true;
        }
        Err(why) => why,
    };
    let (id, body) = (open.id, open.body.clone());
    let field = body.as_ref().and_then(Body::only_field);
    let place = draw::drawer(state, id);
    if let Some((field, place)) = field.zip(place.as_ref()) {
        state.scripts.refuse_answer(place, field, &why, tx);
        return true;
    }
    if let Some(open) = &mut state.dialogs.open {
        open.reason = Some(why);
    }
    if let Some((place, body)) = place.zip(body)
        && !state.scripts.writes_in_body(&place, tx)
    {
        state.scripts.start_in_body(&place, &body);
    }
    true
}

/// What the script at `place` made of the answer it got with `ticket`. With a `reason` its call waits
/// for the person's next answer.
pub(crate) fn reply_from(
    state: &mut State,
    place: &TileKey,
    ticket: Option<i64>,
    reason: Option<String>,
    outcome: Outcome,
    tx: &mut Tx,
) {
    let ticket = Ticket(ticket.unwrap_or_default().cast_unsigned());
    let start = state.scripts.start_at(place);
    let hears = (state.dialogs.open.as_ref())
        .filter(|open| Ticket(open.id) == ticket && open.asker == start && open.checked.is_some())
        .and_then(|open| open.hears.clone());
    let Some(hears) = hears else {
        return outcome.ok();
    };
    hears.replace(Some(outcome));
    reply(state, ticket, reason.map_or(Ok(()), Err), tx);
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
        close(state, None, tx);
        changed = true;
    }
    follow_body(state);
    changed | draw::follow(state)
}

/// Cancels every dialog of the window, which starts over.
pub(crate) fn clear(state: &mut State, tx: &mut Tx) {
    state.window.leave_overlay(Overlay::Dialog);
    let dialogs = std::mem::take(&mut state.dialogs);
    state.dialogs.opened = dialogs.opened;
    for open in dialogs.open.into_iter().chain(dialogs.waiting) {
        draw::forget(state, open.id);
        if open.body.is_some() {
            state.scripts.put_body(None);
        }
        (open.answered)(state, None, tx);
    }
}
