use std::collections::HashMap;

use attn_foundation::who::Actor;
use attn_garden::garden::events::{CausePayload, EDGE_LINKED, EdgePayload, Occurrence, PLANTED};
use attn_garden::garden::{
    COLLECTION_SEED_BODIES, COLLECTION_SEEDS, Check, Edge, PlotSpec, PlotTree, Seed, SimilarHit,
    Verb, encode_seed_body, new_id, similar, step_slug, validate_check_definitions, validate_plant,
    validate_plot_spec,
};
use attn_protocol::go_values::{
    EDGE_BLOCKS, EDGE_DISCOVERED_FROM, EDGE_PART_OF, REFUSAL_CONFLICT, STATUS_GROWING,
    STATUS_PLANTED,
};
use attn_protocol::{SeedPlantResult, SeedPlotResult, SeedSimilar};
use attn_rt::CancelCtx;
use attn_rt::docstore::{EXPECT_ABSENT, words};
use attn_rt::golang;
use std::sync::Arc;

use super::beds::PlantedFrom;
use super::error::{Error, Result, failure, refuse};
use super::log::{SeedCause, SeedChange, actor_text, lifecycle_occurrence, put};
use super::read::GardenRead;
use super::seeds::Stamp;
use crate::daemon::Daemon;
use crate::repositories::worktree_maintenance::ForegroundProtection;

const MINT_ATTEMPTS: usize = 3;

/// A seed to plant. Its plot is in `from`.
#[derive(Debug, Clone, Default)]
pub struct NewSeed {
    pub title: String,
    pub body: String,
    pub checks: Vec<Check>,
    pub discovered_from: String,
    pub from: PlantedFrom,
}

/// A seed as it was planted, and the garden with it.
pub struct Planted {
    pub seed: attn_protocol::Seed,
    pub read: GardenRead,
}

fn edge(kind: &str, to: &str) -> Edge {
    Edge {
        kind: kind.into(),
        to: to.into(),
    }
}

fn every_seed_id_taken() -> String {
    format!(
        "minted {MINT_ATTEMPTS} seed ids and every one was already planted, which a working random source does not do"
    )
}

impl Daemon {
    pub async fn plant_seeds(&self, seeds: &mut [Seed], bodies: &[String]) -> Result<Vec<Stamp>> {
        let protection = self.protect_seed_worktrees().await;
        self.plant_seeds_protected(&protection, seeds, bodies).await
    }

    /// Plants seeds with their bodies in one commit, or none of them.
    pub async fn plant_seeds_protected(
        &self,
        _: &ForegroundProtection,
        seeds: &mut [Seed],
        bodies: &[String],
    ) -> Result<Vec<Stamp>> {
        self.garden_collection(COLLECTION_SEED_BODIES).await?;
        let mut writes = Vec::with_capacity(2 * seeds.len());
        let mut body_writes = Vec::with_capacity(seeds.len());
        let mut occurrences = Vec::new();
        for (seed, body) in seeds.iter_mut().zip(bodies) {
            seed.profile_id = self.seed_birth_profile(seed).await?;
            self.initialize_seed_lifecycle(seed);
            let absent = Some(EXPECT_ABSENT);
            writes.push(put(COLLECTION_SEEDS, &seed.id, seed.encode()?, absent));
            let body = encode_seed_body(body)?;
            body_writes.push(put(COLLECTION_SEED_BODIES, &seed.id, body, absent));
            occurrences.extend(self.planting_occurrences(seed).await?);
        }
        writes.append(&mut body_writes);
        let planter = seeds[0].planter.clone();
        let change = SeedChange {
            cause: self.planters_session(planter.as_ref()).await,
            author: planter,
            born: seeds.iter().map(|seed| seed.id.clone()).collect(),
            events: occurrences.into_iter().map(Into::into).collect(),
            ..SeedChange::default()
        };
        let log = change.log()?;
        writes.extend(log.writes);
        let now = self.clock.wall();
        let (written, _) = self
            .documents
            .commit_all_with(writes, log.events, now, |_| Ok(false))
            .await?;
        self.announce_garden_commit().await;
        let mut stamps = Vec::with_capacity(seeds.len());
        for (seed, written) in seeds.iter().zip(written) {
            self.queue_conversation_keep_if_reference_moved(&Seed::default(), seed)
                .await;
            let saved = self.read_seed(&seed.id).await;
            stamps.push(saved.map_or(
                Stamp {
                    rev: written.rev,
                    created_at: golang::zero_time(),
                    updated_at: golang::zero_time(),
                },
                |(_, stamp)| stamp,
            ));
        }
        Ok(stamps)
    }

    pub fn initialize_seed_lifecycle(&self, seed: &mut Seed) {
        if seed.state_changed_at.trim().is_empty() {
            seed.state_changed_at = golang::rfc3339_nano(self.clock.wall());
        }
    }

    async fn planters_session(&self, planter: Option<&Actor>) -> attn_protocol::SessionID {
        match planter {
            Some(planter) => self.session_of_actor(planter).await.unwrap_or_default(),
            None => Default::default(),
        }
    }

    async fn planting_occurrences(&self, seed: &Seed) -> Result<Vec<Occurrence>> {
        let planter = self.planters_session(seed.planter.as_ref()).await;
        let by = actor_text(seed.planter.as_ref());
        let cause = CausePayload {
            caused_by_session_id: planter.clone(),
            caused_by: by.clone(),
        };
        let mut occurrences = vec![PLANTED.occur(&seed.id, &cause)?];
        if seed.status == STATUS_GROWING {
            let tender = match &seed.tender {
                Some(tender) => self.live_session_of(tender).await,
                None => None,
            };
            let cause = SeedCause {
                session: planter.clone(),
                by: seed.planter.as_ref(),
                notified_session: tender.unwrap_or_default(),
                directly_notified: seed.tender.clone(),
            };
            occurrences.push(lifecycle_occurrence(Verb::Tend, &seed.id, true, cause)?);
        }
        for edge in &seed.edges {
            let payload = EdgePayload {
                edge_kind: edge.kind.clone(),
                target_seed_id: edge.to.clone(),
                caused_by_session_id: planter.clone(),
                caused_by: by.clone(),
            };
            occurrences.push(EDGE_LINKED.occur(&seed.id, &payload)?);
        }
        Ok(occurrences)
    }

    /// Plants a seed under an id that nobody has.
    pub async fn mint_and_plant(&self, mut seed: Seed, body: &str) -> Result<(Seed, Stamp)> {
        let protection = &self.protect_seed_worktrees().await;
        seed.profile_id = self.seed_birth_profile(&seed).await?;
        self.initialize_seed_lifecycle(&mut seed);
        let body = [body.to_string()];
        let mut attempt = 0;
        loop {
            attempt += 1;
            seed.id = new_id();
            match self
                .plant_seeds_protected(protection, std::slice::from_mut(&mut seed), &body)
                .await
            {
                Ok(stamps) => return Ok((seed, stamps[0])),
                Err(taken) if taken.is_conflict() => {
                    if attempt == MINT_ATTEMPTS {
                        return Err(Error::Other(format!("{}: {taken}", every_seed_id_taken())));
                    }
                }
                Err(err) => return Err(err),
            }
        }
    }

    async fn mint_unplanted_id(&self) -> Result<String> {
        let of = self.garden_collection(COLLECTION_SEEDS).await?;
        for _ in 0..MINT_ATTEMPTS {
            let id = new_id();
            if self.documents.get(&of, &id).await?.is_none() {
                return Ok(id);
            }
        }
        Err(Error::Other(every_seed_id_taken()))
    }

    pub async fn seed_plant(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        asked: NewSeed,
        by: Option<Actor>,
    ) -> Result<SeedPlantResult> {
        let (title, plot) = (asked.title.clone(), asked.from.part_of.trim().to_string());
        let planted = self
            .plant_seed(ctx, asked, by)
            .await
            .map_err(failure("plant"))?;
        let Planted { seed, read } = planted;
        let excluded = [seed.id.clone(), plot];
        let hits = self.similar_seeds(&read, &[title], &excluded).await;
        let hits = hits.unwrap_or_else(|err| {
            let after = &seed.id;
            self.logf(&format!(
                "garden: similar seeds after planting {after}: {err}"
            ));
            Vec::new()
        });
        let similar = self.similar_wire(&read, &hits, &excluded[..1]).await;
        let seed = serde_json::to_value(&seed)?;
        Ok(SeedPlantResult {
            similar: Some(similar).filter(|similar| !similar.is_empty()),
            ..serde_json::from_value(seed)?
        })
    }

    /// Go's plantSeedRequest.
    pub async fn plant_seed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        mut asked: NewSeed,
        by: Option<Actor>,
    ) -> Result<Planted> {
        let title = asked.title.trim();
        validate_plant(title, &asked.body)?;
        asked.from.part_of = asked.from.part_of.trim().into();
        let (from, plot) = (&asked.from, &asked.from.part_of);
        let mut seed = Seed {
            profile_id: from.profile_id.clone(),
            title: title.into(),
            status: STATUS_PLANTED.into(),
            step_slug: step_slug(title),
            planter: by,
            ..Seed::default()
        };
        if !plot.is_empty() {
            self.read_seed(plot).await?;
            seed.edges.push(edge(EDGE_PART_OF, plot));
        }
        seed.bed_id = self.bed_for_planting(ctx, from).await?;
        let mut _numbering = None;
        seed.checks = if !plot.is_empty() && !asked.checks.is_empty() {
            _numbering = Some(self.garden.check_ids.lock().await);
            let read = self.read_garden(&from.profile_id).await?;
            read.plots().refuse_used_check_ids(plot, &asked.checks)?;
            read.plots().number_checks(plot, asked.checks)
        } else {
            PlotTree::default().number_checks("", asked.checks)
        };
        validate_check_definitions(&seed.checks)?;
        let origin = asked.discovered_from.trim();
        if !origin.is_empty() {
            self.read_seed(origin).await?;
            seed.edges.push(edge(EDGE_DISCOVERED_FROM, origin));
        }
        let (seed, stamp) = self.mint_and_plant(seed, &asked.body).await?;
        let read = self.read_garden_around(&seed).await;
        Ok(Planted {
            seed: self.seed_with_body(&read, &seed, stamp).await,
            read,
        })
    }

    /// Plants a crown with its children. The spec's plot and bed are those in `from`.
    pub async fn seed_plot(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        spec: PlotSpec,
        from: PlantedFrom,
        by: Option<Actor>,
    ) -> Result<SeedPlotResult> {
        self.plant_plot(ctx, spec, from, by)
            .await
            .map_err(failure("plot"))
    }

    async fn plant_plot(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        spec: PlotSpec,
        from: PlantedFrom,
        by: Option<Actor>,
    ) -> Result<SeedPlotResult> {
        validate_plot_spec(&spec)?;
        let bed = self.bed_for_planting(ctx, &from).await?;
        let children = spec.children.iter().flat_map(|child| &child.checks);
        let checks: Vec<&Check> = spec.checks.iter().chain(children).collect();
        let mut _numbering = None;
        if !spec.part_of.is_empty() && !checks.is_empty() {
            _numbering = Some(self.garden.check_ids.lock().await);
            let read = self.read_garden(&from.profile_id).await?;
            if let Some((check, owner)) = read.plots().used_check_id(&spec.part_of, checks) {
                return refuse(
                    REFUSAL_CONFLICT,
                    format!(
                        "{check} is already used by {owner} in the plot this payload joins, and one id names one statement in a plot tree; number the payload's checks from {} up",
                        read.plots().next_check_id(&spec.part_of)
                    ),
                );
            }
        }
        let (mut seeds, bodies) = self.seeds_of_plot(&spec, &from.profile_id, by).await?;
        seeds[0].bed_id = bed;
        let planting = async {
            let stamps = self.plant_seeds(&mut seeds, &bodies).await?;
            let planted: Vec<String> = seeds.iter().map(|seed| seed.id.clone()).collect();
            let titles: Vec<String> = seeds.iter().map(|seed| seed.title.clone()).collect();
            let read = self.read_garden_around(&seeds[0]).await;
            let mut excluded = planted.clone();
            excluded.push(spec.part_of.clone());
            let hits = self.similar_seeds(&read, &titles, &excluded).await;
            let hits = hits.unwrap_or_else(|err| {
                let crown = &planted[0];
                self.logf(&format!(
                    "garden: similar seeds after planting plot {crown}: {err}"
                ));
                Vec::new()
            });
            let similar = self.similar_wire(&read, &hits, &planted).await;
            let mut wire = Vec::with_capacity(seeds.len());
            for (seed, stamp) in seeds.iter().zip(stamps) {
                wire.push(self.seed_with_body(&read, seed, stamp).await);
            }
            Ok(SeedPlotResult {
                crown: wire.remove(0),
                children: wire,
                similar,
            })
        };
        self.snapshots.coalesce(planting).await
    }

    async fn seeds_of_plot(
        &self,
        spec: &PlotSpec,
        profile: &str,
        planter: Option<Actor>,
    ) -> Result<(Vec<Seed>, Vec<String>)> {
        let mut ids = Vec::with_capacity(1 + spec.children.len());
        for _ in 0..ids.capacity() {
            ids.push(self.mint_unplanted_id().await?);
        }
        ids.sort();
        let crown = ids[0].clone();
        let seed = |id: String, title: &str, checks: &[Check]| Seed {
            id,
            profile_id: profile.into(),
            title: title.into(),
            status: STATUS_PLANTED.into(),
            step_slug: step_slug(title),
            planter: planter.clone(),
            checks: checks.to_vec(),
            ..Seed::default()
        };
        let mut seeds = vec![seed(crown.clone(), &spec.title, &spec.checks)];
        let mut bodies = vec![spec.body.clone()];
        let mut by_slug = HashMap::new();
        for (id, child) in ids.drain(1..).zip(&spec.children) {
            let mut planted = seed(id, &child.title, &child.checks);
            planted.edges.push(edge(EDGE_PART_OF, &crown));
            by_slug.insert(planted.step_slug.clone(), seeds.len());
            seeds.push(planted);
            bodies.push(child.body.clone());
        }
        let above = [
            (EDGE_PART_OF, &spec.part_of),
            (EDGE_DISCOVERED_FROM, &spec.discovered_from),
        ];
        for (kind, to) in above.into_iter().filter(|(_, to)| !to.is_empty()) {
            seeds[0].edges.push(edge(kind, to));
        }
        for (at, child) in spec.children.iter().enumerate() {
            let waits = seeds[at + 1].id.clone();
            for sibling in &child.after {
                let first = by_slug[&step_slug(sibling.trim())];
                seeds[first].edges.push(edge(EDGE_BLOCKS, &waits));
            }
        }
        Ok((seeds, bodies))
    }

    async fn similar_seeds(
        &self,
        read: &GardenRead,
        titles: &[String],
        excluded: &[String],
    ) -> Result<Vec<SimilarHit>> {
        let mut rows = Vec::with_capacity(titles.len());
        for title in titles {
            rows.push(self.match_seed_text(&words(title)).await?);
        }
        Ok(similar(&rows, read.seeds(), excluded))
    }

    async fn similar_wire(
        self: &Arc<Self>,
        read: &GardenRead,
        hits: &[SimilarHit],
        planted: &[String],
    ) -> Vec<SeedSimilar> {
        let mut wire = Vec::with_capacity(hits.len());
        for hit in hits {
            let stamp = read.stamp(&hit.seed.id);
            wire.push(SeedSimilar {
                seed: self.seed_row(read, &hit.seed, stamp).await,
                last_active: golang::sortable(hit.last_active),
                like: planted[hit.title_index].clone(),
            });
        }
        wire
    }
}
