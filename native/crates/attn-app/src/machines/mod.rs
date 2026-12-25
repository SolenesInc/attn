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

#[derive(Clone, Copy)]
pub(crate) struct TileReads<'a> {
    pub(crate) machines: &'a Machines,
    pub(crate) logos: &'a crate::harness::logo::Logos,
}
pub(crate) use view::{button, card, health_tag, ink, tile_body};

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

#[derive(Default)]
pub struct Machines {
    pub(crate) cards: Vec<Card>,
    pub(crate) chosen: Option<String>,
    pub(crate) refused: Option<String>,
    asked_at: Option<f64>,
    asking: Option<String>,
    pub(crate) table: processes::Table,
    revision: u64,
    pub(crate) hovered: bool,
    pub(crate) focused: bool,
}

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
    pub(crate) samples: VecDeque<Option<f32>>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Clones {
    pub(crate) count: i64,
    pub(crate) took_ms: i64,
    pub(crate) slow: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Vitals {
    pub(crate) busy_cores: f64,
    pub(crate) cores: i64,
    pub(crate) memory_available: i64,
    pub(crate) memory: i64,
    pub(crate) disk: Option<(i64, i64)>,
    pub(crate) os: String,
    pub(crate) arch: String,
}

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

pub(crate) fn troubled(cards: &[Card]) -> Vec<&Card> {
    let mut troubled: Vec<&Card> = cards.iter().filter(|c| c.health != Health::Ok).collect();
    troubled.sort_by_key(|c| std::cmp::Reverse(c.health.rank()));
    troubled
}

pub(crate) fn bars(cards: &[Card]) -> Vec<&Health> {
    let mut kept: Vec<usize> = (0..cards.len()).collect();
    kept.sort_by_key(|&i| std::cmp::Reverse(cards[i].health.rank()));
    kept.truncate(BARS);
    kept.sort_unstable();
    kept.into_iter().map(|i| &cards[i].health).collect()
}

fn button_face(cards: &[Card]) -> Vec<(&str, &Health)> {
    cards.iter().map(|c| (c.name.as_str(), &c.health)).collect()
}

pub(crate) fn chosen(machines: &Machines) -> Option<&Card> {
    machines
        .chosen
        .as_deref()
        .and_then(|id| machines.cards.iter().find(|c| c.id == id))
        .or_else(|| troubled(&machines.cards).first().copied())
        .or_else(|| machines.cards.first())
}

fn stay_on_chosen(machines: &mut Machines) {
    machines.chosen = chosen(machines).map(|card| card.id.clone());
}

pub(crate) fn choose(state: &mut State, id: &str) {
    let machines = &mut state.window.machines;
    machines.chosen = Some(id.to_owned());
    machines.revision += 1;
    processes::follow(state);
}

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

pub(crate) fn card_of_row<'m>(machines: &'m Machines, row: &str, home: bool) -> Option<&'m Card> {
    machines
        .cards
        .iter()
        .find(|c| if home { c.reach == "here" } else { c.id == row })
}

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
        crate::shell::show_desktop(state, tx);
        crate::desktop::show_leaf(state, &desktop_id, &leaf, tx);
        tx.focus_when_shown(FILTER, true);
        return;
    }
    state.window.machines.chosen = None;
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
            crate::shell::show_desktop(state, tx);
            crate::desktop::show_leaf(state, &desktop, &tile, tx);
            tx.focus_when_shown(FILTER, true);
        },
        tx,
    );
}

pub(crate) fn tile_on_screen(state: &State) -> bool {
    crate::visibility::SurfaceVisibility::layout(state).shows_tile_kind(&state.facts, KIND)
}

fn cadence(state: &State, vis: &crate::visibility::SurfaceVisibility) -> Option<f64> {
    if !enabled(&state.facts)
        || !vis.window_visible
        || state.facts.connection != Connection::Connected
    {
        return None;
    }
    if vis.shows_tile_kind(&state.facts, KIND) {
        return Some(TILE_EVERY);
    }
    state.window.tile.is_none().then_some(BUTTON_EVERY)
}

pub(crate) fn follow(state: &mut State) {
    if !enabled(&state.facts) || state.facts.connection != Connection::Connected {
        state.window.machines.hovered = false;
        state.window.machines.focused = false;
        state
            .window
            .leave_overlay(crate::focus::Overlay::MachinesCard);
    }
}

pub(crate) fn poll(
    state: &mut State,
    now: f64,
    vis: &crate::visibility::SurfaceVisibility,
    tx: &mut Tx,
) {
    let every = cadence(state, vis);
    if every == Some(TILE_EVERY) {
        stay_on_chosen(&mut state.window.machines);
    }
    processes::poll(state, now, every.filter(|&every| every == TILE_EVERY), tx);
    read(state, now, every, tx);
}

pub(crate) fn loading(state: &State) -> bool {
    let machines = &state.window.machines;
    enabled(&state.facts) && machines.cards.is_empty() && machines.refused.is_none()
}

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
    state.claim_request(&request_id);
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

pub(crate) fn reading(reply: &Reply) -> bool {
    reply.event == "machines_read_result"
        || (reply.event == "command_error" && reply.body["cmd"] == "machines_read")
        || processes::listing(reply)
}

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
    let vis = crate::visibility::SurfaceVisibility::of(state, tx);
    let every = cadence(state, &vis);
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
