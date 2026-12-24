use attn_protocol::{Harness, PR};
use attn_ui::Tokens;
use rune::{El, Key, KeyEvent, Tx};
use rune_kit::{MenuItem, Placement};

use crate::State;
use crate::harness::catalog::offered;

const MENU: &str = "harness-menu";

pub(crate) enum Start {
    CodeNavSetup { tile: String },
    Worktree(Box<PR>),
}

pub(crate) struct Open {
    start: Start,
    beside: (String, Placement),
}

pub(crate) fn last_pick(
    settings: &std::collections::BTreeMap<String, String>,
    harnesses: &[Harness],
) -> Option<String> {
    let picked = settings
        .get(crate::picker::SAVED_AGENT)?
        .trim()
        .to_lowercase();
    offered(harnesses).any(|h| h.id == picked).then_some(picked)
}

fn item_key(agent: &str) -> String {
    format!("{MENU}.{agent}")
}

pub(crate) fn open(state: &mut State, start: Start, beside: (String, Placement), tx: &mut Tx) {
    let facts = &state.facts;
    let focused = last_pick(&facts.settings, &facts.harnesses)
        .or_else(|| offered(&facts.harnesses).next().map(|h| h.id.clone()));
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state
        .window
        .push_overlay(crate::focus::Overlay::HarnessMenu, ret);
    if let Some(agent) = focused {
        tx.focus(item_key(&agent), true);
    }
    state.window.ephemeral.harness_menu = Some(Open { start, beside });
}

fn choose(state: &mut State, agent: &str, tx: &mut Tx) {
    let Some(open) = state.window.ephemeral.harness_menu.take() else {
        return;
    };
    state
        .window
        .leave_overlay(crate::focus::Overlay::HarnessMenu);
    crate::picker::set_setting(state, crate::picker::SAVED_AGENT, agent);
    match open.start {
        Start::CodeNavSetup { tile } => {
            crate::review::setup::set_up(state, &tile, agent.to_owned(), tx)
        }
        Start::Worktree(pr) => {
            crate::picker::pull_request::open_in_worktree(state, &pr, agent.to_owned(), tx)
        }
    }
}

fn digit(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    let Key::Text(typed) = &ev.key else {
        return false;
    };
    let Some(place) = typed.parse::<usize>().ok().filter(|n| (1..=9).contains(n)) else {
        return false;
    };
    let Some(agent) = offered(&state.facts.harnesses)
        .nth(place - 1)
        .map(|h| h.id.clone())
    else {
        return false;
    };
    choose(state, &agent, tx);
    true
}

pub(crate) fn view(state: &State, t: &Tokens) -> Vec<El> {
    let Some(open) = &state.window.ephemeral.harness_menu else {
        return Vec::new();
    };
    let facts = &state.facts;
    let (anchor, placement) = open.beside.clone();
    let picked = last_pick(&facts.settings, &facts.harnesses);
    let mut menu = attn_ui::system::row_menu(MENU)
        .min_width(216.0)
        .label("Choose a harness")
        .open(true)
        .on_close_tx(|state: &mut State, tx: &mut Tx| {
            state.window.ephemeral.harness_menu = None;
            state
                .window
                .pop_overlay(crate::focus::Overlay::HarnessMenu, tx);
        })
        .anchor(anchor)
        .placement(placement);
    let mut any = false;
    for (place, harness) in offered(&facts.harnesses).enumerate() {
        any = true;
        let agent = harness.id.clone();
        let mut item = MenuItem::new(harness.name.clone())
            .key(item_key(&harness.id))
            .checked(picked.as_deref() == Some(harness.id.as_str()))
            .on_select_tx(move |state: &mut State, tx: &mut Tx| choose(state, &agent, tx));
        if place < 9 {
            item = item.shortcut((place + 1).to_string());
        }
        menu = menu.item(item);
    }
    menu = menu.note(if any {
        "↑ ↓ choose · 1–9 pick · ↵ start · esc cancel"
    } else {
        "No harness is offered yet"
    });
    let mut layer = Vec::new();
    menu.build(attn_ui::kit(t), &mut layer);
    if let Some(surface) = layer.pop() {
        layer.push(surface.on_key(digit));
    }
    layer
}
