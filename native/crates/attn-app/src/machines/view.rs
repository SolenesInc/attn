//! The Machines tile, the title bar's Machines button and its card, and the health tag Settings →
//! Machines shows.

use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, Card as CardBlock, Inline, List, Notice, Popover, Reader, Room, Standing,
};
use attn_ui::system::{
    DotShape, DotSize, IconSize, ListRow, Tone, Type, bar_stack, dot, dot_on_line,
    drawn_icon_button, search_field, sparkline, tag, words,
};
use rune::{Align, Color, El, ScrollSpec, Side, Tx, col, row};
use rune_kit::ScrollBar;
use rune_kit::TextInput;

use super::processes::{self, Group, Mark, Owner, Pick, Process, Signal};
use super::{Card, Health, Machines, Vitals};
use crate::State;
use crate::action::Action;
use crate::keymap::Keymap;

/// The narrowest a card grows from, so three fit the prototype's narrow tile (C-narrow.png on
/// s-dpxppz, 640 points across) and a fourth goes onto the next line.
const CARD_FLOOR: f32 = 160.0;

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

/// What a Machines tile shows: a card for each machine when the home has more than one, then the
/// chosen machine's vitals line.
/// The labels of the tile's chords, as the user's keymap binds them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Keys {
    kill: String,
    sort: String,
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
        }
    }
}

pub(crate) fn tile_body(
    machines: &Machines,
    facts: &attn_client::Facts,
    keys: &Keys,
    t: &Tokens,
) -> El {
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
        let chosen = super::chosen(machines);
        if machines.cards.len() > 1 {
            let picked = chosen.map(|c| c.id.as_str());
            page = page.push(Block::custom(
                "machines.cards",
                Inline::loose().w_full().items_start().children(
                    machines
                        .cards
                        .iter()
                        .map(|card| card_el(card, picked == Some(card.id.as_str()), t)),
                ),
            ));
        }
        page = match chosen {
            Some(card) => page
                .push(Block::custom(
                    "machines.vitals",
                    vitals_line(card, machines.cards.len() == 1, t),
                ))
                .push_all(table(machines, card, keys, t)),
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

fn card_el(card: &Card, picked: bool, t: &Tokens) -> El {
    let key = format!("machines.card.{}", card.id);
    let health = ink(&card.health, t);
    let head = row()
        .w_full()
        .items_center()
        .child(
            Inline::joined()
                .grow(1.0)
                .child(dot(health, DotShape::Filled, DotSize::Small))
                .child(
                    words(card.name.clone(), Type::Name, t.text_primary)
                        .shrink()
                        .min_w(0.0),
                ),
        )
        .child(
            words(card.health.word().to_owned(), Type::Small, health).key(format!("{key}.health")),
        );
    let mut lines: Vec<El> = Vec::new();
    match &card.vitals {
        Some(vitals) => {
            lines.push(spark(card, vitals, health));
            lines.push(
                words(
                    format!(
                        "{:.1}/{} cores · {} free · {}",
                        vitals.busy_cores,
                        vitals.cores,
                        bytes(vitals.memory_available),
                        agents(card)
                    ),
                    Type::Small,
                    t.text_secondary,
                )
                .wrap(),
            );
        }
        None => lines.push(words(agents(card), Type::Small, t.text_secondary)),
    }
    let mut why = Inline::tight();
    if let Some(reason) = &card.reason {
        why = why.child(
            words(reason.clone(), Type::Small, health)
                .key(format!("{key}.reason"))
                .wrap(),
        );
    }
    if card.health != Health::Unreachable {
        why = why.child(
            words(card.reach.clone(), Type::Small, t.text_tertiary).key(format!("{key}.reach")),
        );
    }
    lines.push(why);
    let label = format!("{}, {}", card.name, card.health.word());
    let id = card.id.clone();
    let block = CardBlock::new(key)
        .control("button", label)
        .standing(if picked {
            Standing::Picked
        } else {
            Standing::Resting
        })
        .push(head)
        .push_all(lines)
        .build(t)
        .on_press_tx(move |state: &mut State, _: &mut Tx| super::choose(state, &id));
    col().grow_from(1.0, CARD_FLOOR).min_w(0.0).child(block)
}

/// The chosen machine's vitals on one wrapping line: why it is not ok first, then each vital.
/// With one machine there are no cards, so the line leads with its name and health.
fn vitals_line(card: &Card, alone: bool, t: &Tokens) -> El {
    let health = ink(&card.health, t);
    let mut line = Inline::tight().w_full();
    let mut said: Vec<El> = Vec::new();
    if alone {
        line = line.child(words(card.name.clone(), Type::Name, t.text_primary));
        said.push(
            Inline::joined()
                .child(dot(health, DotShape::Filled, DotSize::Small))
                .child(words(card.health.word().to_owned(), Type::Small, health)),
        );
    }
    if let Some(reason) = &card.reason {
        said.push(words(reason.clone(), Type::Small, health).key("machines.vitals.reason"));
    }
    match &card.vitals {
        Some(vitals) => {
            said.push(
                Inline::tight()
                    .child(words(cores(vitals), Type::Small, t.text_secondary))
                    .child(spark(card, vitals, health).key("machines.vitals.cpu")),
            );
            said.push(small(
                format!(
                    "{} available of {} GB",
                    bytes(vitals.memory_available),
                    whole_gigabytes(vitals.memory)
                ),
                t,
            ));
            if let Some((free, total)) = vitals.disk {
                said.push(small(
                    format!("{} free of {} GB", bytes(free), whole_gigabytes(total)),
                    t,
                ));
            }
            said.push(small(
                format!("{} live, {} working", card.live, card.working),
                t,
            ));
            said.push(small(card.reach.clone(), t));
            said.push(words(
                format!("{} · {}", vitals.os, vitals.arch),
                Type::Small,
                t.text_tertiary,
            ));
        }
        None => {
            said.push(small(
                format!("{} live, {} working", card.live, card.working),
                t,
            ));
            said.push(words(
                "no vitals until it answers",
                Type::Small,
                t.text_tertiary,
            ));
        }
    }
    let count = said.len();
    for (i, part) in said.into_iter().enumerate() {
        line = line.child(part);
        if i + 1 < count {
            line = line.child(words("·", Type::Small, t.text_tertiary));
        }
    }
    line
}

fn small(said: String, t: &Tokens) -> El {
    words(said, Type::Small, t.text_secondary)
}

fn spark(card: &Card, vitals: &Vitals, ink: Color) -> El {
    sparkline(card.samples.iter().copied(), vitals.cores as f32, ink)
}

fn cores(vitals: &Vitals) -> String {
    format!("{:.1} of {} cores", vitals.busy_cores, vitals.cores)
}

fn agents(card: &Card) -> String {
    match card.live {
        1 => "1 agent".to_owned(),
        n => format!("{n} agents"),
    }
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

/// Room for a column of the process table: busy cores, resident memory, a pid, and a process's
/// user or a group's count, each as wide as its widest value in `Small` ("12.3", "12.3 GB",
/// "4194304", "_windowserver").
const CORES_COLUMN: f32 = 40.0;
const MEMORY_COLUMN: f32 = 64.0;
const PID_COLUMN: f32 = 64.0;
const USER_COLUMN: f32 = 96.0;

/// The chosen machine's processes under its vitals line: the filter and the sort, then each owner's
/// group with its totals and its processes, then how many the filter kept and the keys.
fn table(machines: &Machines, card: &Card, keys: &Keys, t: &Tokens) -> Vec<Block> {
    let table = &machines.table;
    let field = El::from(search_field(
        TextInput::new(&table.filter)
            .key(processes::FILTER)
            .label(format!("Filter the processes of {}", card.name))
            .placeholder("Filter by name, command or owner")
            .spellcheck(false)
            .on_edit(processes::filter)
            .on_change(processes::edited)
            .on_key(processes::field_key),
        t,
    ))
    .grow(1.0)
    .min_w(0.0);
    let sort = words(
        format!("by {} {}", table.sort.word(), keys.sort),
        Type::Small,
        t.text_secondary,
    )
    .key("machines.sort");
    let mut blocks = vec![Block::custom(
        "machines.find",
        Inline::loose()
            .w_full()
            .items_center()
            .child(field)
            .child(sort),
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
    let kill = &keys.kill;
    let mut list = List::new("machines.processes", format!("Processes of {}", card.name))
        .listbox()
        .unruled();
    for group in &listing.groups {
        list = list.row(group_row(group, table.picked.as_ref(), t));
        for process in &group.processes {
            let mark = table.marks.get(&process.named);
            list = list.row(process_row(process, table.picked.as_ref(), mark, kill, t));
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
    blocks.push(list.build(t));
    let shown: usize = listing.groups.iter().map(|g| g.processes.len()).sum();
    #[allow(clippy::cast_precision_loss)]
    let window = listing.window_ms as f64 / 1000.0;
    blocks.push(Block::custom(
        "machines.processes.foot",
        Inline::loose()
            .w_full()
            .child(words(
                format!(
                    "{shown} of {} processes · CPU over the last {window:.1} s",
                    listing.total
                ),
                Type::Small,
                t.text_tertiary,
            ))
            .child(
                words(
                    format!("{kill} stop · ↩ go to the agent · esc clear"),
                    Type::Small,
                    t.text_tertiary,
                )
                .key("machines.processes.keys"),
            ),
    ));
    blocks
}

fn group_row(group: &Group, picked: Option<&Pick>, t: &Tokens) -> El {
    let key = group.owner.key();
    let name = group.owner.name().to_owned();
    let mut row = ListRow::new(Pick::Group(key.clone()).row_key(), name.clone())
        .compact()
        .title(name)
        .selected(picked == Some(&Pick::Group(key.clone())))
        .aside(cell(String::new(), PID_COLUMN, t.text_tertiary))
        .aside(cell(busy(Some(group.cpu)), CORES_COLUMN, t.text_secondary))
        .aside(cell(
            resident(Some(group.memory)),
            MEMORY_COLUMN,
            t.text_secondary,
        ))
        .aside(cell(
            format!("{} of {}", group.processes.len(), group.count),
            USER_COLUMN,
            t.text_tertiary,
        ))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            processes::pick(state, Pick::Group(key.clone()), tx);
        });
    if let Owner::Terminal { .. } = group.owner {
        row = row.tag(words("terminal", Type::Small, t.text_tertiary));
    }
    row.build(t)
}

fn process_row(
    process: &Process,
    picked: Option<&Pick>,
    mark: Option<&Mark>,
    kill: &str,
    t: &Tokens,
) -> El {
    let named = process.named.clone();
    let key = Pick::Process(named.clone()).row_key();
    let mut row = ListRow::new(key.clone(), process.command.clone())
        .compact()
        .depth(1)
        .selected(picked == Some(&Pick::Process(named.clone())));
    row = match mark {
        None => row.title(process.command.clone()),
        Some(mark) => {
            let (said, ink) = marked(mark, kill, t);
            row.title_el(words(said, Type::Small, ink).key(format!("{key}.mark")))
        }
    };
    row.aside(cell(named.pid.to_string(), PID_COLUMN, t.text_tertiary))
        .aside(cell(busy(process.cpu), CORES_COLUMN, t.text_secondary))
        .aside(cell(
            resident(process.memory),
            MEMORY_COLUMN,
            t.text_secondary,
        ))
        .aside(cell(process.user.clone(), USER_COLUMN, t.text_tertiary))
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
            processes::pick(state, Pick::Process(named.clone()), tx);
        })
        .build(t)
}

/// What a signalled row says in place of its command: the machine's words when it refused.
fn marked(mark: &Mark, kill: &str, t: &Tokens) -> (String, Color) {
    match (&mark.refused, mark.sent) {
        (Some(why), _) => (why.clone(), t.error),
        (None, Signal::Term) => (format!("TERM sent · {kill} again: KILL"), t.warning),
        (None, Signal::Kill) => ("KILL sent".to_owned(), t.warning),
    }
}

fn cell(said: String, width: f32, ink: Color) -> El {
    row()
        .w(width)
        .min_w(width)
        .justify_end()
        .child(words(said, Type::Small, ink))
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
