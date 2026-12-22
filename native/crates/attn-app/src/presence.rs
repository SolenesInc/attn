use attn_client::{Connection, Sight};
use rune::Tx;

use crate::State;

pub(crate) fn follow(state: &State, visible: bool) {
    if state.window.tile.is_some() || state.facts.connection != Connection::Connected {
        return;
    }
    state.daemon.see(Sight {
        visible,
        home: crate::home::shown(state),
    });
}

pub(crate) fn visibility(state: &mut State, visible: bool, tx: &mut Tx) {
    crate::browser::place_again(state);
    crate::follow_terminals(state, tx);
    follow(state, visible);
    if state.window.tile.is_some() {
        state.tick_tile_window(tx);
    } else {
        state.tick(tx);
    }
    if !visible {
        tx.live_only();
    }
}

pub(crate) fn input(state: &mut State, _: &mut Tx) {
    state.daemon.heard_input();
}
