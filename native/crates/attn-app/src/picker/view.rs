use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Stack};
use attn_ui::finder;
use attn_ui::system::{IconSize, ListRow, Segment, Segmented, Type, icon, words};
use rune::{El, IconSource, Tx, col, el};

use super::{Offer, Runs, Which, agents};
use crate::State;
use crate::launcher::other::{Aim, Words};
use crate::launcher::{Launcher, board, note};

pub(crate) fn dialog(state: &State, t: &Tokens) -> Vec<El> {
    let Some(launcher) = state.window.launching.dialog.as_ref() else {
        return Vec::new();
    };
    let frame = crate::launcher::framed(state, launcher, t)
        .key("new-session")
        .role("dialog")
        .label("New agent")
        .on_escape(crate::launcher::escape)
        .modal_tx(true, crate::launcher::dismiss);
    vec![
        attn_ui::Backdrop::modal(t).draw("new-session.scrim"),
        finder::placed(frame, crate::launcher::size(launcher)).key("new-session.layer"),
    ]
}

pub(crate) fn inline(state: &State, t: &Tokens) -> Option<El> {
    let launching = &state.window.launching;
    if launching.shown_starting().is_some() {
        return Some(col().w_full().h_full());
    }
    let frame = crate::launcher::framed(state, launching.shown_inline()?, t);
    Some(
        col()
            .key("launcher.area")
            .w_full()
            .h_full()
            .items_center()
            .child(el().h(EMPTY_DESKTOP_DROP * crate::shell::TITLE_BAR_HEIGHT))
            .child(el().h_frac(EMPTY_DESKTOP_DROP))
            .child(finder::on_page(
                frame.key("launcher").role("group").label("New agent"),
            )),
    )
}

/// How far down the window an empty desktop's launcher starts, as a share of the window's
/// height. The desktop starts under the title bar, so the title bar's share comes first and the
/// desktop's share follows.
const EMPTY_DESKTOP_DROP: f32 = 0.12;

struct AgentOption {
    agent: String,
    label: String,
    selectable: bool,
    chosen: bool,
    key: Option<String>,
    checking: bool,
    absent: bool,
    title: Option<String>,
}

fn agent_options(state: &State, launcher: &Launcher, offer: &Offer) -> Vec<AgentOption> {
    let agents = &offer.agents;
    let current = launcher.choice.agent_among(state, agents);
    let home = crate::machine::Machines::of(&state.facts).home_place();
    (agents.listed(state.facts.harnesses_loaded).into_iter())
        .enumerate()
        .map(|(n, agent)| {
            let label = agents::named(&state.facts.harnesses, &agent);
            let availability = agents.of(&agent);
            let selectable = availability != agents::Availability::Unavailable;
            let absent = offer
                .missing
                .as_ref()
                .filter(|(_, lacking)| lacking.contains(&agent))
                .map(|(machine, _)| machine);
            let checking = availability == agents::Availability::Checking
                && !offer.outpost
                && absent.is_none();
            let title = if !selectable {
                Some(format!("{label} is not available on {home}"))
            } else if let Some(machine) = absent {
                Some(format!("{label} is not installed on {machine}"))
            } else {
                checking.then(|| format!("Checking for {label} on {home}"))
            };
            AgentOption {
                chosen: launcher.other.is_none() && current == agent,
                key: (selectable && n < 9).then(|| (n + 1).to_string()),
                agent,
                label,
                selectable,
                checking,
                absent: absent.is_some(),
                title,
            }
        })
        .collect()
}

pub(crate) struct Yolo {
    pub(crate) on: bool,
    /// Why the switch does not move, where it does not.
    pub(crate) locked: Option<String>,
}

pub(crate) fn yolo(state: &State, launcher: &Launcher) -> Yolo {
    let agent = launcher.agent(state);
    let choice = &launcher.choice;
    let name = agents::named(&state.facts.harnesses, &agent);
    let (on, locked) = match choice.yolo_for(state, &agent) {
        Some(on) => (on, None),
        None if agent.is_empty() => (choice.yolo, Some(agents::choose_one())),
        None if agent != agents::TERMINAL && choice.runs(state) == Runs::Chat => (
            true,
            Some(format!("{name} always runs everything without asking.")),
        ),
        None => (false, Some(format!("{name} has no YOLO mode."))),
    };
    Yolo { on, locked }
}

/// Who runs what the launcher starts: CLI or chat, the harness, and whether it asks first.
pub(crate) fn rail(state: &State, launcher: &Launcher, t: &Tokens) -> El {
    let w = launcher.which.key();
    let starts_an_agent = launcher.starts_an_agent(state);
    finder::rail(
        t,
        format!("{w}.agents"),
        runs_switch(state, launcher, starts_an_agent, t),
        harnesses(state, launcher, t),
        starts_an_agent.then(|| yolo_control(launcher.which, yolo(state, launcher), t)),
    )
}

fn runs_switch(
    state: &State,
    launcher: &Launcher,
    starts_an_agent: bool,
    t: &Tokens,
) -> Option<El> {
    let which = launcher.which;
    let shown = launcher.choice.shown(state);
    if shown.len() < 2 {
        return None;
    }
    let now = launcher.choice.runs(state);
    let w = which.key();
    let segment = |runs: Runs| {
        Segment::new(format!("{w}.runs.{}", runs.kind()), runs.name())
            .leading(match runs {
                Runs::Cli => crate::harness::logo::shell(),
                Runs::Chat => crate::harness::logo::chat(),
            })
            .chosen(starts_an_agent && runs == now)
            .shortcut(spoken("alt+c"))
            .on_press(move |state: &mut State, _: &mut Tx| super::switch_to(state, which, runs))
    };
    let switch = Segmented::new(format!("{w}.runs"), "Start a CLI or a chat")
        .without_tab_stops()
        .options(shown.into_iter().map(segment))
        .build(t);
    Some(Inline::loose().child(El::from(switch)).child(keys_of(
        "alt+c",
        format!("{w}.runs.keys"),
        t,
    )))
}

fn harnesses(state: &State, launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    let w = which.key();
    let options = agent_options(state, launcher, &launcher.offer(state));
    let needed =
        launcher.choice.asked && launcher.other.is_none() && !options.iter().any(|o| o.chosen);
    let agents = options.len();
    let others: Vec<El> = [terminal_row(state, launcher, t), note_row(launcher, t)]
        .into_iter()
        .chain(board::is_offered(&state.facts).then(|| board_row(launcher, t)))
        .chain(super::offers_browser(state).then(|| browser_row(launcher, t)))
        .collect();
    let n = agents + others.len();
    let others =
        (others.into_iter().enumerate()).map(|(i, row)| row.position_in_set(agents + i + 1, n));
    let row = |(i, option): (usize, AgentOption)| {
        let key = format!("{w}.agent.{}", option.agent);
        let picked = option.agent.clone();
        let ink = if option.absent {
            t.text_tertiary
        } else {
            t.text_primary
        };
        let mark = crate::harness::logo::of(state, &option.agent);
        let drawn = mark.name().to_owned();
        let name = words(option.label.clone(), Type::Body, ink)
            .single_line()
            .truncate()
            .shrink();
        let name = if option.absent {
            name.strike(0, option.label.len(), None)
        } else {
            name
        };
        let mut row = ListRow::new(key.clone(), option.label)
            .role("radio")
            .checked(option.chosen)
            .unfocusable()
            .chosen(option.chosen)
            .disabled(!option.selectable)
            .lead(
                icon(mark, IconSize::Regular, ink)
                    .key(format!("{key}.mark"))
                    .test_id(drawn)
                    .a11y_hidden(),
            )
            .title_el(name)
            .on_press(move |state: &mut State, _: &mut Tx| {
                super::choose_agent(state, which, &picked)
            });
        if option.checking {
            row = row.aside(
                words("…", Type::Small, t.text_tertiary)
                    .key(format!("{key}.checking"))
                    .role("img")
                    .label("checking"),
            );
        }
        if let Some(title) = option.title {
            row = row.help(title.clone()).description(title);
        }
        let keys = option.key.map(|n| spoken(&format!("alt+{n}")));
        let row = row.keys(keys.clone(), t).build(t).position_in_set(i + 1, n);
        match keys {
            Some(keys) => row.shortcut_hint(keys),
            None => row,
        }
    };
    Stack::tight()
        .w_full()
        .children(needed.then(|| {
            words(agents::choose_one(), Type::Small, t.accent)
                .key(format!("{w}.agents.needed"))
                .role("status")
                .label(agents::choose_one())
                .wrap()
        }))
        .children(catalog_note(state, which, t))
        .child(
            col()
                .w_full()
                .role("radiogroup")
                .label("Session agent")
                .children(options.into_iter().enumerate().map(row))
                .child(finder::rail_rule(t))
                .children(others),
        )
}

const TERMINAL_ROW: &str = "terminal";
const BROWSER_ROW: &str = "browser";

fn other_key(which: Which, row: &str) -> String {
    format!("{}.kind.{row}", which.key())
}

pub(crate) fn chosen_key(state: &State, launcher: &Launcher) -> String {
    if let Some(other) = &launcher.other {
        return other_key(launcher.which, other.words().key);
    }
    match launcher.agent(state).as_str() {
        agents::TERMINAL => other_key(launcher.which, TERMINAL_ROW),
        agent => format!("{}.agent.{agent}", launcher.which.key()),
    }
}

fn terminal_row(state: &State, launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    let chosen = launcher.other.is_none() && launcher.agent(state) == agents::TERMINAL;
    other_row(
        other_key(which, TERMINAL_ROW),
        "Terminal",
        crate::harness::logo::shell(),
        "alt+t",
        chosen,
        t,
    )
    .on_press(move |state: &mut State, _: &mut Tx| {
        super::choose_agent(state, which, agents::TERMINAL)
    })
}

fn note_row(launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    thing_row(launcher, &note::WORDS, "Note", "alt+n", t)
        .on_press(move |state: &mut State, tx: &mut Tx| note::enter(state, which, Aim::New, tx))
}

fn board_row(launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    thing_row(launcher, &board::WORDS, "Board", "alt+b", t)
        .on_press(move |state: &mut State, tx: &mut Tx| board::enter(state, which, Aim::New, tx))
}

fn thing_row(launcher: &Launcher, words: &Words, label: &str, chord: &str, t: &Tokens) -> El {
    let chosen = (launcher.other.as_ref()).is_some_and(|other| other.words().key == words.key);
    let key = other_key(launcher.which, words.key);
    other_row(key, label, words.mark.into(), chord, chosen, t)
}

fn browser_row(launcher: &Launcher, t: &Tokens) -> El {
    let which = launcher.which;
    let key = other_key(which, BROWSER_ROW);
    let mark = (&attn_ui::icon::BROWSER).into();
    other_row(key, "Browser page", mark, "alt+p", false, t)
        .on_press(move |state: &mut State, tx: &mut Tx| super::open_browser(state, which, tx))
}

fn other_row(
    key: String,
    label: &str,
    mark: IconSource,
    chord: &str,
    chosen: bool,
    t: &Tokens,
) -> El {
    ListRow::new(key, label.to_owned())
        .role("radio")
        .checked(chosen)
        .unfocusable()
        .chosen(chosen)
        .lead(icon(mark, IconSize::Regular, t.text_primary).a11y_hidden())
        .title_el(words(label.to_owned(), Type::Body, t.text_primary).single_line())
        .keys(Some(spoken(chord)), t)
        .build(t)
        .shortcut_hint(spoken(chord))
}

fn yolo_control(which: Which, yolo: Yolo, t: &Tokens) -> El {
    let w = which.key();
    let locked = yolo.locked.is_some();
    let switch = El::from(attn_ui::system::switch(
        format!("{w}.yolo"),
        "YOLO",
        yolo.on,
        attn_ui::system::Beside::Label,
        locked,
        t,
        move |state: &mut State, _: &mut Tx| super::toggle_yolo(state, which),
    ))
    .focusable(false)
    .shortcut_hint(spoken("alt+q"));
    let switch = match yolo.locked {
        Some(why) => switch.description(why.clone()).help(why),
        None => switch,
    };
    Inline::loose()
        .child(switch)
        .children((!locked).then(|| keys_of("alt+q", format!("{w}.yolo.keys"), t)))
}

fn keys_of(spec: &str, key: String, t: &Tokens) -> El {
    words(spoken(spec), Type::Mono, t.text_muted)
        .key(key)
        .a11y_hidden()
}

fn spoken(spec: &str) -> String {
    rune::Chord::parse(spec)
        .expect("a picker chord parses")
        .label_on(attn_ui::platform())
}

pub(crate) fn catalog_note(state: &State, which: Which, t: &Tokens) -> Option<El> {
    let w = which.key();
    (!state.facts.harnesses_loaded).then(|| {
        words("Loading harnesses…", Type::Small, t.text_tertiary)
            .key(format!("{w}.agents.loading"))
            .role("status")
    })
}

pub(crate) fn desktop_label(state: &State, desktop: Option<&String>) -> String {
    let Some(desktop) = desktop.and_then(|id| state.facts.desktops.iter().find(|d| d.id == *id))
    else {
        return "this desktop".into();
    };
    let name = desktop.name.trim();
    if !name.is_empty() {
        return name.into();
    }
    let number = match desktop.shortcut_slot {
        Some(slot) if slot > 0 => slot as usize,
        _ => {
            let extra = state
                .facts
                .desktops
                .iter()
                .filter(|d| d.shortcut_slot.is_none_or(|s| s == 0))
                .position(|d| d.id == desktop.id)
                .unwrap_or(0);
            9 + extra + 1
        }
    };
    format!("Desktop {number}")
}
