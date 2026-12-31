use attn_protocol::{SessionID, SnoozeTurnMessage, WaitSessionMessage};
use attn_ui::Tokens;
pub(crate) use attn_ui::blocks::snooze::{CHOICES, Choice};
use attn_ui::blocks::snooze::{SnoozeDoes, SnoozeMenu, first_item};
use attn_ui::system::Spot;
use rune::{Cx, El, Tx};

use crate::State;
use crate::calendar::iso;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Menu {
    pub session: SessionID,
    pub name: String,
    pub under: Option<String>,
    pub wait: bool,
    pub opened_ms: i64,
}

pub(crate) fn open(
    state: &mut State,
    session: &SessionID,
    name: String,
    under: Option<String>,
    tx: &mut Tx,
) {
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state.window.open_overlay_focus(
        crate::focus::Overlay::Snooze,
        first_item(MENU, false),
        true,
        ret,
        tx,
    );
    state.tick(tx);
    state.window.ephemeral.snooze = Some(Menu {
        session: session.clone(),
        name,
        under,
        wait: false,
        opened_ms: state.window.now_ms,
    });
}

pub(crate) fn follow(state: &mut State) {
    let gone = state.window.ephemeral.snooze.as_ref().is_some_and(|menu| {
        !state
            .facts
            .sessions
            .iter()
            .any(|s| s.id == menu.session && !crate::outpost::offline(s, &state.facts))
    });
    if gone {
        state.window.ephemeral.snooze = None;
        state.window.leave_overlay(crate::focus::Overlay::Snooze);
    }
}

fn choose(state: &mut State, choice: Choice, tx: &mut Tx) {
    let Some(menu) = state.window.ephemeral.snooze.take() else {
        return;
    };
    state.window.pop_overlay(crate::focus::Overlay::Snooze, tx);
    if menu.wait {
        super::actions::turn_ends(state, &menu.session, true);
        let _ = state.daemon.send(&WaitSessionMessage {
            session_id: menu.session,
            until: iso(choice.until(menu.opened_ms)),
            ..WaitSessionMessage::new()
        });
    } else {
        snooze_turn(state, &menu.session, choice, menu.opened_ms);
    }
}

pub(crate) fn snooze_turn(state: &mut State, session: &SessionID, choice: Choice, opened_ms: i64) {
    super::actions::turn_ends(state, session, true);
    let _ = state.daemon.send(&SnoozeTurnMessage {
        session_id: session.clone(),
        until: iso(choice.until(opened_ms)),
        ..SnoozeTurnMessage::new()
    });
}

pub const MENU: &str = "snooze.menu";

pub(crate) fn view(state: &State, cx: &Cx<State>, t: &Tokens) -> Vec<El> {
    let Some(menu) = state.window.ephemeral.snooze.as_ref() else {
        return Vec::new();
    };
    let built = SnoozeMenu {
        key: MENU,
        name: &menu.name,
        wait: menu.wait,
        opened_ms: menu.opened_ms,
        cycle: crate::calendar::hour_cycle(),
    }
    .build(
        SnoozeDoes {
            pick: choose,
            wait: |state: &mut State, tx: &mut Tx| {
                if let Some(menu) = &mut state.window.ephemeral.snooze {
                    menu.wait = true;
                }
                tx.focus_and_reveal(first_item(MENU, true), true);
            },
            close: |state: &mut State, tx: &mut Tx| {
                state.window.ephemeral.snooze = None;
                state.window.pop_overlay(crate::focus::Overlay::Snooze, tx);
            },
        },
        t,
    );
    let placed = match &menu.under {
        Some(under) => built.anchor(under.clone()),
        None => {
            let tile = crate::desktop::on_screen_tile(state, menu.session.as_str());
            built.spot(&Spot::Over(tile.unwrap_or_else(|| "window".into())), cx)
        }
    };
    let mut layer = Vec::new();
    placed.build(&mut layer);
    layer
}
