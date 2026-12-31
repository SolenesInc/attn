use attn_client::{Live, RowKind};
use attn_ui::Tokens;
use rune::{Beat, Easing, El, Sequence, Transition, Tx};

use super::{Tile, view_key};
use crate::State;

/// The points between the header and a card that the chat scrolled to.
const ROOM_ABOVE: f32 = 24.0;
/// How long the border of a question's card stays lit after a press brought the user to it.
const LIT_SECONDS: f64 = 1.9;
/// It ends after the light is gone, because with Reduce Motion, and once it ends, the light shows
/// in full.
const LIT: &[Beat] = &[
    Beat::new(0.0).opacity(0.0),
    Beat::new(LIT_SECONDS * 0.1)
        .opacity(1.0)
        .easing(Easing::EASE_OUT),
    Beat::new(LIT_SECONDS * 0.7).opacity(1.0),
    Beat::new(LIT_SECONDS).opacity(0.0).easing(Easing::EASE_OUT),
];

/// A question the user asked to see, whose card is not on screen yet.
pub(super) struct Sought {
    session: String,
    ask: String,
}

/// The card whose border is lit, by its row's key.
pub(super) struct Lit {
    pane: String,
    row: String,
    until: f64,
    height: Option<f32>,
}

impl Tile {
    fn card_of(&self, ask: &str) -> Option<&str> {
        (self.items.iter().rev())
            .filter(|item| item.row.kind() == Some(RowKind::Card))
            .find(|item| super::cards::ask_of(&item.row) == Some(ask))
            .map(|item| item.key.as_str())
    }

    /// The light over the border of the card in the row `key`.
    pub(super) fn light(&self, session: &str, key: &str, t: &Tokens) -> Option<El> {
        let lit = self.lit.as_ref().filter(|lit| lit.row == key)?;
        let light = attn_ui::blocks::chat_card_light(lit.until.to_bits().to_string(), t)
            .transition(Transition::none())
            .sequence(Sequence::new(LIT).release());
        let over = attn_ui::blocks::chat_over_card(format!("{key}.lit"), light);
        let session = session.to_owned();
        Some(over.transition(Transition::none()).on_layout_tx(
            move |state: &mut State, [_, _, _, height], tx: &mut Tx| {
                keep_in_sight(state, &session, height, tx)
            },
        ))
    }
}

/// Opens the chat of `session`, in the window it popped out to when it has one, and goes to the
/// card of the question `ask`.
pub(crate) fn open(state: &mut State, session: &str, ask: &str, tx: &mut Tx) {
    let popped = crate::desktop::popped_chat(state, session);
    if popped.is_some() && popped == crate::desktop::tile_window_leaf(state) {
        return go_to(state, session, ask, tx);
    }
    let (chat, question) = (session.to_owned(), ask.to_owned());
    if state.window.tile.is_some() {
        return crate::desktop::open_main_then(state, move |state, tx| {
            open(state, &chat, &question, tx)
        });
    }
    if let Some((desktop, leaf)) = popped {
        let goes = move |state: &mut State, tx: &mut Tx| go_to(state, &chat, &question, tx);
        let windows = &state.window.desk.windows;
        if !windows.focus_window(&desktop, &leaf, Box::new(goes)) {
            crate::asks::show_in_panel(state, Some(ask), tx);
        }
        return;
    }
    crate::shell::uncover_tiles(state, tx);
    crate::sidebar::open_agent(state, &attn_protocol::SessionID::new(session), tx);
    go_to(state, session, ask, tx);
}

/// Brings the card of the question `ask` into sight in the chat of `session` and lights its
/// border, as soon as the chat is on screen and has read back to it. A question without a card
/// opens in the Asks panel.
pub(crate) fn go_to(state: &mut State, session: &str, ask: &str, tx: &mut Tx) {
    state.window.desk.chats.sought = Some(Sought {
        session: session.to_owned(),
        ask: ask.to_owned(),
    });
    follow(state, tx);
}

pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let Some(sought) = &state.window.desk.chats.sought else {
        return;
    };
    let open = (state.facts.asks.iter()).any(|ask| ask.id == sought.ask && ask.reply.is_none());
    if !open {
        state.window.desk.chats.sought = None;
        return;
    }
    let Some(pane) = super::talk::pane_of(state, &sought.session) else {
        return;
    };
    let Some(tile) = state.window.desk.chats.tiles.get(&sought.session) else {
        return;
    };
    let row = tile.card_of(&sought.ask).map(str::to_owned);
    let read = (tile.chat.as_ref())
        .is_some_and(|chat| chat.shown_whole() || matches!(chat.live(), Live::Ended(_)));
    if row.is_none() && !read {
        return;
    }
    let chats = &mut state.window.desk.chats;
    let Some(sought) = chats.sought.take() else {
        return;
    };
    match row.zip(chats.tiles.get_mut(&sought.session)) {
        Some((row, tile)) => {
            let until = tx.clock() + LIT_SECONDS;
            tx.wake_at(until);
            crate::scroll::row_below_room(view_key(&pane), row.clone(), ROOM_ABOVE, tx);
            tile.lit = Some(Lit {
                pane,
                row,
                until,
                height: None,
            });
            chats.revision += 1;
        }
        None => crate::asks::show_in_panel(state, Some(&sought.ask), tx),
    }
}

/// A card stands as one line until it comes into view, and grows as its screen draws.
fn keep_in_sight(state: &mut State, session: &str, height: f32, tx: &mut Tx) {
    let tile = state.window.desk.chats.tiles.get_mut(session);
    let Some(lit) = tile.and_then(|tile| tile.lit.as_mut()) else {
        return;
    };
    if lit.height.replace(height).is_some_and(|was| was != height) {
        crate::scroll::row_below_room(view_key(&lit.pane), lit.row.clone(), ROOM_ABOVE, tx);
    }
}

pub(crate) fn expire(state: &mut State, now: f64) -> bool {
    let chats = &mut state.window.desk.chats;
    let mut faded = false;
    for tile in chats.tiles.values_mut() {
        faded |= tile.lit.take_if(|lit| lit.until <= now).is_some();
    }
    if faded {
        chats.revision += 1;
    }
    faded
}
