//! Fix with an agent: hands the home's fix list to a new agent or a crew member as one seed, and shows that agent's
//! work beside the list: who is on it and its pulse, and each open ask on the row whose path it names.

use std::sync::Arc;

use attn_protocol::{Ask, CrewMember, HomeFixMessage, HomePath, PartyView, Seed};
use attn_ui::Tokens;
use attn_ui::system::{Button, Size, Type, words};
use rune::{El, Tx};
use rune_kit::MenuItem;

use crate::State;

/// The menu the trigger opens, keyed apart from it.
const MENU: &str = "settings.machines.fix.agents";

#[derive(Default)]
pub(crate) struct Fixer {
    /// The key of the trigger the open menu hangs from.
    open: Option<String>,
}

/// The selected profile's fix seed while it is open, as the garden last told it.
pub(super) fn seed(state: &State) -> Option<&Arc<Seed>> {
    let id = state
        .facts
        .home_paths
        .as_ref()
        .as_ref()?
        .fix_seed
        .as_deref()?;
    state
        .facts
        .garden
        .of(&state.facts.profiles.selected)
        .iter()
        .find(|seed| seed.id == id && !crate::garden::model::is_closed(seed))
}

/// Who works on the fix seed while its claim holds: a crew member, or a session that is still open. A seed whose agent's
/// session closed is up for another hand-off.
fn holder<'a>(state: &State, seed: &'a Seed) -> Option<&'a PartyView> {
    let tender = seed.tender.as_ref()?;
    let holds = tender.r#ref.starts_with("member:")
        || tender
            .session_id
            .as_ref()
            .is_some_and(|id| state.facts.sessions.iter().any(|s| &s.id == id));
    holds.then_some(tender)
}

/// The open asks the fix seed's agent put to the user.
fn asks<'a>(state: &'a State, seed: &str) -> impl Iterator<Item = &'a Ask> {
    state
        .facts
        .asks
        .iter()
        .filter(move |ask| ask.seed_id.as_deref() == Some(seed) && ask.reply.is_none())
}

/// The open ask of the fix seed's agent that names `path`, which shows on its row.
pub(super) fn ask_on<'a>(state: &'a State, path: &HomePath) -> Option<&'a Ask> {
    let seed = seed(state)?;
    asks(state, &seed.id).find(|ask| names(ask, &path.path))
}

/// Whether the ask concerns `path`: the fix seed tells its agent to put the path in the ask's subject.
fn names(ask: &Ask, path: &str) -> bool {
    ask.subject.contains(path)
}

/// An ask's line on a row: who asked, and what.
pub(super) fn asked(key: &str, tender: &str, ask: &Ask, t: &Tokens) -> El {
    words(
        format!("{tender} asked you: {}", ask.subject),
        Type::Small,
        t.accent,
    )
    .key(format!("{key}.asked"))
    .wrap()
}

/// Answer on a row or on the agent's line: the Asks sheet on that ask.
pub(super) fn answer(key: String, ask: &Ask, t: &Tokens) -> El {
    let id = ask.id.clone();
    Button::new("Answer")
        .size(Size::Compact)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| crate::asks::show(state, Some(&id), tx))
        .build(t)
        .key(key)
        .into()
}

/// Who works on the fix seed, for its line and its asks.
pub(super) fn tender(seed: &Seed) -> String {
    seed.tender
        .as_ref()
        .map_or_else(|| "Nobody".to_owned(), |tender| tender.name.clone())
}

/// The agent's line over the list while a tended fix seed is open: who fixes the paths, the seed, the agent's pulse,
/// the asks no row names, and Open to go to the agent.
pub(super) fn line(state: &State, key: &str, rows: &[HomePath], t: &Tokens) -> Option<El> {
    let seed = seed(state)?;
    let tender = holder(state, seed)?;
    let key = format!("{key}.fix.agent");
    let head = attn_ui::blocks::Inline::tight()
        .w_full()
        .child(
            words(
                format!("{} is fixing these", tender.name),
                Type::Body,
                t.text_primary,
            )
            .key(format!("{key}.who")),
        )
        .child(
            words(seed.step_slug.clone(), Type::Mono, t.text_tertiary).key(format!("{key}.seed")),
        );
    let pulse = seed
        .pulse
        .as_ref()
        .filter(|p| !p.trim().is_empty())
        .map(|pulse| {
            words(format!("“{pulse}”"), Type::Small, t.text_secondary)
                .key(format!("{key}.pulse"))
                .wrap()
        });
    let elsewhere: Vec<&Ask> = asks(state, &seed.id)
        .filter(|ask| !rows.iter().any(|row| names(ask, &row.path)))
        .collect();
    let asked = elsewhere.into_iter().enumerate().map(|(i, ask)| {
        let line = format!("{key}.ask.{i}");
        attn_ui::blocks::Inline::loose()
            .w_full()
            .child(asked(&line, &tender.name, ask, t))
            .child(answer(format!("{line}.answer"), ask, t))
    });
    let open = tender.session_id.clone().map(|session| {
        let name = tender.name.clone();
        Button::new(format!("Open {name}"))
            .size(Size::Compact)
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                super::super::close(state, tx);
                crate::sidebar::open_agent(state, &session, tx);
            })
            .build(t)
            .key(format!("{key}.open"))
            .into()
    });
    let said = attn_ui::blocks::Stack::tight()
        .grow(1.0)
        .min_w(0.0)
        .child(head)
        .children(pulse)
        .children(asked);
    Some(
        attn_ui::blocks::Inline::loose()
            .w_full()
            .key(key)
            .role("status")
            .child(said)
            .children(open),
    )
}

/// Fix with an agent, under the list: opens the menu of agents to hand the list to. It shows while no one works on
/// the fix seed.
pub(super) fn trigger(state: &State, key: &str, disabled: bool, t: &Tokens) -> Option<El> {
    if seed(state).is_some_and(|seed| holder(state, seed).is_some()) {
        return None;
    }
    let trigger = format!("{key}.fix.agent.choose");
    let anchor = trigger.clone();
    Some(
        Button::new("Fix with an agent…")
            .size(Size::Compact)
            .disabled(disabled)
            .on_press(move |state: &mut State| {
                let page = super::panel(state);
                page.fixer.open = Some(anchor.clone());
                page.command_error = None;
            })
            .build(t)
            .key(trigger)
            .into(),
    )
}

/// The crew members of the selected profile who could take the list.
fn members(state: &State) -> impl Iterator<Item = &CrewMember> {
    let profile = &state.facts.profiles.selected;
    state
        .facts
        .crew
        .iter()
        .filter(move |m| &m.profile_id == profile && !m.retired)
}

/// Why a member can't take the list: it is closed and its own home or launch folder is on it.
fn cant_start(member: &CrewMember, paths: &[HomePath]) -> bool {
    member.binding_session.is_none()
        && paths.iter().any(|p| {
            p.record == "crew" && p.id == member.id && (p.field == "home_dir" || p.field == "cwd")
        })
}

/// The menu of agents, over the settings dialog while it is open: a new agent on the home, then each crew member.
pub(crate) fn overlay(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let Some(anchor) = &state.window.settings.machines.fixer.open else {
        return;
    };
    let paths = super::home_paths(state);
    let home = super::home_name(state);
    let mut menu = attn_ui::system::row_menu(MENU)
        .min_width(280.0)
        .label("Fix with an agent")
        .open(true)
        .on_close(|state: &mut State| super::panel(state).fixer.open = None)
        .anchor(anchor.clone())
        .item(
            MenuItem::new("New agent")
                .key(format!("{MENU}.new"))
                .description(format!("Starts on {home} with this list"))
                .on_select_tx(|state: &mut State, tx: &mut Tx| hand_off(state, None, tx)),
        );
    let mut crew = members(state).peekable();
    if crew.peek().is_some() {
        menu = menu.separator();
    }
    for member in crew {
        let blocked = cant_start(member, paths);
        let said = match (member.binding_session.is_some(), blocked) {
            (true, _) => "In session",
            (false, false) => "Closed · starts with this list",
            (false, true) => "Can’t start until its folder is fixed",
        };
        let id = member.id.clone();
        menu = menu.item(
            MenuItem::new(member.name.clone())
                .key(format!("{MENU}.member.{}", member.id))
                .description(said)
                .disabled(blocked)
                .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                    hand_off(state, Some(id.clone()), tx)
                }),
        );
    }
    menu.build(attn_ui::kit(t), layers);
}

/// Asks the home to hand the list to `member`, or to a new agent; the list names the seed once the home pushes it.
fn hand_off(state: &mut State, member: Option<String>, tx: &mut Tx) {
    super::panel(state).fixer.open = None;
    state.ask(
        |request_id| HomeFixMessage {
            request_id,
            member,
            ..HomeFixMessage::new()
        },
        |state, answer, _| {
            if let Err(why) = answer.outcome() {
                super::panel(state).command_error = Some(why);
            }
        },
        tx,
    );
}
