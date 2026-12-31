//! What each machine recorded of its own load, and what it says of it now: the river's water.

use attn_client::Reply;
use attn_protocol::{MachineHealth, MachineLoad, MachineLoadMessage, MachineLoadResultMessage};
use rune::Tx;

use super::Card;
use super::processes::{Listing, Owner, Sort};
use crate::State;

/// A machine records itself this often, so asking more often answers nothing new.
const EVERY: f64 = 10.0;
/// Two readings further apart than this had a missed one between them, so nothing is known there.
pub(super) const GAP: f64 = 25.0;
/// How long a machine keeps a reading.
const KEPT: f64 = 3600.0;
/// A machine's clock and this window's drift apart by less than this between two answers of a
/// machine that stays awake; the offset holds until then, so that the river never trembles.
const DRIFT: f64 = 2.0;

pub(super) const REST: &str = "rest";

/// What one agent used at each reading of a [`Recording`].
#[derive(Clone, Debug)]
pub(super) struct Used {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) cores: Vec<f32>,
    pub(super) memory: Vec<f32>,
    now: [f32; 2],
}

impl Used {
    fn new(owner: &Owner, readings: usize) -> Option<Used> {
        let Owner::Session { id, name } = owner else {
            return None;
        };
        Some(Used {
            id: id.clone(),
            name: name.clone(),
            cores: vec![0.0; readings],
            memory: vec![0.0; readings],
            now: [0.0; 2],
        })
    }

    pub(super) fn key(&self) -> String {
        Owner::session_key(&self.id)
    }
}

/// One machine's readings, oldest first, its times on this window's clock less `offset`.
#[derive(Clone, Debug, Default)]
pub(super) struct Recording {
    offset: Option<f64>,
    at: Vec<f64>,
    cores: Vec<f32>,
    memory: Vec<f32>,
    agents: Vec<Used>,
    listed_at: Option<f64>,
    asked_at: Option<f64>,
    asking: Option<String>,
}

/// What a machine's river draws from one [`Recording`] in some span of time: when each reading
/// was, the whole machine's measure then, and each agent's, in cores or gigabytes.
pub(super) struct Water<'a> {
    pub(super) at: Vec<f64>,
    pub(super) whole: Vec<f32>,
    pub(super) agents: Vec<(&'a Used, Vec<f32>)>,
}

fn gigabytes(megabytes: i64) -> f32 {
    megabytes as f32 / 1000.0
}

impl Recording {
    fn hear(&mut self, load: &MachineLoad, now: f64) {
        let seconds = |ms: i64| ms as f64 / 1000.0;
        let offset = now - seconds(load.now_ms);
        if self.offset.is_none_or(|held| (held - offset).abs() > DRIFT) {
            self.offset = Some(offset);
        }
        let before = self.at.len();
        self.at.extend(load.at_ms.iter().map(|&at| seconds(at)));
        self.cores.extend(load.cpu_cores.iter().map(|&c| c as f32));
        self.memory
            .extend(load.memory_mb.iter().map(|&m| gigabytes(m)));
        let readings = self.at.len();
        for owned in &load.owners {
            let owner = Owner::named(owned.owner.as_ref());
            let Some(used) = self.used(&owner, before) else {
                continue;
            };
            used.cores.extend(owned.cpu_cores.iter().map(|&c| c as f32));
            used.memory
                .extend(owned.memory_mb.iter().map(|&m| gigabytes(m)));
        }
        let oldest = seconds(load.now_ms) - KEPT;
        let gone = self.at.partition_point(|&at| at < oldest);
        self.at.drain(..gone);
        self.cores.drain(..gone);
        self.memory.drain(..gone);
        for used in &mut self.agents {
            used.cores.resize(readings, 0.0);
            used.memory.resize(readings, 0.0);
            used.cores.drain(..gone);
            used.memory.drain(..gone);
        }
        self.agents
            .retain(|used| used.memory.iter().chain(&used.now).any(|&m| m > 0.0));
    }

    fn used(&mut self, owner: &Owner, readings: usize) -> Option<&mut Used> {
        let Owner::Session { id, .. } = owner else {
            return None;
        };
        let at = match self.agents.iter().position(|used| used.id == *id) {
            Some(at) => at,
            None => {
                self.agents.push(Used::new(owner, readings)?);
                self.agents.len() - 1
            }
        };
        Some(&mut self.agents[at])
    }

    /// Takes what the machine's whole process list says each agent uses now.
    pub(super) fn listed(&mut self, listing: &Listing, now: f64) {
        self.listed_at = Some(now);
        for used in &mut self.agents {
            used.now = [0.0; 2];
        }
        let readings = self.at.len();
        for group in &listing.groups {
            if let Some(used) = self.used(&group.owner, readings) {
                used.now = [group.cpu as f32, group.memory as f32 / 1e9];
            }
        }
    }

    fn when(&self, reading: usize) -> f64 {
        self.at[reading] + self.offset.unwrap_or_default()
    }

    pub(super) fn oldest(&self) -> Option<f64> {
        (!self.at.is_empty()).then(|| self.when(0))
    }

    pub(super) fn newest(&self) -> Option<f64> {
        (!self.at.is_empty()).then(|| self.when(self.at.len() - 1))
    }

    /// What the machine used at the last reading before `at`, in cores and gigabytes.
    pub(super) fn read_at(&self, at: f64) -> Option<[f32; 2]> {
        let after = (self.at).partition_point(|&read| read + self.offset.unwrap_or_default() <= at);
        let reading = after.checked_sub(1)?;
        Some([self.cores[reading], self.memory[reading]])
    }

    /// Whether the machine has still to answer for the first time.
    pub(super) fn awaited(&self) -> bool {
        self.offset.is_none() && self.asking.is_some()
    }

    /// Each agent it holds, with the cores it used on average.
    pub(super) fn agents(&self) -> impl Iterator<Item = (&str, f32)> {
        self.agents.iter().map(|used| {
            let mean = used.cores.iter().sum::<f32>() / used.cores.len().max(1) as f32;
            (used.id.as_str(), mean)
        })
    }

    /// The readings that flow between `from` and `to`, with the one before and the one after.
    /// With `now`, the water runs on from the last reading to what the machine says of itself.
    pub(super) fn water(&self, sort: Sort, [from, to]: [f64; 2], now: Option<&Card>) -> Water<'_> {
        let first = (0..self.at.len())
            .take_while(|&i| self.when(i) < from)
            .count()
            .saturating_sub(1);
        let at_to = self
            .at
            .partition_point(|&at| at + self.offset.unwrap_or_default() <= to);
        let last = if at_to == 0 {
            0
        } else {
            self.at.len().min(at_to + 1)
        };
        let range = first.min(last)..last;
        let pick = |of: &'_ Used| match sort {
            Sort::Cpu => (of.cores[range.clone()].to_vec(), of.now[0]),
            Sort::Memory => (of.memory[range.clone()].to_vec(), of.now[1]),
        };
        let mut at: Vec<f64> = range.clone().map(|i| self.when(i)).collect();
        let mut whole = match sort {
            Sort::Cpu => self.cores[range.clone()].to_vec(),
            Sort::Memory => self.memory[range.clone()].to_vec(),
        };
        let mut agents: Vec<(&Used, Vec<f32>)> = Vec::with_capacity(self.agents.len());
        let at_tail = at_to == self.at.len();
        let head = now.filter(|_| at_tail).and_then(|card| {
            let vitals = card.vitals.as_ref()?;
            let listed_at = self.listed_at.filter(|&listed| match at.last() {
                Some(&last) => listed > last && listed - last < GAP && to - last < GAP,
                None => listed <= to && to - listed < GAP,
            })?;
            let measure = match sort {
                Sort::Cpu => vitals.busy_cores as f32,
                Sort::Memory => (vitals.memory - vitals.memory_available) as f32 / 1e9,
            };
            Some((listed_at, measure))
        });
        let tail = head
            .map(|(listed, _)| listed)
            .or_else(|| at.last().copied());
        let runs_on =
            now.is_some() && at_tail && tail.is_some_and(|last| last <= to && to - last < GAP);
        for used in &self.agents {
            let (mut points, listed) = pick(used);
            if head.is_some() {
                points.push(listed);
            }
            if runs_on {
                points.push(points.last().copied().unwrap_or_default());
            }
            agents.push((used, points));
        }
        if let Some((listed, measure)) = head {
            at.push(listed);
            whole.push(measure);
        }
        if runs_on {
            at.push(to);
            whole.push(whole.last().copied().unwrap_or_default());
        }
        Water { at, whole, agents }
    }
}

/// Asks each machine for what it recorded since the last answer, whenever the tile's own asking
/// comes past [`EVERY`].
pub(super) fn poll(state: &mut State, now: f64, shows: bool) {
    if !shows {
        for recording in state.window.profile.machines.recordings.values_mut() {
            recording.asking = None;
        }
        return;
    }
    let hosts: Vec<String> = (state.window.machines.cards.iter())
        .filter(|card| card.health != MachineHealth::Unreachable)
        .map(|card| card.id.clone())
        .collect();
    for host in hosts {
        let recording = state
            .window
            .profile
            .machines
            .recordings
            .entry(host.clone())
            .or_default();
        if recording.asking.is_some() {
            continue;
        }
        if recording.asked_at.is_some_and(|at| now < at + EVERY) {
            continue;
        }
        let since_ms = recording.at.last().map(|&at| (at * 1000.0).round() as i64);
        let request_id = state.next_request_id();
        state.claim_request(&request_id);
        let sent = state.daemon.send(&MachineLoadMessage {
            request_id: Some(request_id.clone()),
            host: host.clone(),
            since_ms,
            ..MachineLoadMessage::new()
        });
        if let Some(recording) = state.window.profile.machines.recordings.get_mut(&host) {
            recording.asked_at = Some(now);
            recording.asking = sent.is_ok().then_some(request_id);
        }
    }
}

pub(super) fn heard(reply: &Reply) -> bool {
    reply.event == "machine_load_result"
        || (reply.event == "command_error" && reply.body["cmd"] == "machine_load")
}

pub(super) fn receive(state: &mut State, reply: &Reply, tx: &mut Tx) -> Option<bool> {
    let now = tx.clock();
    let profile = &mut state.window.profile.machines;
    let recording = profile.recordings.values_mut().find(|recording| {
        recording
            .asking
            .as_ref()
            .is_some_and(|asking| reply.event == "command_error" || *asking == reply.request_id)
    })?;
    recording.asking = None;
    let load = reply
        .parse::<MachineLoadResultMessage>()
        .and_then(|result| result.load);
    let Some(load) = &load else {
        return Some(false);
    };
    recording.hear(load, now);
    Some(profile.flows(now, false, &mut state.window.machines.revision))
}
