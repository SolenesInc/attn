use attn_client::{Connection, Sight};
use rune::Tx;

use crate::State;

pub(crate) fn follow(state: &State) {
    if state.window.tile.is_some() || state.facts.connection != Connection::Connected {
        return;
    }
    state.daemon.see(Sight {
        visible: !state.hidden,
        home: crate::home::shown(state),
    });
}

pub(crate) fn visibility(state: &mut State, visible: bool, _: &mut Tx) {
    state.hidden = !visible;
    follow(state);
}

pub(crate) fn input(state: &mut State, _: &mut Tx) {
    state.daemon.heard_input();
}
