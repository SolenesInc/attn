use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_foundation::setting::GARDEN_V2_ENABLED;
use attn_garden::garden::{Bed, HarvestCondition, PlotTree, Seed, Seeds, effective_bed_id, ready};
use attn_protocol::{SeedEdge, SeedHarvestCondition, SeedPlotProgress, SeedRow, SeedVar};
use attn_rt::golang;
use attn_store::WatchedPullRequest;

use super::checks::tally_wire;
use super::error::Result;
use super::parties::Parties;
use super::seeds::{GardenBeds, GardenSeeds, Stamp};
use crate::daemon::Daemon;

/// The garden of a profile and the agents it names, as they were at one read.
#[derive(Default)]
pub struct GardenRead {
    pub garden: Arc<GardenSeeds>,
    pub parties: Parties,
    beds: Arc<GardenBeds>,
    pub ready: HashSet<String>,
    pub watches: HashMap<String, Vec<WatchedPullRequest>>,
    /// Whether beds and pulses are shown.
    v2: bool,
}

/// A bed's id and name.
type BedShown = (Option<String>, Option<String>);

fn shown(text: &str) -> Option<String> {
    Some(text.to_string()).filter(|text| !text.is_empty())
}

impl Daemon {
    pub async fn read_garden(&self, profile: &str) -> Result<GardenRead> {
        let all = self.remembered_garden_seeds().await?;
        let parties = self.read_parties().await?;
        let watches = match parties.any_open_wait() {
            true => self.store.pull_request_watches_to_waiting_seeds().await?,
            false => HashMap::new(),
        };
        let v2 = self.is_on(&GARDEN_V2_ENABLED);
        let beds = match v2 {
            true => self.beds_in_profile(profile).await?,
            false => Arc::default(),
        };
        let garden = all.in_profile(profile);
        let ready = ready(&garden.seeds, |seed| parties.claim_holds(seed));
        Ok(GardenRead {
            ready: ready.iter().map(|seed| seed.id.clone()).collect(),
            garden,
            parties,
            beds,
            watches,
            v2,
        })
    }

    pub async fn read_garden_around(&self, seed: &Seed) -> GardenRead {
        self.read_garden(&seed.profile_id)
            .await
            .unwrap_or_else(|err| {
                self.logf(&format!(
                    "garden: reading the garden around {}: {err}",
                    seed.id
                ));
                GardenRead {
                    v2: self.is_on(&GARDEN_V2_ENABLED),
                    ..GardenRead::default()
                }
            })
    }

    pub async fn seed_rows(
        self: &Arc<Self>,
        read: &GardenRead,
        seeds: &[Arc<Seed>],
    ) -> Vec<SeedRow> {
        let mut rows = Vec::with_capacity(seeds.len());
        for seed in seeds {
            rows.push(self.seed_row(read, seed, read.stamp(&seed.id)).await);
        }
        rows
    }

    pub async fn seed_row(
        self: &Arc<Self>,
        read: &GardenRead,
        seed: &Seed,
        stamp: Stamp,
    ) -> SeedRow {
        let (bed_id, bed) = read.effective_bed(seed);
        let (pulse, pulse_at) = read.pulse(seed);
        SeedRow {
            automation_id: Some(seed.automation_id).filter(|id| *id > 0),
            bed,
            bed_id,
            check_tally: tally_wire(read.plots().effective_check_tally(&seed.id)),
            claimed: read.parties.claim_holds(seed),
            created_at: golang::rfc3339(stamp.created_at),
            edges: edges_wire(seed),
            harvest_when: harvest_condition_view(&read.parties, seed.harvest_when.as_ref()),
            id: seed.id.clone(),
            plot_progress: read.progress(&seed.id),
            profile_id: seed.profile_id.clone(),
            pulse,
            pulse_at,
            ready: read.ready.contains(&seed.id),
            status: seed.status.clone(),
            step_slug: seed.step_slug.clone(),
            tender: seed.tender.as_ref().map(|tender| read.parties.view(tender)),
            title: seed.title.clone(),
            updated_at: golang::rfc3339(stamp.updated_at),
            wait: self.wait_view(read, seed).await,
        }
    }

    /// The seeds as the app is told of them, before their bodies are added.
    pub async fn seeds_without_bodies(
        self: &Arc<Self>,
        read: &GardenRead,
        seeds: &[Arc<Seed>],
    ) -> Vec<attn_protocol::Seed> {
        let mut wire = Vec::with_capacity(seeds.len());
        for seed in seeds {
            let stamp = read.stamp(&seed.id);
            wire.push(self.seed_without_body(read, seed, stamp).await);
        }
        wire
    }

    pub async fn seed_without_body(
        self: &Arc<Self>,
        read: &GardenRead,
        seed: &Seed,
        stamp: Stamp,
    ) -> attn_protocol::Seed {
        let plot_progress = read.progress(&seed.id);
        let hidden = plot_progress.as_ref().map(|_| {
            let children = read.plots().children(&seed.id);
            children
                .filter(|child| read.plots().is_hidden_closed(child))
                .count() as i64
        });
        let changed_at = seed.state_changed_at.trim();
        let (bed_id, bed) = read.effective_bed(seed);
        let (pulse, pulse_at) = read.pulse(seed);
        attn_protocol::Seed {
            authorization: self
                .seed_authorization_view(&read.parties, seed.authorization.as_ref())
                .await,
            automation_id: Some(seed.automation_id).filter(|id| *id > 0),
            bed,
            bed_id,
            body: String::new(),
            body_doc_json: None,
            checks: read.checks(&seed.id),
            claimed: read.parties.claim_holds(seed),
            continuation: None,
            created_at: golang::rfc3339(stamp.created_at),
            edges: edges_wire(seed),
            gate: seed.gate,
            harvest_when: harvest_condition_view(&read.parties, seed.harvest_when.as_ref()),
            hidden_closed_children: hidden,
            id: seed.id.clone(),
            last_execution_id: shown(seed.last_execution_id.trim()),
            planter: read.parties.actor(seed.planter.as_ref()),
            plot_progress,
            profile_id: seed.profile_id.clone(),
            pulse,
            pulse_at,
            ready: read.ready.contains(&seed.id),
            reason: shown(&seed.reason),
            rev: stamp.rev,
            shared_checks: read.shared_checks(&seed.id),
            state_changed_at: match changed_at {
                "" => golang::rfc3339_nano(stamp.updated_at),
                at => at.into(),
            },
            state_changed_at_exact: !changed_at.is_empty(),
            status: seed.status.clone(),
            step_slug: seed.step_slug.clone(),
            template: seed.template,
            tender: seed.tender.as_ref().map(|tender| read.parties.view(tender)),
            title: seed.title.clone(),
            updated_at: golang::rfc3339(stamp.updated_at),
            vars: seed.vars.iter().map(var_wire).collect(),
            wait: self.wait_view(read, seed).await,
        }
    }
}

impl GardenRead {
    pub fn with_seed(self, next: &Seed, stamp: Stamp) -> GardenRead {
        GardenRead {
            garden: self.garden.with_seed(next, stamp),
            ..self
        }
    }

    pub fn seeds(&self) -> &Seeds {
        &self.garden.seeds
    }

    pub fn plots(&self) -> &PlotTree {
        &self.garden.plots
    }

    pub fn stamp(&self, id: &str) -> Stamp {
        let never = Stamp {
            rev: 0,
            created_at: golang::zero_time(),
            updated_at: golang::zero_time(),
        };
        self.garden.stamps.get(id).copied().unwrap_or(never)
    }

    fn bed_shown(&self, id: &str) -> BedShown {
        let bed = self.beds.by_id(id).filter(|_| !id.is_empty());
        (
            bed.map(|bed| bed.id.clone()),
            bed.map(|bed| bed.name.clone()),
        )
    }

    pub fn effective_bed(&self, seed: &Seed) -> BedShown {
        if self.beds.beds.is_empty() {
            return (None, None);
        }
        self.bed_shown(effective_bed_id(seed, self.plots()))
    }

    /// The bed that a seed is assigned to itself.
    pub fn own_bed(&self, seed: &Seed) -> Option<&Bed> {
        self.beds
            .by_id(&seed.bed_id)
            .filter(|_| !seed.bed_id.is_empty())
    }

    /// The bed of a seed that is in no plot, or the empty string.
    pub fn root_bed(&self, root: &Seed) -> String {
        self.bed_shown(&root.bed_id).0.unwrap_or_default()
    }

    fn pulse(&self, seed: &Seed) -> (Option<String>, Option<String>) {
        let pulse = shown(&seed.pulse).filter(|_| self.v2);
        let at = pulse.as_ref().and_then(|_| shown(&seed.pulse_at));
        (pulse, at)
    }

    pub fn progress(&self, id: &str) -> Option<SeedPlotProgress> {
        let progress = self.plots().progress(id, &self.ready);
        (progress.total > 0).then(|| SeedPlotProgress {
            blocked: progress.blocked as i64,
            checks: tally_wire(progress.checks),
            done: progress.done as i64,
            growing: progress.growing as i64,
            parked: progress.parked as i64,
            ready: progress.ready as i64,
            total: progress.total as i64,
            withered: progress.withered as i64,
        })
    }
}

fn edges_wire(seed: &Seed) -> Vec<SeedEdge> {
    let edges = seed.edges.iter().map(|edge| SeedEdge {
        kind: edge.kind.clone(),
        to: edge.to.clone(),
    });
    edges.collect()
}

fn var_wire(var: &attn_garden::garden::Var) -> SeedVar {
    SeedVar {
        default: shown(&var.default),
        description: shown(&var.description),
        r#enum: Some(var.choices.clone()).filter(|choices| !choices.is_empty()),
        name: var.name.clone(),
        pattern: shown(&var.pattern),
        required: var.required.then_some(true),
    }
}

pub fn harvest_condition_view(
    parties: &Parties,
    condition: Option<&HarvestCondition>,
) -> Option<SeedHarvestCondition> {
    condition.map(|condition| SeedHarvestCondition {
        checked_at: None,
        pull_request: condition.pull_request.clone(),
        reason: Some(condition.reason.clone()),
        set_at: condition.set_at.clone(),
        set_by: parties.actor(condition.set_by.as_ref()),
        url: condition.url.clone(),
    })
}
