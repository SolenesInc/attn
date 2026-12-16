//! Machines: each machine's health, vitals and agents as the home's `machines_read` answers
//! them, shown in the Machines tile, the title bar's Machines button and Settings → Machines. The
//! window asks only while the tile or the button is on screen, and keeps each machine's recent
//! busy cores for its sparkline.

mod processes;
mod view;

use std::collections::VecDeque;

use attn_client::{Connection, Facts, Reply};
use attn_protocol::{
    DesktopDockTileMessage, MachineReading, MachinesReadMessage, MachinesReadResultMessage,
    SetSettingMessage,
};
use rune::Tx;

use crate::State;
use crate::requests::Refused;

pub(crate) use processes::{FILTER, run};
pub(crate) use view::Keys;

/// What a Machines tile reads beyond the facts: the window's machines, and the harness marks
/// its groups wear.
#[derive(Clone, Copy)]
pub(crate) struct TileReads<'a> {
    pub(crate) machines: &'a Machines,
    pub(crate) logos: &'a crate::harness::logo::Logos,
}
pub(crate) use view::{button, card, card_open, health_tag, ink, tile_body};

pub(crate) const KIND: &str = "machines";
const SETTING: &str = "machines_enabled";

/// How often the window asks while a Machines tile is on screen: the fastest rate a person reads
/// a sparkline at (D10 of s-q3a6rm). Measured on s-3g1644: one frame per answer while the tile
/// shows, and none for an answer the Machines button shows no change in.
const TILE_EVERY: f64 = 2.0;
/// How often the window asks while only the Machines button is on screen: the kernel averages
/// pressure over 10 s, so asking for health more often tells nothing new (D10).
const BUTTON_EVERY: f64 = 10.0;
/// The most machines the Machines button draws a bar for: the prototype on s-btczyh drew five in
/// its 16 point icon before the bars blurred together (D20 of s-q3a6rm).
const BARS: usize = 5;
/// Samples a sparkline keeps: one minute at the tile's rate.
const HISTORY: usize = 30;
/// The tile's share of the row when it docks, as an editor tile docks.
const TILE_SHARE: f64 = 0.4;

/// What the window knows of the home's machines.
#[derive(Default)]
pub struct Machines {
    /// Each machine as the last answer said, the home first.
    pub(crate) cards: Vec<Card>,
    /// The machine whose row the tile unfolds; the worst while none is chosen.
    pub(crate) chosen: Option<String>,
    /// Why the last ask got no reading.
    pub(crate) refused: Option<String>,
    /// When the window last asked, on the runtime's clock.
    asked_at: Option<f64>,
    /// The request id of the ask the home has not answered yet.
    asking: Option<String>,
    /// The chosen machine's processes.
    pub(crate) table: processes::Table,
    /// Counts each change to what the tile shows, which the tile area's memo reads.
    revision: u64,
    /// Whether the pointer is over the Machines button, and whether it holds the keyboard: the
    /// button's card shows while either is.
    pub(crate) hovered: bool,
    pub(crate) focused: bool,
}

/// One machine as the tile and the Machines button show it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Card {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) health: Health,
    pub(crate) reason: Option<String>,
    pub(crate) reach: String,
    pub(crate) live: i64,
    pub(crate) working: i64,
    pub(crate) vitals: Option<Vitals>,
    pub(crate) clones: Option<Clones>,
    /// Busy cores in the answers the window took while a Machines tile showed, oldest first;
    /// none where the machine had no vitals. The button's slower answers start it afresh.
    pub(crate) samples: VecDeque<Option<f32>>,
}

/// The machine's last clone scan since the home started.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Clones {
    pub(crate) count: i64,
    pub(crate) took_ms: i64,
    /// Longer than the launcher waits for a machine's repositories.
    pub(crate) slow: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Vitals {
    pub(crate) busy_cores: f64,
    pub(crate) cores: i64,
    pub(crate) memory_available: i64,
    pub(crate) memory: i64,
    /// The fullest watched volume's free and total bytes.
    pub(crate) disk: Option<(i64, i64)>,
    pub(crate) os: String,
    pub(crate) arch: String,
}

/// The word the home derives for a machine. A word this app does not know shows as the home
/// sent it, ranked as busy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Health {
    Ok,
    Busy,
    Strained,
    Unreachable,
    Other(String),
}

impl Health {
    fn of(word: &str) -> Health {
        match word {
            "ok" => Health::Ok,
            "busy" => Health::Busy,
            "strained" => Health::Strained,
            "unreachable" => Health::Unreachable,
            other => Health::Other(other.to_owned()),
        }
    }

    pub(crate) fn word(&self) -> &str {
        match self {
            Health::Ok => "ok",
            Health::Busy => "busy",
            Health::Strained => "strained",
            Health::Unreachable => "unreachable",
            Health::Other(word) => word,
        }
    }

    pub(crate) fn rank(&self) -> u8 {
        match self {
            Health::Ok => 0,
            Health::Busy | Health::Other(_) => 1,
            Health::Strained => 2,
            Health::Unreachable => 3,
        }
    }
}

impl Card {
    /// What Settings → Machines says of the machine.
    fn face(&self) -> (&str, &str, &Health, Option<&str>, Option<&Clones>) {
        (
            &self.id,
            &self.name,
            &self.health,
            self.reason.as_deref(),
            self.clones.as_ref(),
        )
    }

    fn of(reading: &MachineReading) -> Card {
        let vitals = reading.vitals.as_ref().map(|v| Vitals {
            busy_cores: v.cpu_busy_cores,
            cores: v.capacity.cores,
            memory_available: v.memory_available,
            memory: v.capacity.memory,
            disk: v
                .disks
                .iter()
                .min_by_key(|d| d.free)
                .map(|d| (d.free, d.total)),
            os: v.capacity.os.clone(),
            arch: v.capacity.arch.clone(),
        });
        Card {
            id: reading.id.clone(),
            name: reading.name.clone(),
            health: Health::of(&reading.health),
            reason: reading.reason.clone().filter(|r| !r.is_empty()),
            reach: reading.reach.clone(),
            live: reading.agents.live,
            working: reading.agents.working,
            vitals,
            clones: reading.clones.as_ref().map(|c| Clones {
                count: c.count,
                took_ms: c.took_ms,
                slow: c.slow,
            }),
            samples: VecDeque::new(),
        }
    }
}

pub(crate) fn enabled(facts: &Facts) -> bool {
    crate::setting::on(&facts.settings, SETTING)
}

/// The machines that are not ok, worst first, each worse health before the next and the tile's
/// order within one.
pub(crate) fn troubled(cards: &[Card]) -> Vec<&Card> {
    let mut troubled: Vec<&Card> = cards.iter().filter(|c| c.health != Health::Ok).collect();
    troubled.sort_by_key(|c| std::cmp::Reverse(c.health.rank()));
    troubled
}

/// The health of each machine the Machines button draws a bar for, in the tile's order: every
/// machine up to [`BARS`], and past that the worst of them.
pub(crate) fn bars(cards: &[Card]) -> Vec<&Health> {
    let mut kept: Vec<usize> = (0..cards.len()).collect();
    kept.sort_by_key(|&i| std::cmp::Reverse(cards[i].health.rank()));
    kept.truncate(BARS);
    kept.sort_unstable();
    kept.into_iter().map(|i| &cards[i].health).collect()
}

/// What the Machines button and its card show of the machines.
fn button_face(cards: &[Card]) -> Vec<(&str, &Health)> {
    cards.iter().map(|c| (c.name.as_str(), &c.health)).collect()
}

/// The card of the machine whose row the tile unfolds: the one the person chose, or else the
/// worst, or else the home.
pub(crate) fn chosen(machines: &Machines) -> Option<&Card> {
    machines
        .chosen
        .as_deref()
        .and_then(|id| machines.cards.iter().find(|c| c.id == id))
        .or_else(|| troubled(&machines.cards).first().copied())
        .or_else(|| machines.cards.first())
}

pub(crate) fn choose(state: &mut State, id: &str) {
    let machines = &mut state.window.machines;
    machines.chosen = Some(id.to_owned());
    machines.revision += 1;
    processes::follow(state);
}

/// What a Machines tile draws from, for the memo of the tiles around it.
pub(crate) fn reads(state: &State) -> (u64, bool, [usize; 3], u64) {
    let facts = &state.facts;
    (
        state.window.machines.revision,
        enabled(facts),
        [
            std::sync::Arc::as_ptr(&facts.sessions) as usize,
            std::sync::Arc::as_ptr(&facts.settings) as usize,
            std::sync::Arc::as_ptr(&facts.outposts) as usize,
        ],
        state.logos.revision(),
    )
}

/// Gives the routing strip the keyboard, on the global routing's choice, while the tile shows it.
fn take_route(state: &mut State, tx: &mut Tx) -> bool {
    let facts = &state.facts;
    if !enabled(facts) || !crate::routing::shown(facts) || !tile_on_screen(state) {
        return false;
    }
    let choices = crate::routing::choices(facts);
    match crate::routing::choice_of(&choices, &crate::routing::global(facts)) {
        Some(choice) => tx.focus(view::route_key(&choice.routing), true),
        None => tx.focus(view::ROUTE, true),
    }
    true
}

/// Sends new delegations to `routing`, as the strip's choice does.
pub(crate) fn route(state: &mut State, routing: &str, tx: &mut Tx) {
    let value = routing.to_owned();
    state.act(
        move |request_id| SetSettingMessage {
            request_id: Some(request_id),
            key: crate::routing::SETTING.to_owned(),
            value,
            ..SetSettingMessage::new()
        },
        Refused::Prefixed("Could not route new delegations"),
        |_, _, _| {},
        tx,
    );
}

/// The Settings → Machines row `row` names: the home's own machine, or an outpost by id.
pub(crate) fn card_of_row<'m>(machines: &'m Machines, row: &str, home: bool) -> Option<&'m Card> {
    machines
        .cards
        .iter()
        .find(|c| if home { c.reach == "here" } else { c.id == row })
}

/// Goes to the current desktop's Machines tile, docking one beside the tiles when it has none.
pub(crate) fn open(state: &mut State, tx: &mut Tx) {
    if state.window.tile.is_some() {
        crate::desktop::to_main(state, Box::new(open));
        crate::frame::raise_main();
        return;
    }
    let Some(desktop) = state.facts.current_desktop() else {
        return;
    };
    let desktop_id = desktop.id.clone();
    if let Some(leaf) = desktop
        .leaves()
        .iter()
        .find(|l| matches!(l.tile(), Some((KIND, _))))
        .map(|l| l.id.clone())
    {
        state.window.show_desktop(tx);
        crate::desktop::show_leaf(state, &desktop_id, &leaf, tx);
        tx.focus_when_shown(FILTER, true);
        return;
    }
    let tile_id = format!("machines-tile-{}", uuid::Uuid::new_v4());
    let docked = (desktop_id.clone(), tile_id.clone());
    state.act(
        move |request_id| DesktopDockTileMessage {
            request_id,
            desktop_id,
            tile_id,
            tile_kind: KIND.into(),
            edge: "right".into(),
            tile_share: Some(TILE_SHARE),
            ..DesktopDockTileMessage::new()
        },
        Refused::Prefixed("Could not open Machines"),
        move |state, _, tx| {
            let (desktop, tile) = docked;
            state.window.show_desktop(tx);
            crate::desktop::show_leaf(state, &desktop, &tile, tx);
            tx.focus_when_shown(FILTER, true);
        },
        tx,
    );
}

pub(crate) fn tile_on_screen(state: &State) -> bool {
    let is_machines = |leaf: &crate::desktop::layout::Leaf| matches!(leaf.tile(), Some((KIND, _)));
    if let Some((desktop, leaf)) = crate::desktop::tile_window_leaf(state) {
        return state
            .facts
            .desktops
            .iter()
            .find(|d| d.id == desktop)
            .is_some_and(|d| {
                d.leaves()
                    .into_iter()
                    .any(|l| l.id == leaf && is_machines(l))
            });
    }
    state
        .facts
        .current_desktop()
        .is_some_and(|desktop| crate::desktop::shows_tile_body(state, desktop, KIND))
}

fn cadence(state: &State, tx: &Tx) -> Option<f64> {
    if !enabled(&state.facts)
        || !tx.window_visible()
        || state.facts.connection != Connection::Connected
    {
        return None;
    }
    if tile_on_screen(state) {
        return Some(TILE_EVERY);
    }
    state.window.tile.is_none().then_some(BUTTON_EVERY)
}

/// Asks for what the window shows when it is due: the process table while the tile shows, and
/// every machine's reading.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) {
    let every = cadence(state, tx);
    processes::poll(state, now, every.filter(|&every| every == TILE_EVERY), tx);
    read(state, now, every, tx);
}

/// Asks the home for every machine's reading when the rate on screen says one is due, and wakes
/// the window for the next. Nothing is asked while an ask waits, so a slow home sets the pace; an
/// ask the window stopped waiting for, off screen or across a reconnect, is forgotten.
fn read(state: &mut State, now: f64, every: Option<f64>, tx: &mut Tx) {
    let machines = &mut state.window.machines;
    if every != Some(TILE_EVERY) && machines.cards.iter().any(|card| !card.samples.is_empty()) {
        for card in &mut machines.cards {
            card.samples.clear();
        }
        machines.revision += 1;
    }
    let Some(every) = every else {
        machines.asking = None;
        return;
    };
    if state.window.machines.asking.is_some() {
        return;
    }
    let due = state.window.machines.asked_at.map_or(now, |at| at + every);
    if now < due {
        tx.wake_at(due);
        return;
    }
    let request_id = state.next_request_id();
    let sent = state.daemon.send(&MachinesReadMessage {
        request_id: request_id.clone(),
        ..MachinesReadMessage::new()
    });
    let machines = &mut state.window.machines;
    machines.asked_at = Some(now);
    machines.asking = sent.is_ok().then_some(request_id);
    if sent.is_err() {
        tx.wake_at(now + every);
    }
}

/// Whether `reply` answers a window's `machines_read` or process table, this window's or
/// another's.
pub(crate) fn reading(reply: &Reply) -> bool {
    reply.event == "machines_read_result"
        || (reply.event == "command_error" && reply.body["cmd"] == "machines_read")
        || processes::listing(reply)
}

/// Takes the home's answer to the window's ask. `None` for a reply that is not one; otherwise
/// whether what the window shows changed: the cards while a Machines tile is on screen, each
/// machine's health and why while Settings → Machines is, else the Machines button. An answer
/// that changes nothing shown draws nothing.
pub(crate) fn receive(state: &mut State, reply: &Reply, tx: &mut Tx) -> Option<bool> {
    if processes::listing(reply) {
        return processes::receive(state, reply);
    }
    let asking = state.window.machines.asking.as_deref();
    let ours = match reply.event.as_str() {
        "machines_read_result" => asking == Some(reply.request_id.as_str()),
        _ => asking.is_some() && reading(reply),
    };
    if !ours {
        return None;
    }
    let every = cadence(state, tx);
    let whole = every == Some(TILE_EVERY);
    let rows = crate::settings::is_open(state)
        && state.window.settings.section == crate::settings::Section::Machines;
    let machines = &mut state.window.machines;
    machines.asking = None;
    let Some(every) = every else {
        return Some(false);
    };
    if let Some(asked_at) = machines.asked_at {
        tx.wake_at(asked_at + every);
    }
    let refused = match reply.parse::<MachinesReadResultMessage>() {
        Some(result) if result.success => {
            let cards: Vec<Card> = result
                .machines
                .iter()
                .map(|reading| {
                    let mut card = Card::of(reading);
                    if whole {
                        if let Some(earlier) = machines.cards.iter().find(|c| c.id == reading.id) {
                            card.samples = earlier.samples.clone();
                        }
                        if card.samples.len() == HISTORY {
                            card.samples.pop_front();
                        }
                        card.samples
                            .push_back(card.vitals.as_ref().map(|v| v.busy_cores as f32));
                    }
                    card
                })
                .collect();
            let shown = if whole {
                cards != machines.cards
            } else if rows {
                !cards
                    .iter()
                    .map(Card::face)
                    .eq(machines.cards.iter().map(Card::face))
            } else {
                button_face(&cards) != button_face(&machines.cards)
            };
            let changed = cards != machines.cards;
            if changed {
                machines.cards = cards;
            }
            let cleared = machines.refused.take().is_some();
            if changed || cleared {
                machines.revision += 1;
            }
            return Some(shown || cleared);
        }
        Some(result) => result
            .error
            .unwrap_or_else(|| "the home could not read its machines".to_owned()),
        None => reply.body["error"]
            .as_str()
            .unwrap_or("the home could not read its machines")
            .to_owned(),
    };
    let changed = machines.refused.as_deref() != Some(refused.as_str());
    if changed {
        machines.refused = Some(refused);
        machines.revision += 1;
    }
    Some(changed)
}
