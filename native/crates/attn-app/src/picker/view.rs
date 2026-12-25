use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Stack};
use attn_ui::finder::{self, FinderSize};
use attn_ui::system::{IconSize, Segment, Segmented, Type, words};
use rune::{El, Tx, col, el};

use super::{Choice, Entry, Offer, Which, agents, numbered};
use crate::State;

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
        finder::placed(frame, FinderSize::Wide).key("new-session.layer"),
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
            .child(frame.key("launcher").role("group").label("New agent")),
    )
}

/// How far down the window an empty desktop's launcher starts, as a share of the window's
/// height. The desktop starts under the title bar, so the title bar's share comes first and the
/// desktop's share follows.
const EMPTY_DESKTOP_DROP: f32 = 0.12;

pub(crate) struct AgentOption {
    pub(crate) agent: String,
    pub(crate) label: String,
    pub(crate) selectable: bool,
    pub(crate) chosen: bool,
    pub(crate) key: Option<String>,
    pub(crate) checking: bool,
    pub(crate) absent: bool,
    pub(crate) title: Option<String>,
    pub(crate) entry: Entry,
}

pub(crate) fn agent_options(state: &State, choice: &Choice, offer: &Offer) -> Vec<AgentOption> {
    let agents = &offer.agents;
    let current = choice.agent_among(agents);
    let loaded = state.facts.harnesses_loaded;
    let numbered = numbered(agents, loaded);
    agents
        .listed(loaded)
        .into_iter()
        .map(|agent| {
            let label = agents::named(&state.facts.harnesses, &agent);
            let availability = agents.of(&agent);
            let selectable = availability != agents::Availability::Unavailable;
            let key = if !selectable {
                None
            } else if agent == agents::TERMINAL {
                Some("T".to_owned())
            } else {
                numbered
                    .iter()
                    .position(|a| *a == agent)
                    .filter(|n| *n < 9)
                    .map(|n| (n + 1).to_string())
            };
            let absent = offer
                .missing
                .as_ref()
                .filter(|(_, lacking)| lacking.contains(&agent))
                .map(|(machine, _)| machine);
            let checking = availability == agents::Availability::Checking
                && !offer.outpost
                && absent.is_none();
            let home = crate::machine::Machines::of(&state.facts).home_place();
            let title = if !selectable {
                Some(format!("{label} is not available on {home}"))
            } else if let Some(machine) = absent {
                Some(format!("{label} is not installed on {machine}"))
            } else {
                checking.then(|| format!("Checking for {label} on {home}"))
            };
            AgentOption {
                chosen: current == agent,
                entry: agents.entry(&agent),
                agent,
                label,
                selectable,
                key,
                checking,
                absent: absent.is_some(),
                title,
            }
        })
        .collect()
}

pub(crate) struct Yolo {
    pub(crate) on: bool,
    pub(crate) supported: bool,
    pub(crate) title: String,
}

pub(crate) fn yolo(state: &State, choice: &Choice, offer: &Offer) -> Yolo {
    let current = choice.agent_among(&offer.agents);
    let supported =
        crate::harness::catalog::options(&state.facts.harnesses, &current).is_some_and(|o| o.yolo);
    Yolo {
        on: choice.yolo_for(state, &current),
        supported,
        title: if supported {
            "Run the agent without asking for permission".to_owned()
        } else {
            agents::no_yolo(&state.facts.harnesses, &current)
        },
    }
}

pub(crate) fn harness_toggle(
    state: &State,
    which: Which,
    options: Vec<AgentOption>,
    asked: bool,
    t: &Tokens,
) -> El {
    let w = which.key();
    let needed = asked && !options.iter().any(|o| o.chosen);
    let legend = rune::Chord::parse("alt+t")
        .expect("the Alt chord parses")
        .keycaps_on(attn_ui::platform())
        .swap_remove(0);
    let apart = (options.iter()).any(|o| o.entry == Entry::ChatOnlyHarness);
    let (chats, clis): (Vec<_>, Vec<_>) =
        (options.into_iter()).partition(|o| apart && o.entry != Entry::Cli);
    let segment = |option: AgentOption| {
        let picked = option.agent.clone();
        let key = format!("{w}.agent.{}", option.agent);
        let chord = option
            .key
            .as_ref()
            .map(|k| spoken(&format!("alt+{}", k.to_lowercase())));
        let mark = Inline::tight()
            .children(option.key.as_ref().map(|k| {
                words(k.clone(), Type::Mono, t.text_muted)
                    .key(format!("{key}.keys"))
                    .a11y_hidden()
            }))
            .children(option.checking.then(|| {
                words("…", Type::Small, t.text_tertiary)
                    .key(format!("{key}.checking"))
                    .role("img")
                    .label("checking")
            }));
        let mut segment = Segment::new(key, option.label.clone())
            .leading(mark_of(state, &option.agent))
            .chosen(option.chosen)
            .disabled(!option.selectable)
            .missing(option.absent)
            .trailing(mark)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                super::pick_segment(state, which, &picked, tx)
            });
        if let Some(title) = option.title {
            segment = segment.help(title);
        }
        if let Some(chord) = chord {
            segment = segment.shortcut(chord);
        }
        segment
    };
    let group = |name: &str, label: &str, options: Vec<AgentOption>| {
        El::from(
            Segmented::new(format!("{w}.{name}"), label)
                .without_tab_stops()
                .needed(needed)
                .options(options.into_iter().map(segment))
                .build(t),
        )
    };
    let row = |mark: Option<rune::IconSource>, group: El| {
        Inline::loose()
            .children(mark.map(|mark| {
                attn_ui::system::icon(mark, IconSize::Regular, t.text_secondary).a11y_hidden()
            }))
            .child(words(legend.clone(), Type::Mono, t.text_muted).a11y_hidden())
            .child(group)
    };
    let rows = if apart {
        Stack::tight()
            .child(row(
                Some(crate::harness::logo::shell()),
                group("agents", "Session agent", clis),
            ))
            .child(row(
                Some(crate::harness::logo::chat()),
                group("chats", "Session agent in a chat", chats),
            ))
    } else {
        row(None, group("agents", "Session agent", clis))
    };
    Inline::loose()
        .children(catalog_note(state, which, t))
        .child(rows)
        .children(needed.then(|| {
            words(agents::choose_one(), Type::Small, t.accent)
                .key(format!("{w}.agents.needed"))
                .role("status")
                .label(agents::choose_one())
        }))
}

fn mark_of(state: &State, agent: &str) -> rune::IconSource {
    match agent {
        super::NOTE => (&attn_ui::icon::NOTEBOOK).into(),
        agents::CHAT => crate::harness::logo::chat(),
        _ => crate::harness::logo::of(state, agent),
    }
}

pub(crate) fn yolo_control(which: Which, yolo: &Yolo, keys: String, t: &Tokens) -> El {
    let switch = El::from(attn_ui::system::switch(
        format!("{}.yolo", which.key()),
        "YOLO",
        yolo.on,
        attn_ui::system::Beside::Label,
        !yolo.supported,
        t,
        move |state: &mut State, _: &mut Tx| super::toggle_yolo(state, which),
    ))
    .focusable(false)
    .description(yolo.title.clone())
    .help(yolo.title.clone());
    Inline::loose()
        .child(switch)
        .children(yolo.supported.then(|| {
            words(keys, Type::Mono, t.text_muted)
                .key(format!("{}.yolo.keys", which.key()))
                .label(spoken("alt+q"))
        }))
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
