use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use attn_machine::machinehealth;
use attn_protocol::{MachineReading, MachineVitals};

use super::repository_resolve::{FoundRepository, checkouts_of, clones_among};

/// How long a routed start waits for the machines' readings and clone scans before it picks among those that answered.
/// Go's own number. Measured 2026-12-05, a home on oma with outposts ai-sandbox and attn-linux: spawn_session to the
/// stored session took 32-82 ms over 14 runs with every machine answering, and 1.01-1.04 s with one stalled.
pub const ROUTED_PICK_WITHIN: Duration = Duration::from_secs(1);

const UNREACHABLE: &str = "unreachable";

/// Which machines can start the agent, by the id of the machine. A machine that did not answer is not in it.
pub type Offers = HashMap<String, Result<(), String>>;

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
