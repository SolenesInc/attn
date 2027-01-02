use attn_client::Facts;
use attn_protocol::{MachineHealth, Session};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, Heading, Inline, List, Monitor, MonitorLay, Notice, Popover, River, Stack, TIMES_HIGH,
    Tint, times, tints,
};
use attn_ui::system::{
    Button, DotShape, DotSize, IconSize, ListRow, Look, Menu, Segment, Segmented, Size, TextInput,
    Tone, Type, bar_stack, dot, dot_on_line, drawn_icon_button, icon_button, marked, meter_of,
    meter_ticked, search_field, tag, words,
};
use rune::{Align, Color, El, Side, Tx, col, el, row};
use rune_kit::{MenuItem, Placement};

use super::processes::{self, Group, Limit, Mark, Owner, Pick, Process, Shown, Signal, Sort};
use super::{Card, Machines, ProfileState, Scope, Vitals, river};
use crate::State;
use crate::action::Action;
use crate::keymap::Keymap;

pub(crate) fn ink(health: &MachineHealth, t: &Tokens) -> Color {
    match health {
        MachineHealth::Ok => t.success,
        MachineHealth::Busy | MachineHealth::Unrecognized(_) => t.accent,
        MachineHealth::Strained => t.warning,
        MachineHealth::Unreachable => t.error,
    }
}

fn tone(health: &MachineHealth) -> Tone {
    match health {
        MachineHealth::Ok => Tone::Good,
        MachineHealth::Busy | MachineHealth::Unrecognized(_) => Tone::Neutral,
        MachineHealth::Strained => Tone::Warn,
        MachineHealth::Unreachable => Tone::Bad,
    }
}

pub(crate) fn health_tag(key: String, card: &Card, t: &Tokens) -> El {
    El::from(tag(
        key,
        card.health.as_str().to_owned(),
        tone(&card.health),
        t,
    ))
    .role("status")
}

/// The Machines button's key, and the slot as tall as the title bar its card hangs from.
const BUTTON: &str = "titlebar.machines";
const BUTTON_SLOT: &str = "titlebar.machines.slot";
const CARD: &str = "titlebar.machines.card";
pub(crate) fn button(state: &State, t: &Tokens) -> El {
    let cards = &state.window.machines.cards;
    let mut bars: Vec<Option<Color>> = super::bars(cards)
        .into_iter()
        .map(|health| (*health != MachineHealth::Ok).then(|| ink(health, t)))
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
    .on_press(|state: &mut State, tx: &mut Tx| {
        let machines = &mut state.window.profile.machines;
        machines.hovered = false;
        machines.focused = false;
        sync_card_overlay(state);
        super::open(state, tx);
    })
    .build(t);
    let button = El::from(button)
        .on_hover_change(|state: &mut State, inside, _: &mut Tx| {
            state.window.profile.machines.hovered = inside;
            sync_card_overlay(state);
        })
        .on_focus_change(|state: &mut State, focused, _: &mut Tx| {
            state.window.profile.machines.focused = focused;
            sync_card_overlay(state);
        });
    crate::shell::title_bar_slot(BUTTON_SLOT, button)
}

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
        .map(|c| format!("{} {}", c.name, c.health.as_str()))
        .collect();
    format!("Machines: {}", named.join(", "))
}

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
                        .child(words(card.health.as_str().to_owned(), Type::Small, health)),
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

fn sync_card_overlay(state: &mut State) {
    if card_open(state) {
        state.window.push_overlay(
            crate::focus::Overlay::MachinesCard,
            crate::focus::FocusReturn::None,
        );
    } else {
        state
            .window
            .leave_overlay(crate::focus::Overlay::MachinesCard);
    }
}

pub(crate) fn card_open(state: &State) -> bool {
    let machines = &state.window.profile.machines;
    machines.hovered || machines.focused
}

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
    machines: &Machines,
    profile: &ProfileState,
    facts: &Facts,
    keys: &Keys,
    now_ms: i64,
    t: &Tokens,
) -> El {
    let frame = col()
        .key("machines.tile")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(|state: &mut State, [_, _, w, h], tx: &mut Tx| {
            let machines = &mut state.window.machines;
            if machines.size == [w, h] {
                tx.live_only();
                return;
            }
            machines.size = [w, h];
            machines.revision += 1;
        });
    let lay = Monitor::lay(machines.size);
    frame.child(
        Monitor {
            key: "machines.page".to_owned(),
            scroll: "machines.scroll".to_owned(),
            controls: controls(machines, profile, keys, t),
            picture: rivers(machines, profile, lay, t),
            over: scoped_card(machines, profile).map(|card| machine_card(machines, card, facts, t)),
            columns: columns(machines, profile, t),
            list: list(machines, profile, facts, keys, now_ms, t),
            foot: foot(facts, keys, t),
        }
        .build(lay, t),
    )
}

fn controls(machines: &Machines, profile: &ProfileState, keys: &Keys, t: &Tokens) -> Vec<Block> {
    let table = &profile.table;
    let field = El::from(search_field(
        TextInput::new(&table.filter)
            .key(processes::FILTER)
            .label("Find an agent or a process")
            .placeholder("Find an agent or a process")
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
            .on_press(move |state: &mut State, tx: &mut Tx| {
                processes::sort_by(state, sort, tx);
            })
    };
    let sorts = Segmented::new(
        "machines.sort",
        "What the river and the processes show first",
    )
    .option(sort(Sort::Cpu, "machines.sort.cpu", "CPU"))
    .option(sort(Sort::Memory, "machines.sort.memory", "Memory"))
    .build(t);
    let find = Inline::loose()
        .w_full()
        .items_center()
        .child(field)
        .child(El::from(sorts));
    let mut controls = vec![Block::custom("machines.find", find)];
    let scoped = match &profile.scope {
        Some(Scope::Work(root)) => Some(root),
        _ => None,
    };
    let inks = attn_ui::colors::stream_inks(t);
    let works: Vec<Tint> = (profile.works.inked())
        .map(|(ink, work)| Tint {
            key: format!("machines.work.{}", work.root),
            name: work.name.clone(),
            ink: inks[ink],
            faded: scoped.is_some_and(|root| *root != work.root),
        })
        .collect();
    if !works.is_empty() {
        let others = Tint {
            key: "machines.work.others".to_owned(),
            name: "Other agents".to_owned(),
            ink: t.text_dimmed,
            faded: scoped.is_some(),
        };
        let shown = tints(
            "machines.works",
            works,
            Some(others),
            |state: &mut State, key, tx: &mut Tx| {
                if let Some(root) = key.strip_prefix("machines.work.") {
                    super::scope(state, Scope::Work(root.to_owned()), tx);
                }
            },
            t,
        );
        controls.push(Block::part(shown));
    }
    let failed = (profile
        .refused
        .iter()
        .map(|why| ("machines".to_owned(), why.clone())))
    .chain((table.refusals()).map(|(host, why)| {
        let card = machines.cards.iter().find(|card| card.id == host);
        let name = card.map_or(host, |card| card.name.as_str());
        (host.to_owned(), format!("{name}: {why}"))
    }));
    controls.extend(
        failed.map(|(key, why)| Notice::error(format!("machines.refused.{key}"), why).build(t)),
    );
    controls
}

/// The least a machine's channel is high, room for two names, and the most, past which its streams
/// end far from their names.
const CHANNEL: [f32; 2] = [44.0, 400.0];

fn rivers(machines: &Machines, profile: &ProfileState, lay: MonitorLay, t: &Tokens) -> El {
    let names = river::names(machines.size);
    let high = Monitor::picture_room(machines.size)[1];
    let sort = profile.table.sort;
    let count = machines.cards.len() as f32;
    let whole: f32 = machines.cards.iter().map(|c| river::whole(c, sort)).sum();
    let gaps = count * (Heading::HIGH + Stack::apart_gap()) + TIMES_HIGH;
    let scale = (high - gaps).max(0.0) / whole.max(1.0);
    let channels = machines.cards.iter().map(|card| {
        let channel = river::channel(profile, machines.size, card, t);
        let high = (river::whole(card, sort) * scale).clamp(CHANNEL[0], CHANNEL[1]);
        let heading = heading(machines, profile, card, river::used(&channel), t);
        let id = card.id.clone();
        let scoped = move |state: &mut State, tx: &mut Tx| {
            super::scope(state, Scope::Machine(id.clone()), tx);
        };
        let (pointed, chosen) = (card.id.clone(), card.id.clone());
        let water = River::<State>::new(channel, high)
            .names_in(names)
            .on_point(move |state, spot, _| river::point(state, &pointed, spot))
            .on_move(|state, seconds, starts, _| river::drag(state, seconds, starts))
            .on_choose(move |state, stream, tx| {
                processes::press_stream(state, &chosen, stream, tx);
            })
            .build(t);
        col()
            .w_full()
            .child(heading.build(names, scoped, t))
            .child(water)
    });
    let ago = |at: f64| {
        let seconds = (profile.river.now - at) as f32;
        if seconds < 1.0 {
            "now".to_owned()
        } else {
            format!("{} ago", river::long(seconds))
        }
    };
    let pointed = profile.river.pointed.as_ref().map(|p| f64::from(p.ago));
    let back = profile.river.until.map(|_| {
        El::from(
            Button::new("Back to now")
                .size(Size::Compact)
                .on_press(river::back_to_now)
                .build(t)
                .key("machines.now"),
        )
    });
    let times = times(
        ago(profile.starts(machines.size)),
        (
            ago(profile.ends() - pointed.unwrap_or(0.0)),
            pointed.is_some(),
        ),
        back,
        names,
        t,
    )
    .key("machines.times");
    let rivers = Stack::apart()
        .key("machines.river")
        .w_full()
        .children(channels)
        .child(times);
    match lay {
        MonitorLay::Beside => rivers.h_full(),
        _ => rivers,
    }
}

fn heading(
    machines: &Machines,
    profile: &ProfileState,
    card: &Card,
    used: f32,
    t: &Tokens,
) -> Heading {
    let sort = profile.table.sort;
    let vitals = card.vitals.as_ref();
    let earlier = river::earlier(profile, card);
    let free = |now: f64| earlier.unwrap_or(now).max(0.0);
    let narrow = river::names(machines.size) < River::<State>::names_room(f32::INFINITY);
    Heading {
        key: format!("machines.card.{}", card.id),
        name: card.name.clone(),
        ink: ink(&card.health, t),
        state: (card.health != MachineHealth::Ok).then(|| card.health.as_str().to_owned()),
        used: vitals.map(|v| match sort {
            Sort::Cpu => (
                format!("{used:.1}"),
                format!("of {}{}", v.cores, if narrow { "" } else { " cores" }),
            ),
            Sort::Memory => (
                format!("{used:.0}"),
                format!("of {} GB", whole_gigabytes(v.memory)),
            ),
        }),
        left: match (vitals, sort) {
            (Some(v), Sort::Cpu) => Some((
                format!("{} free", bytes(free(v.memory_available as f64) as i64)),
                if earlier.is_none() && card.health == MachineHealth::Strained {
                    ink(&card.health, t)
                } else {
                    t.text_tertiary
                },
            )),
            (Some(v), Sort::Memory) => Some((
                format!("{:.1} cores free", free(v.cores as f64 - v.busy_cores)),
                t.text_tertiary,
            )),
            (None, _) => Some((
                (card.reason.clone()).unwrap_or_else(|| "no vitals yet".to_owned()),
                ink(&card.health, t),
            )),
        },
        picked: profile.scope == Some(Scope::Machine(card.id.clone())),
    }
}

/// The machine the reader narrowed the tile to.
fn scoped_card<'a>(machines: &'a Machines, profile: &ProfileState) -> Option<&'a Card> {
    let Some(Scope::Machine(id)) = &profile.scope else {
        return None;
    };
    machines.cards.iter().find(|card| card.id == *id)
}

fn columns(machines: &Machines, profile: &ProfileState, t: &Tokens) -> El {
    let table = &profile.table;
    let on = match &profile.scope {
        Some(Scope::Work(root)) => (profile.works.inked())
            .find(|(_, work)| work.root == *root)
            .map(|(_, work)| format!("of {}", work.name)),
        _ => scoped_card(machines, profile).map(|card| format!("on {}", card.name)),
    };
    let mut title =
        Inline::joined().child(words("Processes", Type::Control, t.text_primary).single_line());
    if let Some(said) = on {
        title = title
            .child(
                words(said, Type::Small, t.text_tertiary)
                    .single_line()
                    .truncate(),
            )
            .child(El::from(
                Button::new("Show all")
                    .look(Look::Quiet)
                    .size(Size::Compact)
                    .on_press(super::show_all)
                    .build(t)
                    .key("machines.all"),
            ));
    }
    let head = |said: &str, sort: Sort, width: f32| {
        let (said, ink) = if table.sort == sort {
            (format!("{said} ↓"), t.text_secondary)
        } else {
            (said.to_owned(), t.text_dimmed)
        };
        number(said, width, ink)
    };
    ListRow::new("machines.processes.columns", "Columns")
        .compact()
        .still()
        .title_el(title)
        .aside(head("CPU", Sort::Cpu, CORES_COLUMN))
        .aside(head("Memory", Sort::Memory, MEMORY_COLUMN))
        .build(t)
}

fn machine_card(machines: &Machines, card: &Card, facts: &Facts, t: &Tokens) -> El {
    let health = ink(&card.health, t);
    let fact = |label: &str, value: String| {
        Inline::joined()
            .child(words(label.to_owned(), Type::Small, t.text_tertiary))
            .child(words(value, Type::Small, t.text_secondary))
    };
    let mut lines = Vec::new();
    if let Some(reason) = &card.reason {
        lines.push(words(reason.clone(), Type::Small, health).key("machines.vitals.reason"));
    }
    let mut facts_of = Inline::loose();
    if let Some(vitals) = &card.vitals {
        let (_, share) = shares(vitals);
        let share = share as f32;
        let used = (vitals.memory - vitals.memory_available).max(0);
        let bar = if card.health == MachineHealth::Strained {
            health
        } else {
            t.text_tertiary
        };
        let memory = format!(
            "{} of {} GB",
            whole_gigabytes(used),
            whole_gigabytes(vitals.memory)
        );
        facts_of = facts_of.child(fact("Memory", memory)).child(meter_of(
            MEMORY_METER,
            [(share, bar), (1.0 - share, t.border)],
        ));
        if let Some((free, total)) = vitals.disk {
            let disk = format!("{} free of {} GB", bytes(free), whole_gigabytes(total));
            facts_of = facts_of.child(fact("Disk", disk));
        }
    }
    let agents = if card.health == MachineHealth::Unreachable {
        card.live.to_string()
    } else {
        format!("{} of {} working", card.working, card.live)
    };
    facts_of = facts_of.child(fact("Agents", agents));
    if let Some(vitals) = &card.vitals {
        facts_of = facts_of.child(words(
            format!("{} · {}", vitals.os, vitals.arch),
            Type::Small,
            t.text_dimmed,
        ));
    }
    lines.push(facts_of);
    if card.health != MachineHealth::Unreachable
        && machines.cards.len() > 1
        && crate::routing::shown(facts)
    {
        let routed = crate::routing::named(facts, &crate::routing::global(facts));
        let here = crate::routing::same(&routed, &card.name);
        let (said, to) = if here {
            (
                "Stop sending new agents here",
                crate::routing::HERE.to_owned(),
            )
        } else {
            ("Send new agents here", card.name.clone())
        };
        lines.push(El::from(
            Button::new(said)
                .size(Size::Compact)
                .on_press(move |state: &mut State, tx: &mut Tx| super::route(state, &to, tx))
                .build(t)
                .key("machines.vitals.route"),
        ));
    }
    Stack::tight()
        .key("machines.vitals")
        .w_full()
        .child(el().h(ListRow::group_gap()))
        .children(lines)
}

const MEMORY_METER: f32 = 72.0;
/// From this share of its limit on, an agent is about to lose a program.
const NEAR_LIMIT: f64 = 0.9;

fn list(
    machines: &Machines,
    profile: &ProfileState,
    facts: &Facts,
    keys: &Keys,
    now_ms: i64,
    t: &Tokens,
) -> Block {
    let table = &profile.table;
    let groups = processes::shown(profile);
    let mut list = List::new("machines.processes", "Processes")
        .listbox()
        .unruled();
    let named_machine =
        machines.cards.len() > 1 && !matches!(profile.scope, Some(Scope::Machine(_)));
    for (i, shown) in groups.iter().enumerate() {
        if i > 0 {
            list = list.row(el().h(ListRow::group_gap()));
        }
        let machine = (named_machine)
            .then(|| machines.cards.iter().find(|card| card.id == shown.host))
            .flatten();
        let pick = Pick::Group {
            host: shown.host.to_owned(),
            owner: shown.group.owner.key(),
        };
        let picked = table.picked.as_ref() == Some(&pick);
        let ink = river::ink_of(profile, &shown.group.owner, t);
        let card = machines.cards.iter().find(|card| card.id == shown.host);
        let of = card.and_then(|card| card.vitals.as_ref()).map(|v| v.memory);
        list = list.row(group_row(shown, &pick, picked, machine, of, ink, t));
        if picked && let Owner::Session { id, .. } = &shown.group.owner {
            list = list.row(agent_details(&pick, id, shown.group, profile, facts, t));
        }
        for process in shown.processes {
            let named = (shown.host.to_owned(), process.named.clone());
            let mark = table.marks.get(&named);
            let pick = Pick::Process {
                host: named.0,
                named: named.1,
            };
            let picked = table.picked.as_ref() == Some(&pick);
            list = list.row(process_row(process, &pick, picked, mark, t));
            if picked {
                list = list.row(process_details(process, &pick, mark, keys, now_ms, t));
            }
        }
        if shown.more > 0 {
            list = list.row(more_row(shown.more, pick, t));
        }
    }
    if groups.is_empty() {
        let filter = table.filter.text.trim();
        let said = if !filter.is_empty() {
            format!("No agent or process holds “{filter}”")
        } else if machines.cards.is_empty() {
            "Asking the home…".to_owned()
        } else {
            "No processes to show".to_owned()
        };
        list = list.empty("machines.processes.none", said, None);
    }
    list.build(t).map(|rows| {
        rows.on_hover_change(|state: &mut State, inside, _: &mut Tx| {
            processes::point(state, inside);
        })
    })
}

fn more_row(more: i64, group: Pick, t: &Tokens) -> El {
    ListRow::new(format!("{}.more", group.row_key()), format!("{more} more"))
        .compact()
        .lead(el())
        .title_el(words(format!("+ {more} more"), Type::Small, t.text_dimmed))
        .on_press(move |state: &mut State, tx: &mut Tx| {
            processes::pick(state, Some(group.clone()), tx);
        })
        .build(t)
}

fn group_row(
    shown: &Shown<'_>,
    pick: &Pick,
    picked: bool,
    machine: Option<&Card>,
    machine_memory: Option<i64>,
    ink: Color,
    t: &Tokens,
) -> El {
    let group = shown.group;
    let name = group.owner.name().to_owned();
    let mut title = Inline::joined().shrink().child(
        words(name.clone(), Type::Name, t.text_primary)
            .single_line()
            .truncate()
            .shrink(),
    );
    if let Some(card) = machine {
        title = title.child(words(card.name.clone(), Type::Small, t.text_tertiary).single_line());
    }
    let pressed = pick.clone();
    let memory = number(resident(Some(group.memory)), MEMORY_COLUMN, t.text_primary);
    let meter = (group.limit.zip(machine_memory)).map(|(limit, whole)| {
        limit_meter(group.memory, limit, whole, t).absolute(0.0, UNDER_NUMBER)
    });
    ListRow::new(pick.row_key(), name)
        .compact()
        .lead(dot(ink, DotShape::Square, DotSize::Regular))
        .title_el(title)
        .selected(picked)
        .aside(number(busy(Some(group.cpu)), CORES_COLUMN, t.text_primary))
        .aside(col().w(MEMORY_COLUMN).child(memory).children(meter))
        .on_press(move |state: &mut State, tx: &mut Tx| {
            processes::press(state, pressed.clone(), tx);
        })
        .build(t)
}

/// What an agent uses of the machine's memory, with a tick at the most it can use.
fn limit_meter(used: i64, limit: Limit, whole: i64, t: &Tokens) -> El {
    let share = |bytes: i64| (bytes as f64 / whole.max(1) as f64).clamp(0.0, 1.0) as f32;
    let bar = if used as f64 >= limit.bytes as f64 * NEAR_LIMIT {
        t.warning
    } else {
        t.text_tertiary
    };
    let tick = if limit.own { t.accent } else { t.text_dimmed };
    meter_ticked(
        MEMORY_COLUMN,
        [(share(used), bar), (1.0 - share(used), t.border)],
        (share(limit.bytes), tick),
    )
}

fn process_row(
    process: &Process,
    pick: &Pick,
    picked: bool,
    mark: Option<&Mark>,
    t: &Tokens,
) -> El {
    let key = pick.row_key();
    let program = &process.line[..process.program];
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
            let (said, ink) = signalled(mark, program, t);
            words(said, Type::Small, ink).key(format!("{key}.mark"))
        }
    };
    let stop = match processes::next_signal(mark) {
        Signal::Term => format!("Stop {program}"),
        Signal::Kill => format!("Force kill {program}"),
    };
    let (stopped, pressed) = (pick.clone(), pick.clone());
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
        .on_press(move |state: &mut State, tx: &mut Tx| {
            processes::stop_row(state, stopped.clone(), tx);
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
    .on_press(move |state: &mut State, tx: &mut Tx| {
        processes::press(state, pressed.clone(), tx);
    })
    .build(t)
}

fn process_details(
    process: &Process,
    pick: &Pick,
    mark: Option<&Mark>,
    keys: &Keys,
    now_ms: i64,
    t: &Tokens,
) -> El {
    let key = format!("{}.details", pick.row_key());
    let command = process.command.clone();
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
    let mut acts = Inline::loose()
        .child(El::from(
            Button::new("Copy command")
                .size(Size::Compact)
                .on_press(move |_: &mut State, tx: &mut Tx| tx.copy(command.clone()))
                .build(t)
                .key(format!("{key}.copy")),
        ))
        .child(El::from(
            Button::new(stop)
                .look(Look::Danger)
                .size(Size::Compact)
                .keycap(keys.kill.clone())
                .on_press(processes::stop)
                .build(t)
                .key(format!("{key}.stop")),
        ));
    if let Some(why) = mark.and_then(|m| m.refused.as_ref()) {
        acts = acts.child(words(why.clone(), Type::Small, t.error).wrap());
    }
    let line = words(process.command.clone(), Type::Mono, t.text_secondary)
        .key(format!("{key}.command"))
        .selectable(true)
        .wrap()
        .w_full();
    details(
        key,
        Stack::tight().w_full().child(line).child(facts).child(acts),
        t,
    )
}

fn agent_details(
    pick: &Pick,
    id: &str,
    group: &Group,
    machines: &ProfileState,
    facts: &Facts,
    t: &Tokens,
) -> El {
    let key = format!("{}.details", pick.row_key());
    let Some(session) = facts.sessions.iter().find(|s| s.id.as_str() == id) else {
        let gone = words("This agent is not open here", Type::Small, t.text_tertiary);
        return details(key, gone, t);
    };
    let standing = crate::sidebar::model::agent_state(session);
    let harness = crate::sidebar::model::harness_label(&facts.harnesses, &session.agent);
    let who = match session.delegation_role.as_ref() {
        Some(role) => format!("{harness} · {}", role.name),
        None => harness,
    };
    let mut about = vec![
        words(standing.spoken().to_owned(), Type::Small, standing.ink(t)),
        words(who, Type::Small, t.text_secondary),
    ];
    if let Some(root) = (machines.works.root_of(id)).filter(|root| *root != id)
        && let Some(first) = facts.sessions.iter().find(|s| s.id.as_str() == root)
    {
        let name = name_of(first, facts);
        about.push(words(format!("for {name}"), Type::Small, t.text_tertiary));
    }
    if let Some(limit) = group.limit {
        let ink = if limit.own {
            t.accent
        } else {
            t.text_secondary
        };
        let used = format!(
            "{} of {} limit",
            resident(Some(group.memory)),
            resident(Some(limit.bytes))
        );
        about.push(words(used, Type::Small, ink).key(format!("{key}.limit")));
    }
    let doing = (session.activity.as_deref().map(str::trim))
        .filter(|activity| !activity.is_empty())
        .map(|activity| words(activity.to_owned(), Type::Small, t.text_secondary).wrap());
    let go = El::from(
        Button::new("Go to agent")
            .size(Size::Compact)
            .keycap("↩")
            .on_press(processes::go_to_owner)
            .build(t)
            .key(format!("{key}.go")),
    );
    let limited = group.limit.map(|limit| {
        let (session, host) = (id.to_owned(), pick.host().to_owned());
        El::from(
            Button::new("Memory limit…")
                .size(Size::Compact)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    super::limit::ask(state, &session, &host, limit, tx);
                })
                .build(t)
                .key(format!("{key}.set-limit")),
        )
    });
    details(
        key,
        Stack::tight()
            .w_full()
            .children(doing)
            .child(dotted(about, t))
            .child(Inline::tight().child(go).children(limited)),
        t,
    )
}

fn name_of(session: &Session, facts: &Facts) -> String {
    crate::sidebar::model::display_name(session, &facts.harnesses)
}

const ROUTE: &str = "machines.route";

fn foot(facts: &Facts, keys: &Keys, t: &Tokens) -> El {
    let hint = |keys: &str, said: &str| {
        Inline::joined()
            .child(words(keys.to_owned(), Type::Small, t.text_dimmed))
            .child(words(said.to_owned(), Type::Small, t.text_tertiary))
    };
    let mut foot = Inline::loose().w_full().items_center();
    if crate::routing::shown(facts) {
        let to = crate::routing::named(facts, &crate::routing::global(facts));
        foot = foot.child(El::from(
            Button::new(format!("New delegations → {to}"))
                .size(Size::Compact)
                .look(Look::Quiet)
                .keycap(keys.route.clone())
                .on_press(|state: &mut State, _: &mut Tx| {
                    super::take_route(state);
                })
                .build(t)
                .key(ROUTE),
        ));
    }
    foot.child(el().grow(1.0))
        .child(hint("↑↓", "choose"))
        .child(hint("←→", "time"))
}

/// The menu of where new delegations go, over the foot of the tile.
pub(crate) fn overlay(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    if !state.window.profile.machines.choosing_route {
        return;
    }
    let machines = &state.window.machines;
    let facts = &state.facts;
    let choices = crate::routing::choices(facts);
    let global = crate::routing::global(facts);
    let chosen = crate::routing::choice_of(&choices, &global).map(|c| c.routing.clone());
    let menu = Menu::new(format!("{ROUTE}.menu"), t)
        .label("Where new delegations go")
        .anchor(ROUTE)
        .placement(Placement::TopStart)
        .open(true)
        .on_close(super::leave_route);
    choices
        .into_iter()
        .fold(menu, |menu, choice| {
            let free = (machines.cards.iter())
                .find(|card| crate::routing::same(&card.name, &choice.routing))
                .and_then(|card| card.vitals.as_ref())
                .map(|v| format!("{:.1} cores free", (v.cores as f64 - v.busy_cores).max(0.0)));
            let routing = choice.routing.clone();
            menu.item(
                MenuItem::new(choice.routing.clone())
                    .key(format!("{ROUTE}.{}", routing.to_lowercase()))
                    .radio(chosen.as_deref() == Some(choice.routing.as_str()))
                    .description(match free {
                        Some(free) => format!("{} · {free}", choice.detail),
                        None => choice.detail,
                    })
                    .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                        super::route(state, &routing, tx);
                    }),
            )
        })
        .build(layers);
}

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

fn bytes(value: i64) -> String {
    let gigabytes = value as f64 / 1e9;
    if gigabytes < 10.0 {
        format!("{gigabytes:.1} GB")
    } else {
        format!("{gigabytes:.0} GB")
    }
}

fn whole_gigabytes(value: i64) -> String {
    format!("{:.0}", value as f64 / 1e9)
}

/// Room for the process table's number columns: busy cores and resident memory, each as wide as
/// its widest value in `Small` ("12.3", "12.3 GB").
const CORES_COLUMN: f32 = 40.0;
const MEMORY_COLUMN: f32 = 64.0;
/// Where the meter of an agent's limit starts below the top of its number.
const UNDER_NUMBER: f32 = 14.0;
/// Below this many busy cores a value reads as idle and steps back; at or above a whole core, or
/// a gigabyte resident, it steps forward.
const IDLE_CORES: f64 = 0.05;
const HOT_CORES: f64 = 0.95;
const HOT_MEMORY: i64 = 1_000_000_000;

fn beside_rows(key: String, said: El, t: &Tokens) -> El {
    ListRow::new(key, String::new())
        .compact()
        .still()
        .wrap()
        .lead(el())
        .title_el(said)
        .build(t)
}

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

fn signalled(mark: &Mark, name: &str, t: &Tokens) -> (String, Color) {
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

fn busy(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_owned(), |cores| format!("{cores:.1}"))
}

pub(super) fn resident(value: Option<i64>) -> String {
    match value {
        None => "—".to_owned(),
        Some(value) if value < 1_000_000_000 => format!("{:.0} MB", value as f64 / 1e6),
        Some(value) => bytes(value),
    }
}
