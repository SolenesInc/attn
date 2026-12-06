//! The Machines tile, the title bar's Machines button and its card, and the health tag Settings →
//! Machines shows.

use attn_ui::Tokens;
use attn_ui::blocks::{Block, Inline, List, Notice, Popover, Reader, Room, Stack};
use attn_ui::system::{
    DotShape, DotSize, IconSize, ListRow, Tone, Type, bar_stack, dot, dot_on_line,
    drawn_icon_button, meter_of, search_field, sparkline, tag, words,
};
use rune::{Align, Color, El, Key, KeyEvent, ScrollSpec, Side, Tx, col, el, row};
use rune_kit::ScrollBar;
use rune_kit::TextInput;

use attn_protocol::Session;
use attn_ui::system::{Button, Look, Segment, Segmented, Size, glyph, icon, icon_button, marked};

use super::processes::{self, Group, Mark as Mark_, Owner, Pick, Process, Signal, Sort};
use super::{Card, Health, Machines, TileReads, Vitals};
use crate::State;
use crate::action::Action;
use crate::desktop::role_icon::Mark;
use crate::keymap::Keymap;
use crate::sidebar::model::AgentState;

pub(crate) fn ink(health: &Health, t: &Tokens) -> Color {
    match health {
        Health::Ok => t.success,
        Health::Busy | Health::Other(_) => t.accent,
        Health::Strained => t.warning,
        Health::Unreachable => t.error,
    }
}

fn tone(health: &Health) -> Tone {
    match health {
        Health::Ok => Tone::Good,
        Health::Busy | Health::Other(_) => Tone::Neutral,
        Health::Strained => Tone::Warn,
        Health::Unreachable => Tone::Bad,
    }
}

/// A machine's health as Settings → Machines tags its row.
pub(crate) fn health_tag(key: String, card: &Card, t: &Tokens) -> El {
    El::from(tag(
        key,
        card.health.word().to_owned(),
        tone(&card.health),
        t,
    ))
    .role("status")
}

/// The Machines button's key, and the slot as tall as the title bar its card hangs from.
const BUTTON: &str = "titlebar.machines";
const BUTTON_SLOT: &str = "titlebar.machines.slot";
const CARD: &str = "titlebar.machines.card";
/// The title bar's Machines button: a bar for each machine, a dim bar while it is ok and its
/// health's ink while it is not, that opens the Machines tile. One dim bar before the first
/// answer, and nothing while machine health is off.
pub(crate) fn button(state: &State, t: &Tokens) -> Option<El> {
    if !super::enabled(&state.facts) {
        return None;
    }
    let cards = &state.window.machines.cards;
    let mut bars: Vec<Option<Color>> = super::bars(cards)
        .into_iter()
        .map(|health| (*health != Health::Ok).then(|| ink(health, t)))
        .collect();
    if bars.is_empty() {
        bars.push(None);
    }
    let open = super::tile_on_screen(state);
    let button = drawn_icon_button(
        BUTTON,
        said(cards),
        move |side, rest| bar_stack(&bars, side, rest),
        IconSize::Regular,
    )
    .selected(open)
    .ink(crate::title_bar::tool_ink(open, t))
    .on_press_tx(|state: &mut State, tx: &mut Tx| {
        let machines = &mut state.window.machines;
        machines.hovered = false;
        machines.focused = false;
        super::open(state, tx);
    })
    .build(t);
    let button = El::from(button)
        .on_hover_change(|state: &mut State, inside, _: &mut Tx| {
            state.window.machines.hovered = inside;
        })
        .on_focus_change(|state: &mut State, focused, _: &mut Tx| {
            state.window.machines.focused = focused;
        });
    Some(crate::shell::title_bar_slot(BUTTON_SLOT, button))
}

/// What the Machines button says: each machine that is not ok with its health, worst first.
fn said(cards: &[Card]) -> String {
    let troubled = super::troubled(cards);
    if cards.is_empty() {
        return "Machines".to_owned();
    }
    if troubled.is_empty() {
        return "Machines: all ok".to_owned();
    }
    let named: Vec<String> = troubled
        .iter()
        .map(|c| format!("{} {}", c.name, c.health.word()))
        .collect();
    format!("Machines: {}", named.join(", "))
}

/// The card under the Machines button while the pointer is over it or it holds the keyboard:
/// each machine that is not ok with its health, worst first, or that all are ok.
pub(crate) fn card(state: &State, t: &Tokens) -> Option<El> {
    if !card_open(state) {
        return None;
    }
    let machines = &state.window.machines;
    let troubled = super::troubled(&machines.cards);
    let rows: Vec<Block> = if troubled.is_empty() {
        let said = match machines.cards.len() {
            0 => "Asking the home…".to_owned(),
            1 => format!("{} is ok", machines.cards[0].name),
            n => format!("All {n} machines are ok"),
        };
        vec![Block::custom(
            format!("{CARD}.ok"),
            words(said, Type::Small, t.text_secondary),
        )]
    } else {
        troubled
            .iter()
            .map(|card| {
                let health = ink(&card.health, t);
                Block::custom(
                    format!("{CARD}.{}", card.id),
                    Inline::joined()
                        .child(dot_on_line(health, Type::Name))
                        .child(words(card.name.clone(), Type::Name, t.text_primary))
                        .child(words(card.health.word().to_owned(), Type::Small, health)),
                )
            })
            .collect()
    };
    Some(
        Popover::new(CARD, "Machines")
            .push_all(rows)
            .shown_only()
            .build(t)
            .anchored_fit(BUTTON_SLOT, Side::Bottom, Align::End, 0.0),
    )
}

/// Whether the Machines button's card shows, so the tiles under it know they are covered.
pub(crate) fn card_open(state: &State) -> bool {
    let machines = &state.window.machines;
    (machines.hovered || machines.focused) && super::enabled(&state.facts)
}

/// The labels of the tile's chords, as the user's keymap binds them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Keys {
    kill: String,
    sort: String,
    route: String,
}

impl Keys {
    pub(crate) fn of(keymap: &Keymap) -> Keys {
        let label = |action: Action| {
            keymap
                .binding(&action)
                .map(|binding| keymap.label(binding))
                .unwrap_or_default()
        };
        Keys {
            kill: label(Action::MachinesKill),
            sort: label(Action::MachinesSort),
            route: label(Action::MachinesRoute),
        }
    }
}

pub(crate) fn tile_body(
    reads: TileReads<'_>,
    facts: &attn_client::Facts,
    keys: &Keys,
    now_ms: i64,
    t: &Tokens,
) -> El {
    let machines = reads.machines;
    let owners = Owners {
        facts,
        logos: reads.logos,
    };
    let mut page = Reader::new();
    if !super::enabled(facts) {
        page = page.push(
            Notice::info(
                "machines.off",
                "Machine health is off. Turn it on in Settings → Experimental.",
            )
            .build(t),
        );
    } else {
        if let Some(why) = &machines.refused {
            page = page.push(Notice::error("machines.refused", why.clone()).build(t));
        }
        if crate::routing::shown(facts) {
            page = page.push_all(route(facts, keys, t));
        }
        let chosen = super::chosen(machines);
        if !machines.cards.is_empty() {
            page = page.push(machine_list(machines, chosen.map(|c| c.id.as_str()), t));
        }
        page = match chosen {
            Some(card) => page.push_all(table(machines, card, keys, &owners, now_ms, t)),
            None if machines.refused.is_none() => page.push(Block::custom(
                "machines.waiting",
                words("Asking the home…", Type::Small, t.text_tertiary),
            )),
            None => page,
        };
    }
    col()
        .key("machines.scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(page.build("machines.tile", Room::Narrow, t))
        .scroll_bar_styled(attn_ui::scroll_bar(t))
}

pub(crate) const ROUTE: &str = "machines.route";

pub(crate) fn route_key(routing: &str) -> String {
    format!("{ROUTE}.{}", routing.to_lowercase())
}

/// Where new delegations go, one choice among here, auto, each machine and each group, and the
/// agents that route theirs elsewhere.
fn route(facts: &attn_client::Facts, keys: &Keys, t: &Tokens) -> Vec<Block> {
    let choices = crate::routing::choices(facts);
    let global = crate::routing::global(facts);
    let chosen = crate::routing::choice_of(&choices, &global).map(|c| c.routing.clone());
    let options = choices.into_iter().map(|choice| {
        let routing = choice.routing.clone();
        Segment::new(route_key(&choice.routing), choice.routing.clone())
            .chosen(chosen.as_deref() == Some(choice.routing.as_str()))
            .help(choice.detail)
            .shortcut(keys.route.clone())
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                super::route(state, &routing, tx);
            })
    });
    let strip = El::from(
        Segmented::new(ROUTE, "Where new delegations go")
            .options(options)
            .build(t),
    )
    .on_key(|_: &mut State, ev: &KeyEvent, tx: &mut Tx| {
        if ev.key != Key::Escape {
            return false;
        }
        tx.focus(processes::FILTER, false);
        true
    });
    let mut said =
        Inline::joined().child(words("New delegations →", Type::Small, t.text_secondary));
    if !keys.route.is_empty() {
        said = said.child(words(keys.route.clone(), Type::Small, t.text_dimmed));
    }
    let mut blocks = vec![Block::custom(
        "machines.route.strip",
        Inline::loose()
            .w_full()
            .items_center()
            .child(said)
            .child(strip),
    )];
    let elsewhere = crate::routing::elsewhere(facts);
    if !elsewhere.is_empty() {
        let count = elsewhere.len();
        let named: Vec<String> = elsewhere
            .into_iter()
            .map(|(name, routing)| format!("{name} → {routing}"))
            .collect();
        let said = format!(
            "{count} {} {} delegations elsewhere: {}",
            if count == 1 { "agent" } else { "agents" },
            if count == 1 {
                "routes its"
            } else {
                "route their"
            },
            named.join(", ")
        );
        blocks.push(Block::custom(
            "machines.route.elsewhere",
            words(said.clone(), Type::Small, t.text_tertiary)
                .label(said)
                .wrap(),
        ));
    }
    blocks
}

/// Room for a machine row's gauges: a meter, then its value in `Small` ("18.2/24", "12.3 GB"),
/// and the agents it runs ("12").
const MACHINE_METER: f32 = 44.0;
const GAUGE_VALUE: f32 = 52.0;
const AGENTS_COLUMN: f32 = 44.0;

/// Each machine on a row that reads at a glance: its health, how busy its cores are, how much
/// memory it has left, and its agents. The chosen machine's row unfolds the rest of its vitals.
fn machine_list(machines: &Machines, chosen: Option<&str>, t: &Tokens) -> Block {
    let mut list = List::new("machines.cards", "Machines")
        .listbox()
        .unruled()
        .row(machine_columns(t));
    for card in &machines.cards {
        let picked = chosen == Some(card.id.as_str());
        list = list.row(machine_row(card, picked, t));
        if picked {
            list = list.row(vitals(card, t));
        }
    }
    list.build(t)
}

fn machine_columns(t: &Tokens) -> El {
    let gauge = MACHINE_METER + GAUGE_VALUE + Inline::joined_gap();
    ListRow::new("machines.cards.columns", "Columns")
        .compact()
        .still()
        .lead(el())
        .title_el(words("Machine", Type::Small, t.text_dimmed))
        .aside(number("CPU".to_owned(), gauge, t.text_dimmed))
        .aside(number("Free memory".to_owned(), gauge, t.text_dimmed))
        .aside(number("Agents".to_owned(), AGENTS_COLUMN, t.text_dimmed))
        .asides_give_way()
        .build(t)
}

fn machine_row(card: &Card, picked: bool, t: &Tokens) -> El {
    let key = format!("machines.card.{}", card.id);
    let health = ink(&card.health, t);
    let mut line = ListRow::new(
        key.clone(),
        format!("{}, {}", card.name, card.health.word()),
    )
    .lead(dot(health, DotShape::Filled, DotSize::Small))
    .title_el(words(card.name.clone(), Type::Name, t.text_primary))
    .selected(picked)
    .asides_give_way();
    if card.health != Health::Ok {
        line = line.tag(
            words(card.health.word().to_owned(), Type::Small, health).key(format!("{key}.health")),
        );
    }
    line = match &card.vitals {
        Some(vitals) => {
            let (cpu, memory) = shares(vitals);
            let cpu_ink = if card.health == Health::Busy {
                health
            } else {
                t.text_tertiary
            };
            line.aside(gauge(
                cpu,
                cpu_ink,
                format!("{:.1}/{}", vitals.busy_cores, vitals.cores),
                t,
            ))
            .aside(gauge(
                memory,
                t.text_tertiary,
                bytes(vitals.memory_available),
                t,
            ))
        }
        None => line.aside(
            row()
                .w(2.0 * (MACHINE_METER + GAUGE_VALUE + Inline::joined_gap()))
                .child(
                    words(
                        card.reason
                            .clone()
                            .unwrap_or_else(|| "no vitals yet".to_owned()),
                        Type::Small,
                        health,
                    )
                    .key(format!("{key}.reason"))
                    .single_line()
                    .truncate(),
                ),
        ),
    };
    let agents_ink = if card.working > 0 {
        t.text_primary
    } else {
        t.text_tertiary
    };
    let id = card.id.clone();
    line.aside(number(card.live.to_string(), AGENTS_COLUMN, agents_ink))
        .on_press_tx(move |state: &mut State, _: &mut Tx| super::choose(state, &id))
        .build(t)
}

/// How busy a machine's cores are and how full its memory is, each a share of the whole.
#[allow(clippy::cast_precision_loss)]
fn shares(vitals: &Vitals) -> (f64, f64) {
    let share = |part: f64, whole: f64| {
        if whole > 0.0 {
            (part / whole).clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    (
        share(vitals.busy_cores, vitals.cores as f64),
        share(
            (vitals.memory - vitals.memory_available) as f64,
            vitals.memory as f64,
        ),
    )
}

/// A share as a short meter, then `said` in the meter's ink while it stands out.
#[allow(clippy::cast_possible_truncation)]
fn gauge(share: f64, ink: Color, said: String, t: &Tokens) -> El {
    let value = if ink == t.text_tertiary {
        t.text_secondary
    } else {
        ink
    };
    let share = share as f32;
    Inline::joined()
        .child(meter_of(
            MACHINE_METER,
            [(share, ink), (1.0 - share, t.border)],
        ))
        .child(number(said, GAUGE_VALUE, value))
}

/// What the chosen machine's row unfolds: why it is not ok, its recent CPU, its disk, its agents
/// at work, how the home reaches it, and its system.
fn vitals(card: &Card, t: &Tokens) -> El {
    let health = ink(&card.health, t);
    let mut said: Vec<El> = Vec::new();
    if let Some(reason) = &card.reason
        && card.vitals.is_some()
    {
        said.push(words(reason.clone(), Type::Small, health).key("machines.vitals.reason"));
    }
    if let Some(vitals) = &card.vitals {
        said.push(spark(card, vitals, health).key("machines.vitals.cpu"));
        if let Some((free, total)) = vitals.disk {
            said.push(small(
                format!("{} disk free of {} GB", bytes(free), whole_gigabytes(total)),
                t,
            ));
        }
    }
    said.push(small(
        format!("{} of {} agents working", card.working, card.live),
        t,
    ));
    if card.health != Health::Unreachable {
        said.push(words(card.reach.clone(), Type::Small, t.text_tertiary));
    }
    match &card.vitals {
        Some(vitals) => said.push(words(
            format!("{} · {}", vitals.os, vitals.arch),
            Type::Small,
            t.text_dimmed,
        )),
        None => said.push(words(
            "no vitals until it answers",
            Type::Small,
            t.text_tertiary,
        )),
    }
    details("machines.vitals".to_owned(), dotted(said, t), t)
}

fn small(said: String, t: &Tokens) -> El {
    words(said, Type::Small, t.text_secondary)
}

fn spark(card: &Card, vitals: &Vitals, ink: Color) -> El {
    sparkline(card.samples.iter().copied(), vitals.cores as f32, ink)
}

#[allow(clippy::cast_precision_loss)]
fn bytes(value: i64) -> String {
    let gigabytes = value as f64 / 1e9;
    if gigabytes < 10.0 {
        format!("{gigabytes:.1} GB")
    } else {
        format!("{gigabytes:.0} GB")
    }
}

#[allow(clippy::cast_precision_loss)]
fn whole_gigabytes(value: i64) -> String {
    format!("{:.0}", value as f64 / 1e9)
}

/// Room for the process table's number columns: busy cores and resident memory, each as wide as
/// its widest value in \`Small\` ("12.3", "12.3 GB").
const CORES_COLUMN: f32 = 40.0;
const MEMORY_COLUMN: f32 = 64.0;
/// Below this many busy cores a value reads as idle and steps back; at or above a whole core, or
/// a gigabyte resident, it steps forward.
const IDLE_CORES: f64 = 0.05;
const HOT_CORES: f64 = 0.95;
const HOT_MEMORY: i64 = 1_000_000_000;

/// What the process table reads to name each group's agent.
struct Owners<'a> {
    facts: &'a attn_client::Facts,
    logos: &'a crate::harness::logo::Logos,
}

impl Owners<'_> {
    fn session(&self, id: &str) -> Option<&Session> {
        self.facts.sessions.iter().find(|s| s.id == id)
    }

    fn name(&self, session: &Session) -> String {
        crate::sidebar::model::display_name(session, &self.facts.harnesses)
    }
}

/// The chosen machine's processes under its vitals: the filter and the sort, the columns, then
/// each owner's group with its totals and its processes. The picked row unfolds what it holds
/// that the row leaves out, and what acts on it.
fn table(
    machines: &Machines,
    card: &Card,
    keys: &Keys,
    owners: &Owners<'_>,
    now_ms: i64,
    t: &Tokens,
) -> Vec<Block> {
    let table = &machines.table;
    let field = El::from(search_field(
        TextInput::new(&table.filter)
            .key(processes::FILTER)
            .label(format!("Filter the processes of {}", card.name))
            .placeholder("Filter processes")
            .spellcheck(false)
            .on_edit(processes::filter)
            .on_change(processes::edited)
            .on_key(processes::field_key),
        t,
    ))
    .grow(1.0)
    .min_w(0.0);
    let sort = |sort: Sort, key: &str, name: &str| {
        Segment::new(key.to_owned(), name.to_owned())
            .chosen(table.sort == sort)
            .shortcut(keys.sort.clone())
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                processes::sort_by(state, sort, tx);
            })
    };
    let sorts = Segmented::new("machines.sort", "Sort the processes by")
        .option(sort(Sort::Cpu, "machines.sort.cpu", "CPU"))
        .option(sort(Sort::Memory, "machines.sort.memory", "Memory"))
        .build(t);
    let mut blocks = vec![Block::custom(
        "machines.find",
        Inline::loose()
            .w_full()
            .items_center()
            .child(field)
            .child(El::from(sorts)),
    )];
    if let Some(why) = &table.refused {
        blocks.push(Notice::error("machines.processes.refused", why.clone()).build(t));
    }
    let Some(listing) = &table.listing else {
        if table.refused.is_none() {
            blocks.push(Block::custom(
                "machines.processes.waiting",
                words(
                    format!("Asking {} for its processes…", card.name),
                    Type::Small,
                    t.text_tertiary,
                ),
            ));
        }
        return blocks;
    };
    let mut list = List::new("machines.processes", format!("Processes of {}", card.name))
        .listbox()
        .unruled()
        .row(columns(table.sort, t));
    for (i, group) in listing.groups.iter().enumerate() {
        if i > 0 {
            list = list.row(el().h(ListRow::group_gap()));
        }
        let picked_group = table.picked == Some(Pick::Group(group.owner.key()));
        list = list.row(group_row(group, picked_group, owners, t));
        if picked_group && let Owner::Session { id, .. } = &group.owner {
            list = list.row(agent_details(id, owners, t));
        }
        for process in &group.processes {
            let picked = table.picked == Some(Pick::Process(process.named.clone()));
            let mark = table.marks.get(&process.named);
            list = list.row(process_row(process, picked, mark, t));
            if picked {
                list = list.row(process_details(process, group, mark, keys, now_ms, t));
            }
        }
        #[allow(clippy::cast_possible_wrap)]
        let more = group.count - group.processes.len() as i64;
        if more > 0 {
            list = list.row(beside_rows(
                format!("machines.group.{}.more", group.owner.key()),
                words(format!("+ {more} more"), Type::Small, t.text_dimmed),
                t,
            ));
        }
    }
    if listing.groups.is_empty() {
        let filter = table.filter.text.trim();
        let said = if filter.is_empty() {
            "No processes".to_owned()
        } else {
            format!("No process holds “{filter}”")
        };
        list = list.empty("machines.processes.none", said, None);
    }
    blocks.push(list.build(t).map(|rows| {
        rows.on_hover_change(|state: &mut State, inside, _: &mut Tx| {
            processes::point(state, inside);
        })
    }));
    #[allow(clippy::cast_precision_loss)]
    let window = listing.window_ms as f64 / 1000.0;
    blocks.push(Block::custom(
        "machines.processes.foot",
        words(
            format!(
                "{} processes · CPU over the last {window:.0} s",
                listing.total
            ),
            Type::Small,
            t.text_dimmed,
        ),
    ));
    blocks
}

/// A line of the table that is not a row, its words where the rows' words start.
fn beside_rows(key: String, said: El, t: &Tokens) -> El {
    ListRow::new(key, String::new())
        .compact()
        .still()
        .wrap()
        .lead(el())
        .title_el(said)
        .build(t)
}

/// The table's column heads over the rows' numbers, the sorted one marked.
fn columns(sort: Sort, t: &Tokens) -> El {
    let head = |said: &str, sorted: bool, width: f32| {
        let said = if sorted {
            format!("{said} ↓")
        } else {
            said.to_owned()
        };
        let ink = if sorted {
            t.text_secondary
        } else {
            t.text_dimmed
        };
        number(said, width, ink)
    };
    ListRow::new("machines.processes.columns", "Columns")
        .compact()
        .still()
        .lead(el())
        .title_el(words("Process", Type::Small, t.text_dimmed))
        .aside(head("CPU", sort == Sort::Cpu, CORES_COLUMN))
        .aside(head("Memory", sort == Sort::Memory, MEMORY_COLUMN))
        .build(t)
}

fn group_row(group: &Group, picked: bool, owners: &Owners<'_>, t: &Tokens) -> El {
    let key = group.owner.key();
    let session = match &group.owner {
        Owner::Session { id, .. } => owners.session(id),
        _ => None,
    };
    let lead = match (&group.owner, session) {
        (Owner::Session { .. }, Some(session)) => icon(
            owners.logos.of(&owners.facts.harnesses, &session.agent),
            IconSize::Regular,
            crate::sidebar::state_color(AgentState::parse(&session.state), t),
        ),
        (Owner::Terminal { .. }, _) => {
            glyph(&attn_ui::icon::TERMINAL, IconSize::Regular, t.text_tertiary)
        }
        (Owner::Outside, _) => dot(t.text_dimmed, DotShape::Hollow, DotSize::Small),
        _ => dot(t.text_tertiary, DotShape::Filled, DotSize::Small),
    };
    let name_ink = match group.owner {
        Owner::Outside => t.text_tertiary,
        _ => t.text_primary,
    };
    let name = group.owner.name().to_owned();
    let mut row = ListRow::new(Pick::Group(key.clone()).row_key(), name.clone())
        .compact()
        .lead(lead)
        .title_el(words(name, Type::Name, name_ink))
        .selected(picked)
        .aside(number(busy(Some(group.cpu)), CORES_COLUMN, t.text_primary))
        .aside(number(
            resident(Some(group.memory)),
            MEMORY_COLUMN,
            t.text_primary,
        ))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            processes::pick(state, Pick::Group(key.clone()), tx);
        });
    if let Some(session) = session {
        if let Some(role) = session.delegation_role.as_ref() {
            row = row.tag(
                Inline::joined()
                    .child(glyph(
                        Mark::of(Some(role)).glyph(),
                        IconSize::Small,
                        t.text_tertiary,
                    ))
                    .child(words(role.name.clone(), Type::Small, t.text_tertiary)),
            );
        }
        if let Some(from) = dispatcher(session, owners) {
            row = row.tag(
                Inline::joined()
                    .child(glyph(Mark::Chain.glyph(), IconSize::Small, t.text_dimmed))
                    .child(words(from, Type::Small, t.text_tertiary)),
            );
        }
    }
    row.build(t)
}

/// The name of the agent that delegated \`session\`, when one did.
fn dispatcher(session: &Session, owners: &Owners<'_>) -> Option<String> {
    let id = session.dispatcher_session_id.as_deref()?;
    owners
        .session(id)
        .map(|from| owners.name(from))
        .or_else(|| session.dispatcher.as_ref().map(|actor| actor.name.clone()))
}

fn process_row(process: &Process, picked: bool, mark: Option<&Mark_>, t: &Tokens) -> El {
    let named = process.named.clone();
    let key = Pick::Process(named.clone()).row_key();
    let title = match mark {
        None => marked(
            &process.line,
            &[(0, process.program)],
            Type::Small,
            t.text_tertiary,
            t.text_primary,
        )
        .single_line()
        .truncate(),
        Some(mark) => {
            let (said, ink) = signalled(mark, &process.line[..process.program], t);
            words(said, Type::Small, ink).key(format!("{key}.mark"))
        }
    };
    let program = &process.line[..process.program];
    let stop = match processes::next_signal(mark) {
        Signal::Term => format!("Stop {program}"),
        Signal::Kill => format!("Force kill {program}"),
    };
    let target = named.clone();
    let mut row = ListRow::new(key.clone(), process.line.clone())
        .compact()
        .lead(el())
        .title_el(title)
        .selected(picked)
        .hover_controls([icon_button(
            format!("{key}.stop"),
            stop,
            &attn_ui::icon::STOP,
            IconSize::Small,
        )
        .ink(t.error)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            processes::stop_row(state, target.clone(), tx);
        })]);
    if process.cpu.is_none() {
        row = row.tag(words(process.user.clone(), Type::Small, t.text_dimmed));
    }
    row.aside(number(
        busy(process.cpu),
        CORES_COLUMN,
        cores_ink(process.cpu, t),
    ))
    .aside(number(
        resident(process.memory),
        MEMORY_COLUMN,
        memory_ink(process.memory, t),
    ))
    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
        processes::pick(state, Pick::Process(named.clone()), tx);
    })
    .build(t)
}

/// What a picked process holds that its row leaves out: its whole command line, its pid, user and
/// age, each one selectable, and Stop, which turns to Force kill once TERM went out.
fn process_details(
    process: &Process,
    group: &Group,
    mark: Option<&Mark_>,
    keys: &Keys,
    now_ms: i64,
    t: &Tokens,
) -> El {
    let key = format!("{}.details", Pick::Process(process.named.clone()).row_key());
    let command = process.command.clone();
    let copy = El::from(
        icon_button(
            format!("{key}.copy"),
            "Copy the command",
            &attn_ui::icon::COPY,
            IconSize::Small,
        )
        .on_press_tx(move |_: &mut State, tx: &mut Tx| tx.copy(command.clone()))
        .build(t),
    );
    let line = row()
        .w_full()
        .items_start()
        .child(
            words(process.command.clone(), Type::Mono, t.text_secondary)
                .key(format!("{key}.command"))
                .selectable(true)
                .wrap()
                .grow(1.0)
                .min_w(0.0),
        )
        .child(copy);
    let fact = |label: &str, value: String, value_key: &str| {
        Inline::joined()
            .child(words(label.to_owned(), Type::Small, t.text_tertiary))
            .child(
                words(value, Type::Small, t.text_secondary)
                    .key(format!("{key}.{value_key}"))
                    .selectable(true),
            )
    };
    let mut facts = Inline::loose()
        .child(fact("PID", process.named.pid.to_string(), "pid"))
        .child(fact("user", process.user.clone(), "user"));
    let age = crate::garden::model::ago(&process.named.started_at, now_ms);
    if !age.is_empty() {
        facts = facts.child(fact("started", age, "started"));
    }
    let stop = match processes::next_signal(mark) {
        Signal::Term => "Stop",
        Signal::Kill => "Force kill",
    };
    let mut acts = Inline::tight().child(El::from(
        Button::new(stop)
            .look(Look::Danger)
            .size(Size::Compact)
            .keycap(keys.kill.clone())
            .on_press_tx(processes::stop)
            .build(t)
            .key(format!("{key}.stop")),
    ));
    if let Owner::Session { name, .. } = &group.owner {
        acts = acts.child(go_to(name, &key, t));
    }
    if let Some(why) = mark.and_then(|m| m.refused.as_ref()) {
        acts = acts.child(words(why.clone(), Type::Small, t.error).wrap());
    }
    details(
        key,
        Stack::tight().w_full().child(line).child(facts).child(acts),
        t,
    )
}

/// What a picked agent's group holds about its agent: its harness and state, its role and who
/// delegated it, its seed and folder.
fn agent_details(id: &str, owners: &Owners<'_>, t: &Tokens) -> El {
    let key = format!("{}.details", Pick::Group(format!("session-{id}")).row_key());
    let Some(session) = owners.session(id) else {
        return details(
            key,
            words("This agent is not open here", Type::Small, t.text_tertiary),
            t,
        );
    };
    let standing = AgentState::parse(&session.state);
    let mut about = vec![
        words(
            crate::sidebar::model::harness_label(&owners.facts.harnesses, &session.agent),
            Type::Small,
            t.text_secondary,
        ),
        words(
            standing.spoken().to_owned(),
            Type::Small,
            crate::sidebar::state_color(standing, t),
        ),
    ];
    if let Some(role) = session.delegation_role.as_ref() {
        about.push(words(role.name.clone(), Type::Small, t.text_secondary));
    }
    if let Some(from) = dispatcher(session, owners) {
        about.push(words(
            format!("delegated by {from}"),
            Type::Small,
            t.text_tertiary,
        ));
    }
    let mut place = Vec::new();
    if let Some(seed) = session.seed_id.as_deref().and_then(|seed| {
        owners
            .facts
            .garden
            .of(&owners.facts.profiles.selected)
            .iter()
            .find(|s| s.id == seed)
    }) {
        place.push(
            words(seed.title.clone(), Type::Small, t.text_secondary)
                .key(format!("{key}.seed"))
                .selectable(true),
        );
    }
    place.push(
        words(session.directory.clone(), Type::Mono, t.text_tertiary)
            .key(format!("{key}.folder"))
            .selectable(true),
    );
    if let Some(branch) = session.branch.as_deref().filter(|b| !b.is_empty()) {
        place.push(words(branch.to_owned(), Type::Mono, t.text_tertiary).selectable(true));
    }
    let go = Inline::tight().child(go_to(&owners.name(session), &key, t));
    details(
        key,
        Stack::tight()
            .w_full()
            .child(dotted(about, t))
            .child(dotted(place, t))
            .child(go),
        t,
    )
}

/// `parts` on one wrapping line, a quiet dot between each two.
fn dotted(parts: Vec<El>, t: &Tokens) -> El {
    let mut line = Inline::tight().w_full();
    let count = parts.len();
    for (i, part) in parts.into_iter().enumerate() {
        line = line.child(part);
        if i + 1 < count {
            line = line.child(words("·", Type::Small, t.text_dimmed));
        }
    }
    line
}

/// The room a picked row unfolds into, its words under the row's.
fn details(key: String, shown: El, t: &Tokens) -> El {
    beside_rows(
        key,
        Stack::tight()
            .w_full()
            .child(shown)
            .child(el().h(ListRow::group_gap())),
        t,
    )
}

fn go_to(name: &str, key: &str, t: &Tokens) -> El {
    El::from(
        Button::new(format!("Go to {name}"))
            .size(Size::Compact)
            .keycap("↩")
            .on_press_tx(processes::go_to_owner)
            .build(t)
            .key(format!("{key}.go")),
    )
}

/// What a signalled row says in place of its command: the machine's words when it refused.
fn signalled(mark: &Mark_, name: &str, t: &Tokens) -> (String, Color) {
    match (&mark.refused, mark.sent) {
        (Some(why), _) => (why.clone(), t.error),
        (None, Signal::Term) => (format!("Stopping {name} · TERM sent"), t.warning),
        (None, Signal::Kill) => (format!("Killing {name} · KILL sent"), t.warning),
    }
}

fn cell(said: El, width: f32) -> El {
    row().w(width).min_w(width).justify_end().child(said)
}

fn number(said: String, width: f32, ink: Color) -> El {
    cell(words(said, Type::Small, ink), width)
}

fn cores_ink(value: Option<f64>, t: &Tokens) -> Color {
    match value {
        Some(cores) if cores >= HOT_CORES => t.text_primary,
        Some(cores) if cores >= IDLE_CORES => t.text_secondary,
        _ => t.text_dimmed,
    }
}

fn memory_ink(value: Option<i64>, t: &Tokens) -> Color {
    match value {
        Some(bytes) if bytes >= HOT_MEMORY => t.text_primary,
        Some(_) => t.text_secondary,
        None => t.text_dimmed,
    }
}

/// Busy cores, or a dash where the machine could not read them.
fn busy(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), |cores| format!("{cores:.1}"))
}

#[allow(clippy::cast_precision_loss)]
fn resident(value: Option<i64>) -> String {
    match value {
        None => "—".to_owned(),
        Some(value) if value < 1_000_000_000 => format!("{:.0} MB", value as f64 / 1e6),
        Some(value) => bytes(value),
    }
}
