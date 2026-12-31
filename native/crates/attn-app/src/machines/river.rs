//! The river over the Machines tile's list: where in time it stands, what the reader points at,
//! and each machine's channel.

use attn_protocol::MachineHealth;
use attn_ui::Tokens;
use attn_ui::blocks::{Channel, Monitor, River, Spot, Stream};
use rune::{Color, Tx};

use super::processes::{FILTER, Listing, Owner, Sort};
use super::recording::{self, GAP, REST};
use super::{Card, ProfileState, Scope};
use crate::State;

/// How far apart two readings are drawn: far enough that a curve between them shows its shape.
const READING: f32 = 8.0;
const READINGS_EVERY: f32 = 10.0;
/// An arrow moves the river by this share of what it shows.
const STEP: f64 = 0.2;
/// Below this mean, in cores or gigabytes, an agent's stream is too thin to have a name beside
/// it. Its row in the list says what it uses.
const NAMED: [f32; 2] = [0.12, 0.4];
/// How far an agent's ink is mixed towards the text when it flows beside another of its work.
const BESIDE: f32 = 0.2;

#[derive(Default)]
pub(crate) struct Flow {
    /// When the river's right edge is, once the reader moved it into the past.
    pub(super) until: Option<f64>,
    dragged_from: f64,
    pub(super) pointed: Option<Pointed>,
    /// When the last answer came, on this window's clock.
    pub(super) now: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Pointed {
    pub(super) ago: f32,
    pub(super) stream: Option<(String, String)>,
}

pub(super) fn names(size: [f32; 2]) -> f32 {
    River::<State>::names_room(Monitor::picture_room(size)[0])
}

fn span(size: [f32; 2]) -> f32 {
    let water = Monitor::picture_room(size)[0] - names(size);
    (water / READING * READINGS_EVERY).max(READINGS_EVERY)
}

impl ProfileState {
    pub(super) fn ends(&self) -> f64 {
        self.river.until.unwrap_or(self.river.now)
    }

    pub(super) fn starts(&self, size: [f32; 2]) -> f64 {
        self.ends() - f64::from(span(size))
    }

    fn move_to(&mut self, until: f64, size: [f32; 2], revision: &mut u64) {
        let span = f64::from(span(size));
        let oldest = (self.recordings.values())
            .filter_map(recording::Recording::oldest)
            .fold(self.river.now, f64::min);
        let until = until.clamp((oldest + span).min(self.river.now), self.river.now);
        self.river.until = (until < self.river.now).then_some(until);
        *revision += 1;
    }
}

pub(super) fn step(state: &mut State, back: f64) -> bool {
    let profile = &mut state.window.profile.machines;
    if !profile.table.filter.text.is_empty() {
        return false;
    }
    let size = state.window.machines.size;
    let by = back * STEP * f64::from(span(size));
    profile.move_to(
        profile.ends() - by,
        size,
        &mut state.window.machines.revision,
    );
    true
}

pub(super) fn back_to_now(state: &mut State, tx: &mut Tx) {
    state.window.profile.machines.river.until = None;
    state.window.machines.revision += 1;
    tx.focus_and_reveal(FILTER, false);
}

pub(super) fn drag(state: &mut State, seconds: f32, starts: bool) {
    let profile = &mut state.window.profile.machines;
    if starts {
        profile.river.dragged_from = profile.ends();
    }
    if seconds != 0.0 {
        profile.river.pointed = None;
        let size = state.window.machines.size;
        profile.move_to(
            profile.river.dragged_from - f64::from(seconds),
            size,
            &mut state.window.machines.revision,
        );
    }
}

pub(super) fn point(state: &mut State, host: &str, spot: Option<Spot>) {
    let profile = &mut state.window.profile.machines;
    let pointed = spot.map(|spot| Pointed {
        ago: spot.ago,
        stream: spot.stream.map(|stream| (host.to_owned(), stream)),
    });
    if profile.river.pointed != pointed {
        profile.river.pointed = pointed;
        state.window.machines.revision += 1;
    }
}

pub(super) fn said(sort: Sort, measure: f32) -> String {
    match sort {
        Sort::Cpu => format!("{measure:.1}"),
        Sort::Memory => super::view::resident(Some((f64::from(measure) * 1e9) as i64)),
    }
}

pub(super) fn whole(card: &Card, sort: Sort) -> f32 {
    card.vitals.as_ref().map_or(1.0, |v| match sort {
        Sort::Cpu => v.cores as f32,
        Sort::Memory => v.memory as f32 / 1e9,
    })
}

/// The ink an agent flows in: its work's, or the one every other agent shares.
fn ink(work: Option<usize>, beside: bool, t: &Tokens) -> Color {
    let ink = work.map_or(t.text_dimmed, |work| attn_ui::colors::stream_inks(t)[work]);
    if beside {
        attn_ui::colors::mix_srgb(ink, t.text_primary, BESIDE)
    } else {
        ink
    }
}

/// The ink a group's row leads with: its agent's in the river, or that of everything else.
pub(super) fn ink_of(machines: &ProfileState, owner: &Owner, t: &Tokens) -> Color {
    match owner {
        Owner::Session { id, .. } => ink(machines.works.of(id), false, t),
        _ => t.border,
    }
}

fn seen(listing: Option<&Listing>, holds: impl Fn(&Owner) -> bool) -> bool {
    listing.is_some_and(|listing| listing.groups.iter().any(|group| holds(&group.owner)))
}

/// The water of `card`'s machine as the river draws it: its agents by work, the first of each to
/// flow on top, and under them everything else.
pub(super) fn channel(machines: &ProfileState, size: [f32; 2], card: &Card, t: &Tokens) -> Channel {
    let sort = machines.table.sort;
    let (from, to) = (machines.starts(size), machines.ends());
    let lost = card.health == MachineHealth::Unreachable;
    let live = (!lost).then_some(card);
    let empty = recording::Recording::default();
    let recording = machines.recordings.get(&card.id).unwrap_or(&empty);
    let water = recording.water(sort, [from, to], live);

    let table = &machines.table;
    let picked = (table.picked_owner())
        .filter(|(host, _)| *host == card.id)
        .map(|(_, owner)| match owner {
            Owner::Session { .. } => owner.key(),
            _ => REST.to_owned(),
        });
    let pointed = machines.river.pointed.as_ref();
    let over = pointed.and_then(|pointed| pointed.stream.as_ref());
    let filters = !table.filter.text.trim().is_empty();
    let steps_back = |key: &str, work: Option<usize>, held: bool| {
        if let Some((host, stream)) = over {
            return *host != card.id || stream != key;
        }
        if table.picked.is_some() {
            return picked.as_deref() != Some(key);
        }
        match &machines.scope {
            Some(Scope::Work(root)) => !(machines.works.inked())
                .any(|(ink, inked)| inked.root == *root && Some(ink) == work),
            _ => filters && !held,
        }
    };

    let named = NAMED[usize::from(sort == Sort::Memory)];
    let mut rest = water.whole.clone();
    let mut flows: Vec<(Option<usize>, Stream)> = Vec::new();
    let mut agents: Vec<_> = (water.agents.into_iter())
        .filter(|(_, points)| points.iter().any(|&p| p > 0.0))
        .map(|(used, points)| (machines.works.of(&used.id), used, points))
        .collect();
    agents.sort_by_key(|(work, ..)| work.unwrap_or(usize::MAX));
    let mut beside = false;
    for (work, used, points) in agents {
        for (rest, point) in rest.iter_mut().zip(&points) {
            *rest = (*rest - point).max(0.0);
        }
        beside = flows.last().is_some_and(|(above, _)| *above == work) && !beside;
        let key = used.key();
        let mean = points.iter().sum::<f32>() / points.len().max(1) as f32;
        let picked = picked.as_deref() == Some(key.as_str());
        let held = seen(table.listing(&card.id), |owner| owner.key() == key);
        flows.push((
            work,
            Stream {
                name: used.name.clone(),
                ink: ink(work, beside, t),
                value: (picked || mean >= named).then(String::new),
                quiet: false,
                picked,
                faded: steps_back(&key, work, held),
                points,
                key,
            },
        ));
    }
    let held = seen(table.listing(&card.id), |owner| {
        !matches!(owner, Owner::Session { .. })
    });
    let mut streams: Vec<Stream> = flows.into_iter().map(|(_, stream)| stream).collect();
    streams.push(Stream {
        key: REST.to_owned(),
        name: "Everything else".to_owned(),
        ink: t.border,
        value: (!rest.is_empty()).then(String::new),
        quiet: true,
        picked: picked.as_deref() == Some(REST),
        faded: steps_back(REST, None, held),
        points: rest,
    });

    let ago: Vec<f32> = water.at.iter().map(|&at| (to - at) as f32).collect();
    let recorded_all = recording.oldest().is_some_and(|oldest| oldest <= from);
    let last_read = recording
        .newest()
        .map(|newest| ((machines.river.now - newest) as f32).max(0.0));
    let mut channel = Channel {
        key: format!("machines.river.{}", card.id),
        label: format!("What each agent used on {}", card.name),
        whole: whole(card, sort),
        span: (to - from) as f32,
        gap: GAP as f32,
        streams,
        bank: match card.health {
            MachineHealth::Strained | MachineHealth::Unreachable => super::ink(&card.health, t),
            _ => t.border,
        },
        cursor: pointed.map(|pointed| pointed.ago),
        dry: lost.then(|| dry(card, last_read)),
        before: (!recorded_all && !lost).then(|| {
            if recording.oldest().is_none() && ago.is_empty() {
                format!("Asking {}…", card.name)
            } else {
                "not recorded".to_owned()
            }
        }),
        ago,
    };
    let at = channel.cursor.unwrap_or(0.0);
    for i in 0..channel.streams.len() {
        let measure = channel.measure(&channel.streams[i], at);
        if let Some(value) = &mut channel.streams[i].value {
            *value = said(sort, measure);
        }
    }
    channel
}

fn dry(card: &Card, last: Option<f32>) -> Vec<String> {
    let mut lines = match last {
        Some(ago) => vec!["Last reading".to_owned(), format!("{} ago", long(ago))],
        None => vec!["No reading yet".to_owned()],
    };
    lines.push(match card.live {
        1 => "1 agent there".to_owned(),
        n => format!("{n} agents there"),
    });
    lines
}

pub(super) fn long(seconds: f32) -> String {
    if seconds < 90.0 {
        format!("{seconds:.0} s")
    } else {
        format!("{:.0} min", seconds / 60.0)
    }
}

/// What was left of the measure the river does not draw, in cores or bytes, where the reader
/// points or went back to.
pub(super) fn earlier(machines: &ProfileState, card: &Card) -> Option<f64> {
    let river = &machines.river;
    if river.until.is_none() && river.pointed.is_none() {
        return None;
    }
    let at = machines.ends() - river.pointed.as_ref().map_or(0.0, |p| f64::from(p.ago));
    let vitals = card.vitals.as_ref()?;
    let [cores, gigabytes] = machines.recordings.get(&card.id)?.read_at(at)?;
    Some(match machines.table.sort {
        Sort::Cpu => vitals.memory as f64 - f64::from(gigabytes) * 1e9,
        Sort::Memory => vitals.cores as f64 - f64::from(cores),
    })
}

/// What a machine's heading says is used now, or where the reader points.
pub(super) fn used(channel: &Channel) -> f32 {
    let at = channel.cursor.unwrap_or(0.0);
    (channel.streams.iter())
        .map(|stream| channel.measure(stream, at))
        .sum()
}
