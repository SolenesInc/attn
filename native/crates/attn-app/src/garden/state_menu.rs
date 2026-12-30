use attn_protocol::Seed;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Refusal, Stack};
use attn_ui::system::{Menu, Size, Trigger, TriggerLook, Type, dot_on_line, words};
use rune::{El, KeyEvent, Tx};
use rune_kit::MenuItem;

use super::board::{self, Verb};
use super::model;
use super::sheet::{Sheet, said, words_field};
use super::spot::{Sends, Spot};
use crate::State;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Open {
    at: String,
    seed: String,
}

fn trigger_key(at: &str) -> String {
    format!("{at}.head.state")
}

fn spot(at: &str, seed: &str, verb: Verb) -> Spot {
    Spot::new(at, seed, &format!("state.{}", verb.name()))
}

impl Sheet<'_> {
    pub(super) fn state_trigger(&self, here: &Seed) -> El {
        let t = self.t;
        let shows = Inline::loose()
            .child(dot_on_line(
                super::view::state_color(&here.status, t),
                Type::Small,
            ))
            .child(said(here.status.clone(), t));
        let open = Open {
            at: self.prefix.clone(),
            seed: here.id.clone(),
        };
        let is_open = self.garden.state_menu.as_ref() == Some(&open);
        let trigger: El = Trigger::new(trigger_key(&self.prefix), here.status.clone(), shows)
            .look(TriggerLook::Quiet)
            .size(Size::Compact)
            .open(is_open)
            .build(t, move |state: &mut State, tx: &mut Tx| {
                toggle(state, open.clone(), tx)
            })
            .into();
        trigger
            .description("Change the state")
            .help("Change the state")
    }

    pub(super) fn state_composer(&self, here: &Seed) -> Option<El> {
        let t = self.t;
        let (verb, spot, shown) = board::VERBS.into_iter().find_map(|verb| {
            let spot = spot(&self.prefix, &here.id, verb);
            let shown = self.shown(&spot);
            (shown.writing || shown.failure.is_some()).then_some((verb, spot, shown))
        })?;
        let mut parts = Stack::tight().w_full();
        if let Some(written) = shown.words {
            let placeholder = if verb.required() {
                verb.prompt().to_owned()
            } else {
                format!("{} — optional", verb.prompt())
            };
            let (typed, edited) = (spot.clone(), spot.clone());
            let seed = here.clone();
            let home = trigger_key(&self.prefix);
            parts = parts.child(words_field(
                written,
                spot.field(),
                &format!("{} {}: {}", verb.label(), here.id, verb.prompt()),
                &placeholder,
                move |state: &mut State| edited.words_mut(state),
                move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    typed.field_key(
                        state,
                        ev,
                        (&home, Sends::Return),
                        |state, words, tx| commit(&typed, &seed, verb, &home, state, words, tx),
                        tx,
                    )
                },
                t,
            ));
            let mut hint = format!("{} · ⏎ {} · esc cancel", verb.label(), verb.name());
            if !verb.reason_on_seed() {
                hint.push_str(" · goes on the log");
            }
            parts = parts.child(words(hint, Type::Small, t.text_tertiary).a11y_hidden());
            let taken = board::held_by_other(here, self.names);
            if !taken.is_empty() {
                parts = parts.child(words(
                    format!("takes it from {taken}"),
                    Type::Small,
                    t.warning,
                ));
            }
        }
        if let Some(failure) = shown.failure {
            parts = parts.child(Refusal::new(spot.key("error"), failure.to_owned()).build(t));
        }
        Some(parts)
    }
}

fn toggle(state: &mut State, open: Open, tx: &mut Tx) {
    let was_same = state
        .window
        .profile
        .garden
        .state_menu
        .take()
        .is_some_and(|was| was == open);
    state.window.garden.revision += 1;
    if was_same {
        state
            .window
            .pop_overlay(crate::focus::Overlay::GardenStateMenu, tx);
    } else {
        let ret = crate::focus::FocusReturn::Control {
            key: trigger_key(&open.at),
            ring: true,
        };
        state
            .window
            .push_overlay(crate::focus::Overlay::GardenStateMenu, ret);
        state.window.profile.garden.state_menu = Some(open);
    }
}

fn close(state: &mut State, tx: &mut Tx) {
    if state.window.profile.garden.state_menu.take().is_some() {
        state.window.garden.revision += 1;
        state
            .window
            .pop_overlay(crate::focus::Overlay::GardenStateMenu, tx);
    }
}

fn choose(state: &mut State, open: &Open, verb: Verb, tx: &mut Tx) {
    state.window.profile.garden.state_menu = None;
    state.window.garden.revision += 1;
    state
        .window
        .leave_overlay(crate::focus::Overlay::GardenStateMenu);
    let moving = board::VERBS
        .into_iter()
        .any(|other| spot(&open.at, &open.seed, other).busy(state));
    if moving {
        tx.focus_and_reveal(trigger_key(&open.at), true);
        return;
    }
    for other in board::VERBS {
        spot(&open.at, &open.seed, other).forget(state);
    }
    spot(&open.at, &open.seed, verb).write(state, "", tx);
}

fn commit(
    spot: &Spot,
    seed: &Seed,
    verb: Verb,
    home: &str,
    state: &mut State,
    words: String,
    tx: &mut Tx,
) {
    if verb.required() && words.is_empty() {
        spot.fail(
            state,
            format!(
                "{}ing {} records {}",
                verb.label().to_lowercase(),
                seed.id,
                verb.prompt()
            ),
        );
        return;
    }
    let names = model::session_names(&state.facts.sessions, &state.facts.harnesses);
    let force = !board::held_by_other(seed, &names).is_empty();
    let Some(writing) = spot.begin(state) else {
        return;
    };
    let (done, home) = (spot.clone(), home.to_owned());
    let profile_gen = state.current_profile_gen();
    board::send_move(
        state,
        seed,
        verb,
        (!words.is_empty()).then_some(words),
        force,
        move |state, outcome, tx| {
            let same_profile = state.current_profile_gen() == profile_gen;
            done.finish(state, outcome, writing, &home, same_profile, tx);
        },
        tx,
    );
}

pub(super) fn overlay(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let Some(open) = state.window.profile.garden.state_menu.clone() else {
        return;
    };
    let seed = super::lookup_seed(state, &open.seed);
    let verbs = seed
        .as_ref()
        .map_or_else(Vec::new, |seed| board::verbs_for(&seed.status));
    let title = seed
        .as_ref()
        .map_or(open.seed.as_str(), |s| s.title.as_str());
    let menu = Menu::new(format!("{}.state-menu", open.at), t)
        .label(format!("Move {title}"))
        .anchor(trigger_key(&open.at))
        .open(true)
        .on_close_tx(close);
    let menu = if verbs.is_empty() {
        let said = seed.as_ref().map_or_else(
            || format!("{} is no longer in the garden", open.seed),
            |seed| format!("Nothing moves a {} seed from here", seed.status),
        );
        menu.item(
            MenuItem::new(said)
                .key(format!("{}.state-menu.none", open.at))
                .disabled(true),
        )
    } else {
        verbs.into_iter().fold(menu, |menu, verb| {
            let open = open.clone();
            menu.item(
                MenuItem::new(format!("{}…", verb.label()))
                    .key(format!("{}.state-menu.{}", open.at, verb.name()))
                    .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                        choose(state, &open, verb, tx)
                    }),
            )
        })
    };
    menu.build(layers);
}
