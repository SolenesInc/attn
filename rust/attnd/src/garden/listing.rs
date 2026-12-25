use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_documents::attndoc::{ParseOutcome, import_markdown, marshal_canonical, parse_tolerant};
use attn_foundation::setting::{ATTN_DOCS_ENABLED, GARDEN_V2_ENABLED};
use attn_garden::garden::{
    COLLECTION_NOTES, DEFAULT_STALE_WINDOW, NAMESPACE, SHOW_NOTES, Seed, Seeds, blockers, closed,
    current_linked_documents, outline, parent_of, plot_headers, relations, stale, validate_id,
    window,
};
use attn_protocol::go_values::{
    DOC_MAX_LIMIT, EDGE_PART_OF, REFUSAL_INVALID_INPUT, STATUS_HARVESTED, STATUS_WITHERED,
};
use attn_protocol::{
    SeedBoardRow, SeedClosedCount, SeedDocument, SeedLinkedDocument, SeedListResult,
    SeedOutlinePart, SeedReadyResult, SeedRelation, SeedShowResult,
};
use attn_rt::CancelCtx;
use attn_rt::docstore::{Filter, Query, Sort};
use attn_rt::golang::text::equal_fold;

use super::beds::garden_v2_off;
use super::check_moves::mark_evidence_changed_since_report;
use super::checks::tally_wire;
use super::error::{Error, Result, failure, refuse};
use super::log::document_wire;
use super::paging::{ancestors_of, related_of};
use super::read::GardenRead;
use super::seeds::Stamp;
use crate::daemon::Daemon;

#[derive(Debug, Clone, Default)]
pub struct ListAsked {
    pub profile: String,
    pub plot: String,
    pub stale: bool,
    pub stale_window_seconds: i64,
    pub waiting: bool,
    pub bed: String,
}

impl GardenRead {
    /// The children of a plot, the oldest first.
    pub fn plot_children(&self, plot: &str) -> Seeds {
        self.plots().children(plot).rev().cloned().collect()
    }
}

impl Daemon {
    pub async fn seed_list(self: &Arc<Self>, asked: &ListAsked) -> Result<SeedListResult> {
        self.list_seeds(asked).await.map_err(failure("ls"))
    }

    async fn list_seeds(self: &Arc<Self>, asked: &ListAsked) -> Result<SeedListResult> {
        let read = self.read_garden(&asked.profile).await?;
        let mut seeds = read.seeds().clone();
        let mut stale_window_seconds = None;
        let plot = asked.plot.trim();
        if !plot.is_empty() {
            if asked.stale {
                return refuse(
                    REFUSAL_INVALID_INPUT,
                    "--plot lists every child of the plot and --stale narrows the whole garden; pass one of them",
                );
            }
            let (plot, _) = self.read_seed(plot).await?;
            seeds = read.plot_children(&plot.id);
        }
        if asked.stale {
            let window = match u64::try_from(asked.stale_window_seconds) {
                Ok(seconds) if seconds > 0 => Duration::from_secs(seconds),
                _ => DEFAULT_STALE_WINDOW,
            };
            seeds = self.stale_seeds(&read, window).await?;
            stale_window_seconds = Some(window.as_secs() as i64);
        }
        if asked.waiting {
            seeds.retain(|seed| read.parties.waiting(seed));
        }
        let bed = asked.bed.trim();
        if !bed.is_empty() {
            if !self.is_on(&GARDEN_V2_ENABLED) {
                return Err(garden_v2_off());
            }
            let bed = match equal_fold(bed, "unassigned") {
                true => String::new(),
                false => self.resolve_bed(&asked.profile, bed).await?.id,
            };
            seeds.retain(|seed| read.effective_bed(seed).0.unwrap_or_default() == bed);
        }
        let shown = window(&seeds, DOC_MAX_LIMIT as usize);
        Ok(SeedListResult {
            seeds: self.seed_rows(&read, &shown).await,
            stale_window_seconds,
            total: seeds.len() as i64,
        })
    }

    async fn stale_seeds(&self, read: &GardenRead, window: Duration) -> Result<Seeds> {
        let now = self.clock.wall();
        let mut last_moved = HashMap::with_capacity(read.seeds().len());
        for seed in read.seeds().iter().filter(|seed| !closed(&seed.status)) {
            let mut moved = read.stamp(&seed.id).updated_at;
            if now.duration_since(moved).is_ok_and(|idle| idle >= window) {
                let note = self.newest_note_at(&seed.id).await?;
                moved = note.map_or(moved, |note| note.max(moved));
            }
            last_moved.insert(seed.id.clone(), moved);
        }
        Ok(stale(read.seeds(), &last_moved, window, now))
    }

    async fn newest_note_at(&self, seed: &str) -> Result<Option<SystemTime>> {
        let query = Query {
            namespace: NAMESPACE.into(),
            collection: COLLECTION_NOTES.into(),
            filters: vec![Filter {
                field: "seed".into(),
                op: "eq".into(),
                value: seed.into(),
            }],
            sort: Some(Sort {
                field: "created_at".into(),
                desc: true,
            }),
            limit: 1,
            ..Query::default()
        };
        let newest = self.documents.query(query).await?.documents;
        Ok(newest.first().map(|note| note.created_at))
    }

    /// A seed with what only its own page and `seed show` say of it.
    pub async fn seed_details(
        self: &Arc<Self>,
        read: &GardenRead,
        seed: &Seed,
        stamp: Stamp,
    ) -> attn_protocol::Seed {
        let mut wire = self.seed_with_body(read, seed, stamp).await;
        if let Some(condition) = &mut wire.harvest_when {
            let pull_request = &condition.pull_request;
            let record = self.store.session_pull_request(pull_request).await;
            let checked = record.map(|record| record.status_fetched_at);
            condition.checked_at = checked.filter(|at| !at.trim().is_empty());
        }
        wire.continuation = self.seed_continuation(seed).await;
        wire
    }

    pub async fn seed_show(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        since: Option<i64>,
        session: &str,
    ) -> Result<SeedShowResult> {
        let shown = self.show_seed(ctx, id, since, session.trim()).await;
        shown.map_err(failure("show"))
    }

    async fn show_seed(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        id: &str,
        since: Option<i64>,
        session: &str,
    ) -> Result<SeedShowResult> {
        let mark = self.garden_bookmark().await?;
        let (seed, stamp) = self.read_seed(id).await?;
        let notes = self.read_notes(&seed.id, "", SHOW_NOTES as i64).await;
        let (notes, notes_total) = notes.unwrap_or_else(|err| {
            self.logf(&format!("garden: reading the log of {}: {err}", seed.id));
            (Vec::new(), 0)
        });
        let mut read = self.read_garden(&seed.profile_id).await?;
        self.with_wait_of(&mut read.parties, &seed.id).await?;
        let since = match since {
            Some(after) => Some(self.seed_since(&read, &seed.id, after, mark).await?),
            None => None,
        };
        let mut wire = self.seed_details(&read, &seed, stamp).await;
        let watching_via = self.watch_coverage(session, &seed.id).await?;
        let files = self.seed_files(&seed.id).await;
        let files = files.map_err(|err| Error::Other(format!("read seed files: {err}")))?;
        mark_evidence_changed_since_report(wire.checks.as_deref_mut(), &files);
        let files_dir = self.seed_files_dir_of_caller(ctx, &seed.id).await?;
        let (handoff, handoff_newer) = self.handoff_and_newer(&seed.id).await;
        let (board, closed_children) = self.seed_board(&read, &seed.id).await;
        Ok(SeedShowResult {
            board,
            bookmark: mark.head,
            closed_children,
            files,
            files_dir: Some(files_dir).filter(|dir| !dir.is_empty()),
            handoff,
            handoff_newer,
            notes,
            notes_total,
            open_asks: self.seed_open_asks(&seed.id).await,
            parent_outline: self.parent_outline(&read, &seed).await,
            references: self.seed_file_references(&seed.id).await,
            relations: relations_wire(&read, &seed.id),
            seed: wire,
            since,
            watching: !watching_via.is_empty(),
            watching_via,
        })
    }

    pub async fn seed_file_references(&self, seed: &str) -> Vec<SeedLinkedDocument> {
        match self.read_every_note(seed).await {
            Ok(notes) => {
                let current = current_linked_documents(&notes);
                current.iter().map(document_wire).collect()
            }
            Err(err) => {
                self.logf(&format!(
                    "garden: reading the linked documents of {seed}: {err}"
                ));
                Vec::new()
            }
        }
    }

    /// The seed as its page in the app shows it.
    pub async fn seed_document(self: &Arc<Self>, id: &str) -> Result<SeedDocument> {
        let (seed, stamp) = self.read_seed(id).await?;
        let read = self.read_garden(&seed.profile_id).await?;
        let is_child = |child: &&Arc<Seed>| {
            let mut edges = child.edges.iter();
            edges.any(|edge| edge.kind == EDGE_PART_OF && edge.to == seed.id)
        };
        let children: Seeds = read.seeds().iter().filter(is_child).cloned().collect();
        let (notes, notes_total) = self.read_notes(&seed.id, "", DOC_MAX_LIMIT).await?;
        let mut wire = self.seed_details(&read, &seed, stamp).await;
        if let Some(json) = &wire.body_doc_json {
            if let ParseOutcome::Parsed { doc, .. } = parse_tolerant(json)
                && let Ok(canonical) = marshal_canonical(&doc)
            {
                wire.body_doc_json = Some(canonical);
            }
        } else if self.is_on(&ATTN_DOCS_ENABLED) {
            wire.body_doc_json = marshal_canonical(&import_markdown(&wire.body)).ok();
        }
        let files = self.seed_files(&seed.id).await;
        let files = files.map_err(|err| Error::Other(format!("read seed files: {err}")))?;
        mark_evidence_changed_since_report(wire.checks.as_deref_mut(), &files);
        let ancestors = ancestors_of(&seed, read.plots());
        let related = related_of(&seed, read.seeds(), read.plots());
        let ancestors = self.seeds_without_bodies(&read, &ancestors).await;
        let related = self.seeds_without_bodies(&read, &related).await;
        Ok(SeedDocument {
            ancestors: Some(ancestors).filter(|seeds| !seeds.is_empty()),
            children: self.seeds_with_bodies(&read, &children).await,
            files,
            notes,
            notes_total,
            references: self.seed_file_references(&seed.id).await,
            related: Some(related).filter(|seeds| !seeds.is_empty()),
            seed: wire,
        })
    }

    async fn seed_board(
        self: &Arc<Self>,
        read: &GardenRead,
        plot: &str,
    ) -> (Option<Vec<SeedBoardRow>>, Option<SeedClosedCount>) {
        let children = read.plot_children(plot);
        if children.is_empty() {
            return (None, None);
        }
        let mut board = Vec::new();
        let mut closed = SeedClosedCount::default();
        for child in &children {
            match &child.status[..] {
                STATUS_HARVESTED => {
                    closed.harvested += 1;
                    continue;
                }
                STATUS_WITHERED => {
                    closed.withered += 1;
                    continue;
                }
                _ => {}
            }
            let newest = self.read_notes(&child.id, "", 1).await;
            let (newest, _) = newest.unwrap_or_else(|err| {
                self.logf(&format!(
                    "garden: reading the newest entry of {}: {err}",
                    child.id
                ));
                (Vec::new(), 0)
            });
            board.push(SeedBoardRow {
                newest: newest.into_iter().next(),
                seed: self
                    .seed_with_body(read, child, read.stamp(&child.id))
                    .await,
                waits_for: blockers(read.seeds(), &child.id),
            });
        }
        (Some(board).filter(|board| !board.is_empty()), Some(closed))
    }

    async fn parent_outline(&self, read: &GardenRead, seed: &Seed) -> Option<Vec<SeedOutlinePart>> {
        let parent = parent_of(seed)?;
        read.plots().seed(parent)?;
        let body = self.read_seed_body(parent).await.unwrap_or_else(|err| {
            self.logf(&format!("garden: reading the body of {parent}: {err}"));
            String::new()
        });
        let parts = outline(&body).into_iter().map(|part| SeedOutlinePart {
            bytes: part.bytes as i64,
            heading: part.heading,
            ids: part.ids,
        });
        Some(parts.collect::<Vec<_>>()).filter(|parts| !parts.is_empty())
    }

    pub async fn seed_ready(
        self: &Arc<Self>,
        plot: &str,
        all: bool,
        profile: &str,
        session: &str,
    ) -> Result<SeedReadyResult> {
        let ready = async {
            let plot = plot.trim();
            if plot.is_empty() && !all {
                return self.garden_prime(session.trim(), profile).await;
            }
            if !plot.is_empty() {
                validate_id(plot)?;
                self.read_seed(plot).await?;
            }
            self.ready_seeds(plot, profile).await
        };
        ready.await.map_err(failure("ready"))
    }

    /// What is ready where a session was sent to work, or in the whole garden.
    pub async fn garden_prime(
        self: &Arc<Self>,
        session: &str,
        profile: &str,
    ) -> Result<SeedReadyResult> {
        let crown = self.dispatch_crown(session).await.unwrap_or_default();
        self.ready_seeds(&crown, profile).await
    }

    async fn ready_seeds(self: &Arc<Self>, crown: &str, profile: &str) -> Result<SeedReadyResult> {
        let read = self.read_garden(profile).await?;
        let mut ready: Seeds = read.seeds().clone();
        ready.retain(|seed| read.ready.contains(&seed.id));
        let mut result = SeedReadyResult {
            scope: "garden".into(),
            ..SeedReadyResult::default()
        };
        if crown.is_empty() {
            let selected = ready.iter().map(|seed| seed.id.clone()).collect();
            let mut plots = plot_headers(read.seeds(), &selected);
            plots.reverse();
            let rows = self.seed_rows(&read, &plots).await;
            result.plots = Some(rows).filter(|rows| !rows.is_empty());
        } else {
            let inside = read.plots().in_plot(crown).into_iter();
            let inside: HashSet<&str> = inside.map(|seed| &seed.id[..]).collect();
            ready.retain(|seed| inside.contains(&seed.id[..]));
            result.scope = "plot".into();
            result.scope_id = crown.into();
            if let Ok((seed, stamp)) = self.read_seed(crown).await {
                result.crown = Some(self.seed_row(&read, &seed, stamp).await);
            }
        }
        ready.reverse();
        result.seeds = self.seed_rows(&read, &ready).await;
        if !crown.is_empty() {
            let mut handoffs = Vec::new();
            for seed in &ready {
                handoffs.extend(self.garden_handoff(&seed.id).await);
            }
            result.handoffs = Some(handoffs).filter(|handoffs| !handoffs.is_empty());
        }
        Ok(result)
    }
}

fn relations_wire(read: &GardenRead, id: &str) -> Vec<SeedRelation> {
    let relations = relations(read.seeds(), id).into_iter().map(|relation| {
        let other = read.plots().seed(&relation.seed);
        SeedRelation {
            checks: tally_wire(read.plots().check_tally(&relation.seed)),
            label: relation.label,
            seed_id: relation.seed,
            status: other.map(|seed| seed.status.clone()).unwrap_or_default(),
            title: other.map(|seed| seed.title.clone()).unwrap_or_default(),
        }
    });
    relations.collect()
}
