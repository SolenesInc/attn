use std::collections::{HashMap, HashSet};

use attn_ui::Tokens;
use attn_ui::blocks::{
    BADGE_OVERHANG, DesktopChip, DesktopMark, Inline, MoreDesktops, PillPart, Rail, RunsChip,
    WaitingPill, chip_strip, waiting_dot,
};
use attn_ui::system::{self, GroupHead, IconSize, Type, words};
use rune::{El, Tx};
use rune_kit::ScrollBar;

use super::bar_peek::{Anchor, Peek};
use super::model::{desktop_number, desktop_title, ordered_desktops};
use super::open_desktop;
use super::queue::Bands;
use crate::State;

use super::crowding::{Contents, DesktopWidths, GivenUp, Part};
use crate::shell::View;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Chip {
    pub desktop: String,
    pub slot: Option<i64>,
    pub number: i64,
    pub title: String,
    pub current: bool,
    pub selected: bool,
    pub empty: bool,
    pub keys: Option<String>,
    pub waiting: usize,
    pub asks: bool,
}

pub struct Extras {
    pub count: usize,
    pub waiting: usize,
    pub selected: bool,
    pub crowded: bool,
}

pub fn chips<'a>(state: &'a State, waiting_on: impl IntoIterator<Item = &'a str>) -> Vec<Chip> {
    let facts = &state.facts;
    let selected = facts.current_desktop().map(|d| d.id.clone());
    let home = state.window.view != View::Desktop;
    let mut waiting: HashMap<&str, usize> = HashMap::new();
    for desktop in waiting_on {
        *waiting.entry(desktop).or_default() += 1;
    }
    let open_asks = crate::asks::OpenAsks::of(facts);
    ordered_desktops(&facts.desktops)
        .into_iter()
        .map(|d| {
            let slot = d.shortcut_slot.filter(|s| *s > 0);
            let is_selected = selected.as_deref() == Some(d.id.as_str());
            Chip {
                desktop: d.id.clone(),
                slot,
                number: desktop_number(d, &facts.desktops),
                title: desktop_title(d, &facts.desktops),
                current: is_selected && !home,
                selected: is_selected,
                empty: crate::desktop::holds_nothing(d),
                keys: slot
                    .and_then(crate::Action::desktop_select)
                    .and_then(|a| crate::palette::label_of(state, &a)),
                waiting: waiting.get(d.id.as_str()).copied().unwrap_or(0),
                asks: d.panes.iter().any(|p| {
                    facts
                        .sessions
                        .iter()
                        .find(|s| s.id == p.session_id)
                        .is_some_and(|s| open_asks.of_session(s).next().is_some())
                }),
            }
        })
        .collect()
}

fn visible_user_chips<'a>(
    state: &'a State,
    waiting_on: impl IntoIterator<Item = &'a str>,
) -> Vec<Chip> {
    let facts = &state.facts;
    let listing = super::model::Listing::of(facts);
    let desktop_by_id: HashMap<&str, &attn_client::Desktop> =
        facts.desktops.iter().map(|d| (d.id.as_str(), d)).collect();
    chips(state, waiting_on)
        .into_iter()
        .filter(|c| {
            (desktop_by_id.get(c.desktop.as_str())).is_none_or(|d| listing.lists(d, c.current))
        })
        .collect()
}

fn slotted(chips: &[Chip], crowded: bool) -> (Vec<&Chip>, Extras) {
    let (mut slotted, rest): (Vec<&Chip>, Vec<&Chip>) = chips
        .iter()
        .partition(|c| c.slot.is_some() && (!crowded || c.selected));
    slotted.sort_by_key(|c| c.slot);
    let extras = Extras {
        count: rest.len(),
        waiting: rest.iter().map(|c| c.waiting).sum(),
        selected: rest.iter().any(|c| c.selected),
        crowded,
    };
    (slotted, extras)
}

fn drop_on(state: &State, desktop: &str) -> Option<DesktopMark> {
    state.window.desk.drag.as_ref()?.desktop_mark(desktop)
}

fn overview(state: &mut State, tx: &mut Tx) {
    crate::dispatch(state, crate::Action::DesktopOverview, tx);
}

fn desktop_chip(chip: &Chip, bar: bool, drop: Option<DesktopMark>, t: &Tokens) -> El {
    let desktop = chip.desktop.clone();
    let slot = chip.slot.unwrap_or_default();
    let strip = if bar { "queue-bar" } else { "queue" };
    DesktopChip {
        key: format!("{strip}.desktop.{slot}"),
        name: &chip.title,
        slot,
        current: chip.selected,
        home: chip.selected && !chip.current,
        empty: chip.empty,
        waiting: chip.waiting,
        asks: chip.asks,
        keys: chip.keys.as_deref(),
        drop,
        bar,
    }
    .build(t)
    .on_press(move |state: &mut State, tx: &mut Tx| open_desktop(state, &desktop, tx))
}

fn extras_chip(extras: &Extras, bar: bool, t: &Tokens) -> Option<El> {
    let strip = if bar { "queue-bar" } else { "queue" };
    (extras.count > 0).then(|| {
        MoreDesktops {
            key: format!("{strip}.desktop-extras"),
            count: extras.count,
            current: extras.selected,
            waiting: extras.waiting,
            crowded: extras.crowded,
            bar,
        }
        .build(t)
        .on_press(overview)
    })
}

pub(crate) fn desktop_strip(state: &State, bands: &Bands<'_>, t: &Tokens) -> El {
    let current = state
        .facts
        .current_desktop()
        .map(|d| desktop_title(d, &state.facts.desktops))
        .unwrap_or_default();
    let user_chips = visible_user_chips(state, turns_on(bands));
    let (chips, extras) = slotted(&user_chips, false);
    let overview_keys = crate::palette::label_of(state, &crate::Action::DesktopOverview);
    let chips = (chips.iter())
        .map(|c| desktop_chip(c, false, drop_on(state, &c.desktop), t))
        .chain(extras_chip(&extras, false, t))
        .collect();
    let head = GroupHead::new("queue.desktop-current", current.clone())
        .name(current)
        .action(
            "queue.strip.overview",
            "overview",
            "Desktop overview",
            overview,
        )
        .action_keys(overview_keys);
    chip_strip("queue.strip", "queue.desktops", "Desktops", chips, head, t)
}

fn turns_on<'a>(bands: &Bands<'a>) -> Vec<&'a str> {
    bands
        .turns
        .iter()
        .filter(|r| !r.offline)
        .filter_map(|r| r.desktop)
        .collect()
}

fn waiting_on(state: &State) -> Vec<&str> {
    let facts = &state.facts;
    let automations = super::queue::automation_bands(facts, state.window.now_ms);
    let waiting: HashSet<&str> = super::queue::wanting(facts)
        .into_iter()
        .chain(
            automations
                .turns
                .iter()
                .filter(|row| !row.offline)
                .map(|row| row.session),
        )
        .map(|s| s.id.as_str())
        .collect();
    state
        .facts
        .desktops
        .iter()
        .flat_map(|d| {
            d.panes
                .iter()
                .filter(|p| waiting.contains(p.session_id.as_str()))
                .map(|_| d.id.as_str())
        })
        .collect()
}

/// How long the rail holds its entrance, so the sidebar it replaces never shows through it:
/// by then Rune's default exit, `SETTLE_EXIT` critically damped over 0.24 s, has faded the
/// sidebar to 0.7 %.
const SIDEBAR_EXIT_FADED: f32 = 0.27;

pub(crate) fn rail(state: &State, t: &Tokens) -> El {
    let facts = &state.facts;
    let by_id: HashMap<&str, &attn_protocol::Session> =
        facts.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    let chips = visible_user_chips(state, waiting_on(state));
    let automations_chip = rail_automations_chip(state, &by_id, t);
    let home = crate::home::shown(state);
    let home_button =
        system::icon_button("rail.home", "Home", &attn_ui::icon::HOME, IconSize::Regular)
            .selected(home)
            .ink(if home { t.text_primary } else { t.text_dimmed })
            .on_press(|state: &mut State, tx: &mut Tx| crate::home::go(state, false, tx))
            .build(t);
    Rail::column()
        .key("rail")
        .enter_delay(SIDEBAR_EXIT_FADED)
        .paint_order(super::UNDER_THE_SIDEBAR)
        .role("navigation")
        .label("Rail")
        .h_full()
        .fill(t.bg_panel)
        .border_sides(
            [
                0.0,
                super::line_against_tiles(crate::desktop::shows_islands(state)),
                0.0,
                0.0,
            ],
            t.border,
        )
        .child(El::from(home_button).a11y_value(if home { "current" } else { "" }))
        .child(Rail::rule(t))
        .child(
            Rail::column()
                .key("rail.desktops")
                .role("group")
                .label("Desktops")
                .grow(1.0)
                .min_h(0.0)
                .items_center()
                .scroll(rune::ScrollSpec {
                    stick_bottom: false,
                })
                .children(chips.iter().map(|c| rail_chip(c, t)))
                .scroll_bar_styled(attn_ui::scroll_bar(t)),
        )
        .children(automations_chip.map(|chip| {
            Rail::column()
                .items_center()
                .child(Rail::rule(t))
                .child(chip)
        }))
}

fn rail_automations_chip(
    state: &State,
    by_id: &HashMap<&str, &attn_protocol::Session>,
    t: &Tokens,
) -> Option<El> {
    let facts = &state.facts;
    let home = state.window.view == View::Home;
    let current_id = facts.current_desktop().map(|d| d.id.as_str());
    let mut runs = 0usize;
    let mut needing = 0usize;
    let mut current = false;
    let mut seen: HashSet<&str> = HashSet::new();
    for desktop in ordered_desktops(&facts.desktops) {
        if !super::model::is_automation_desktop(desktop, by_id) {
            continue;
        }
        if !home && current_id == Some(desktop.id.as_str()) {
            current = true;
        }
        for pane in &desktop.panes {
            let Some(session) = by_id.get(pane.session_id.as_str()).copied() else {
                continue;
            };
            if !seen.insert(session.id.as_str()) {
                continue;
            }
            runs += 1;
            if crate::automations::runs::needs_you(session, facts, state.window.now_ms) {
                needing += 1;
            }
        }
    }
    if runs == 0 {
        return None;
    }
    let ink = if current {
        t.text_primary
    } else {
        t.text_tertiary
    };
    let face = if current {
        system::chip_edge(words(attn_ui::glyph::BOLT, Type::Tag, ink), t)
            .fill(t.bg_selected)
            .border(1.0, t.border_hover)
    } else {
        system::tonal_chip(words(attn_ui::glyph::BOLT, Type::Tag, ink), t)
    }
    .children((needing > 0).then(|| waiting_dot(t)));
    let runs_word = if runs == 1 {
        "1 run".to_owned()
    } else {
        format!("{runs} runs")
    };
    let label = if needing > 0 {
        format!(
            "Automations · {runs_word}, {needing} {} you",
            if needing == 1 { "needs" } else { "need" }
        )
    } else {
        format!("Automations · {runs_word}")
    };
    Some(
        system::chip_button(
            "rail.automations",
            label.clone(),
            face,
            false,
            system::Size::Small,
            t,
        )
        .help(label)
        .a11y_value(if current { "current" } else { "" })
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if needing > 0 {
                crate::automations::runs::open_oldest(state, tx);
            } else {
                crate::automations::toggle(state, tx);
            }
        }),
    )
}

fn rail_chip(chip: &Chip, t: &Tokens) -> El {
    let desktop = chip.desktop.clone();
    DesktopChip {
        key: format!("rail.desktop.{}", chip.number),
        name: &chip.title,
        slot: chip.number,
        current: chip.current,
        home: false,
        empty: chip.empty,
        waiting: chip.waiting,
        asks: chip.asks,
        keys: chip.keys.as_deref(),
        drop: None,
        bar: false,
    }
    .build(t)
    .on_press(move |state: &mut State, tx: &mut Tx| open_desktop(state, &desktop, tx))
}

pub(super) fn queue_bar(state: &State, bands: &Bands<'_>, shelf: El, t: &Tokens) -> (El, GivenUp) {
    let owed = bands.owed();
    let crumbs: Vec<String> = bands
        .turns
        .iter()
        .take(3)
        .map(|r| super::model::display_name(r.session, &state.facts.harnesses))
        .collect();
    let more = bands.turns.len().saturating_sub(crumbs.len());
    let user_chips = visible_user_chips(state, turns_on(bands));
    let (full_chips, full_extras) = slotted(&user_chips, false);
    let (gathered_chips, gathered_extras) = slotted(&user_chips, true);
    let full = desktops_width(&full_chips, &full_extras);
    let gathered = desktops_width(&gathered_chips, &gathered_extras);
    let held = Contents::new(state, Some(DesktopWidths { full, gathered }));
    let given_up = super::crowding::given_up(state, &held);
    let pill = WaitingPill {
        key: super::bar_peek::PILL.into(),
        waiting: owed.0,
        unreachable: owed.1,
        names: &crumbs,
        more,
        trail: given_up < GivenUp::Crumbs,
        words: given_up < GivenUp::PillWord,
    }
    .build(
        |state: &mut State, tx: &mut Tx| Peek::Waiting.press(state, tx),
        |part, el| {
            let part = match part {
                PillPart::Trail => Part::Trail,
                PillPart::Caret => Part::Caret,
            };
            super::crowding::part(state, el, part)
        },
        t,
    )
    .on_hover_change(|state: &mut State, inside, _: &mut Tx| {
        super::bar_peek::hovered(state, Anchor::own(Peek::Waiting), inside)
    });
    let crowded = given_up >= GivenUp::Desktops;
    let bar = Inline::joined()
        .key("queue-bar")
        .role("group")
        .label("Queue bar")
        .h_full()
        .child(pill)
        .children(
            (given_up < GivenUp::Strip)
                .then(|| crate::notifications::bar_notice(&state.facts.notifications, t))
                .flatten()
                .map(|strip| super::crowding::part(state, strip, Part::Strip)),
        )
        .children(
            (given_up < GivenUp::Shelf).then(|| super::crowding::part(state, shelf, Part::Shelf)),
        )
        .children(
            (!crowded)
                .then(|| runs_chip(state, t))
                .flatten()
                .map(|runs| super::crowding::part(state, runs, Part::Runs)),
        )
        .children((given_up < GivenUp::Chips).then(|| {
            let (chips, extras) = if crowded {
                (gathered_chips, gathered_extras)
            } else {
                (full_chips, full_extras)
            };
            super::crowding::part(state, desktops(state, chips, extras, t), Part::Chips)
        }));
    (
        super::crowding::filled(state, bar, held, given_up),
        given_up,
    )
}

fn desktops(state: &State, chips: Vec<&Chip>, extras: Extras, t: &Tokens) -> El {
    Inline::joined()
        .key("queue-bar.desktops")
        .role("group")
        .label("Desktops")
        .h_full()
        .children(chips.into_iter().map(|c| {
            let drop = drop_on(state, &c.desktop);
            desktop_chip(c, true, drop, t)
        }))
        .children(extras_chip(&extras, true, t))
        .child(rune::el().w(BADGE_OVERHANG))
}

fn desktops_width(chips: &[&Chip], extras: &Extras) -> f32 {
    let size = system::Size::Compact;
    let total: f32 = chips
        .iter()
        .map(|c| system::chip_width(&c.slot.unwrap_or_default().to_string(), size))
        .chain((extras.count > 0).then(|| system::chip_width(&format!("+{}", extras.count), size)))
        .sum();
    let gaps = chips.len() + usize::from(extras.count > 0);
    total + BADGE_OVERHANG + Inline::joined_gap() * gaps as f32
}

fn runs_chip(state: &State, t: &Tokens) -> Option<El> {
    let groups = crate::automations::runs::on_desktops(&state.facts, state.window.now_ms);
    let keys = (state.keymap)
        .binding(&crate::Action::SessionNextRun)
        .map(|b| state.keymap.label(b));
    let chip = RunsChip {
        key: super::bar_peek::RUNS.into(),
        automations: groups.len(),
        runs: groups.iter().map(|g| g.runs.len()).sum(),
        needing: groups.iter().map(|g| g.needing_you.len()).sum(),
        opens_oldest: true,
        keys: keys.as_deref(),
    }
    .build(
        |state: &mut State, tx: &mut Tx| Peek::Runs.press(state, tx),
        t,
    )?;
    Some(
        chip.on_hover_change(|state: &mut State, inside, _: &mut Tx| {
            super::bar_peek::hovered(state, Anchor::own(Peek::Runs), inside)
        }),
    )
}
