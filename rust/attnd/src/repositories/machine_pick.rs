use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::command::HandlerError;
use attn_git::git::Identity;
use attn_machine::machinehealth;
use attn_protocol::{MachineReading, MachineVitals, RepositoryScan};
use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use tokio::sync::mpsc;

use super::repository_places::pin_of;
use super::repository_resolve::Scans;
use super::repository_resolve::{FoundRepository, checkouts_of, clones_among};
use crate::daemon::Daemon;
use crate::delegation::delegation_routing::StartReservation;
use crate::machines::awaited::{HERE, REACHABLE, UNREACHABLE, answered_point};

/// How long a routed start waits for the machines' readings and clone scans before it picks among those that answered.
/// Go's own number. Measured 2026-12-05, a home on oma with outposts ai-sandbox and attn-linux: spawn_session to the
/// stored session took 32-82 ms over 14 runs with every machine answering, and 1.01-1.04 s with one stalled.
pub const ROUTED_PICK_WITHIN: Duration = Duration::from_secs(1);

pub const ROUTED_PICK_TIMER: &str = "routed-pick";

/// Which machines can start the agent, by the id of the machine. A machine that did not answer is not in it.
pub type Offers = HashMap<String, Result<(), String>>;

pub type Answers<T> = HashMap<String, Result<T, String>>;

/// What every machine within reach was asked at once.
pub struct Asked<T> {
    pending: usize,
    replies: mpsc::UnboundedReceiver<(String, Result<T, String>)>,
}

impl<T> Asked<T> {
    /// The answers of the machines that did so before the context ended.
    pub async fn answers(mut self, ctx: &CancelCtx) -> Answers<T> {
        let mut answers = Answers::new();
        for _ in 0..self.pending {
            tokio::select! {
                biased;
                Some((host, answer)) = self.replies.recv() => {
                    answers.insert(host, answer);
                }
                _ = ctx.done() => break,
                else => break,
            }
        }
        answers
    }
}

pub fn within_reach(reading: &MachineReading) -> bool {
    [HERE, REACHABLE].contains(&&reading.reach[..])
}

impl Daemon {
    pub fn ask_machines<T: Send + 'static, F>(
        &self,
        readings: &[MachineReading],
        name: &'static str,
        ask: impl Fn(String) -> F,
    ) -> Asked<T>
    where
        F: Future<Output = Result<T, String>> + Send + 'static,
    {
        let (reply, replies) = mpsc::unbounded_channel();
        let mut pending = 0;
        for reading in readings.iter().filter(|reading| within_reach(reading)) {
            let (host, answered) = (reading.id.clone(), answered_point(name, reading));
            let (asking, reply) = (ask(host.clone()), reply.clone());
            let started = self.life.go(name, async move {
                let answer = asking.await;
                let _ = reply.send((host, answer));
                pausepoint::at(&answered).await;
            });
            pending += usize::from(started);
        }
        Asked { pending, replies }
    }

    /// The clones of the machines that listed them before the context ended, and the ids of those that still do.
    pub async fn scan_answering(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        readings: &[MachineReading],
    ) -> (Answers<RepositoryScan>, Vec<String>) {
        let asked = self.ask_machines(readings, "repositoryScan", |host| {
            let (d, ctx) = (self.clone(), ctx.clone());
            async move { d.scan_machine(&ctx, &host).await }
        });
        let mut answers = asked.answers(ctx).await;
        if let Some(ended) = ctx.err().map(|err| err.to_string()) {
            answers.retain(|_, answer| answer.as_ref().err() != Some(&ended));
        }
        let listing = readings.iter().filter(|reading| within_reach(reading));
        let listing = listing.filter(|reading| !answers.contains_key(&reading.id));
        let listing = listing.map(|reading| reading.id.clone()).collect();
        (answers, listing)
    }
}

/// Asks a machine whether it can start the agent.
pub type AskOffer<'a> =
    &'a (dyn Fn(CancelCtx, String) -> BoxFuture<Result<(), String>> + Send + Sync);

/// The machine that a start by repository goes to.
pub struct RoutedPick {
    pub host: String,
    pub found: FoundRepository,
    pub reason: String,
    /// None when there was nothing to choose.
    pub reservation: Option<StartReservation>,
}

impl Daemon {
    /// Picks the machine for a start in the repository: the one it is pinned to, else the least busy one of the pool.
    /// `pool` is None for all machines, and `offers` is None when any machine can start the agent.
    pub async fn route_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &Identity,
        offers: Option<AskOffer<'_>>,
        pool: Option<&[String]>,
        tie_to: &str,
    ) -> Result<RoutedPick, HandlerError> {
        let mut found = FoundRepository {
            identity: id.clone(),
            scans: Scans::new(),
        };
        let only = |host: String, reason: &str, found| RoutedPick {
            host,
            found,
            reason: reason.into(),
            reservation: None,
        };
        if let Some(pin) = pin_of(&self.store.repository_choices().await?, id) {
            return Ok(only(pin, "the repository is pinned there", found));
        }
        let mut readings = self.machine_readings(|_| true).await?;
        if let Some(pool) = pool {
            readings.retain(|reading| pool.contains(&reading.id));
        }
        match &readings[..] {
            [] => return Err("the pool holds no machine".into()),
            [one] => {
                let host = one.id.clone();
                return Ok(only(host, "the only machine of its pool", found));
            }
            _ => {}
        }
        let answering = self.answering_within(ctx, ROUTED_PICK_TIMER, ROUTED_PICK_WITHIN);
        let ctx = &answering.ctx;
        let scanned = self.ask_machines(&readings, "repositoryScan", |host| {
            let (d, ctx) = (self.clone(), ctx.clone());
            async move { d.scan_machine(&ctx, &host).await }
        });
        let offered = offers.map(|offers| {
            self.ask_machines(&readings, "agentOffer", |host| offers(ctx.clone(), host))
        });
        self.answer_vitals(ctx, &mut readings, true).await;
        for (host, scan) in scanned.answers(ctx).await {
            if let Ok(scan) = scan {
                found.scans.insert(host, scan);
            }
        }
        let offered = match offered {
            Some(offered) => Some(offered.answers(ctx).await),
            None => None,
        };
        let picked = self.reserve_start(|in_flight| {
            count_in_flight(&mut readings, in_flight);
            pick_machine(&readings, &found, offered.as_ref(), tie_to)
        });
        let (reservation, reason) = picked.await?;
        Ok(RoutedPick {
            host: reservation.host.clone(),
            found,
            reason,
            reservation: Some(reservation),
        })
    }
}

struct Candidate<'a> {
    reading: &'a MachineReading,
    vitals: &'a MachineVitals,
    load: f64,
    clone: bool,
}

fn agents_per_cores(live: i64, vitals: &MachineVitals) -> String {
    let agents = if live == 1 { "agent" } else { "agents" };
    format!("{live} {agents} on {} cores", vitals.capacity.cores)
}

/// The least busy machine that can start the agent, and why. With equal load, one that has a clone goes first, then
/// `tie_to`, then the one with the most free memory. `offers` is None when any machine can start the agent.
pub fn pick_machine(
    readings: &[MachineReading],
    found: &FoundRepository,
    offers: Option<&Offers>,
    tie_to: &str,
) -> Result<(String, String), String> {
    let mut candidates = Vec::new();
    let mut dropped = Vec::new();
    for reading in readings {
        let name = &reading.name;
        let unfit = [UNREACHABLE, machinehealth::STRAINED];
        let vitals = reading.vitals.as_ref();
        let Some(vitals) = vitals.filter(|_| !unfit.contains(&&reading.health[..])) else {
            let reason = reading.reason.as_deref().unwrap_or_default();
            dropped.push(format!("{name} is {}: {reason}", reading.health));
            continue;
        };
        let Some(scan) = found.scans.get(&reading.id) else {
            dropped.push(format!("{name} did not list its clones"));
            continue;
        };
        let offer = offers.map(|offers| offers.get(&reading.id));
        if let Some(None | Some(Err(_))) = offer {
            let why = match offer {
                Some(Some(Err(why))) => why,
                _ => "it did not answer",
            };
            dropped.push(format!("{name} cannot start the agent: {why}"));
            continue;
        }
        candidates.push(Candidate {
            reading,
            vitals,
            load: reading.agents.live as f64 / vitals.capacity.cores.max(1) as f64,
            clone: !clones_among(&checkouts_of(scan, &found.identity)).is_empty(),
        });
    }
    let picked = candidates.iter().min_by(|a, b| {
        let tied = |of: &Candidate| of.reading.id == tie_to;
        let by_load = a.load.total_cmp(&b.load);
        by_load
            .then_with(|| b.clone.cmp(&a.clone))
            .then_with(|| tied(b).cmp(&tied(a)))
            .then_with(|| b.vitals.memory_available.cmp(&a.vitals.memory_available))
    });
    let Some(picked) = picked else {
        let (id, dropped) = (&found.identity, dropped.join("; "));
        return Err(format!("no machine can start {id}: {dropped}"));
    };
    let mut reason = agents_per_cores(picked.reading.agents.live, picked.vitals);
    let others = candidates.iter();
    for other in others.filter(|other| other.reading.id != picked.reading.id) {
        let agents = agents_per_cores(other.reading.agents.live, other.vitals);
        reason += &format!(". {} has {agents}", other.reading.name);
    }
    for why in dropped {
        reason += &format!(". {why}");
    }
    Ok((picked.reading.id.clone(), reason))
}

/// Adds the starts that were given to a machine and that its reading does not count yet.
pub fn count_in_flight(readings: &mut [MachineReading], in_flight: &BTreeMap<String, i64>) {
    for reading in readings {
        reading.agents.live += in_flight.get(&reading.id).copied().unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use attn_git::git::parse_identity;
    use attn_protocol::RepositoryScan;
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Values {
        picks: Vec<Case>,
    }

    #[derive(Deserialize)]
    struct Case {
        tie_to: String,
        offers: Option<HashMap<String, String>>,
        readings: Vec<MachineReading>,
        scans: BTreeMap<String, RepositoryScan>,
        picked: String,
        reason: String,
        refusal: String,
    }

    #[test]
    fn the_machine_is_picked_as_go_does() {
        let values: Values =
            serde_json::from_str(include_str!("../../testdata/repositories.json")).unwrap();
        for case in values.picks {
            let found = FoundRepository {
                identity: parse_identity("github.com/o/r").unwrap(),
                scans: case.scans,
            };
            let answer = |refusal: String| match refusal.is_empty() {
                true => Ok(()),
                false => Err(refusal),
            };
            let offers = case.offers.map(|offers| {
                let offers = offers.into_iter();
                offers
                    .map(|(host, refusal)| (host, answer(refusal)))
                    .collect()
            });
            let picked = pick_machine(&case.readings, &found, offers.as_ref(), &case.tie_to);
            let want = match case.refusal.is_empty() {
                true => Ok((case.picked, case.reason)),
                false => Err(case.refusal),
            };
            assert_eq!(picked, want);
        }
    }
}
