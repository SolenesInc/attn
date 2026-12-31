use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_garden::garden::{
    COLLECTION_NOTES, COLLECTION_SEED_BODIES, COLLECTION_SEEDS, DEFAULT_SEARCH_RESULTS, NAMESPACE,
    Place, Seed, closed, merge_spans, parent_of, rank, search_words, snippet, snippet_with_spans,
    text_ranges, validate_id,
};
use attn_protocol::go_values::{
    EDGE_BLOCKS, REFUSAL_INVALID_INPUT, REFUSAL_LIMIT, SEARCH_MAX_RESULTS, STATUS_PARKED,
};
use attn_protocol::{
    GardenSearchHit, GardenSearchMessage, GardenSearchRange, GardenSearchResultMessage,
    SeedSearchHit, SeedSearchResult,
};
use attn_rt::docstore::{TextMatch, TextQuote, words};
use attn_rt::golang;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;

use crate::error::failure;
use crate::paging::{ancestors_of, page_size, root_of, state_changed};
use crate::prelude::*;
use attnd_base::garden::error::{Error, Result, refuse};
use attnd_base::garden::read::GardenRead;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const MAX_TERMS: usize = 32;

/// The best place of the reciprocal rank fusion, as `seed search` has it.
const FIRST_RANK: usize = 10;

#[methods]
impl Daemon {
    pub async fn seed_search(
        self: &Arc<Self>,
        query: &str,
        limit: i64,
        profile: &str,
    ) -> Result<SeedSearchResult> {
        self.search_seeds(query, limit, profile)
            .await
            .map_err(failure("search"))
    }

    async fn match_notes(&self, words: &[String]) -> Result<Vec<TextMatch>> {
        let (words, key) = (words.to_vec(), Some("seed".into()));
        let matching = self
            .documents
            .match_text(NAMESPACE, COLLECTION_NOTES, words, key);
        Ok(matching.await?)
    }

    async fn quotes(
        &self,
        collection: &str,
        ids: Vec<String>,
        words: &[String],
    ) -> Result<HashMap<String, TextQuote>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let words = words.to_vec();
        let quoting = self.documents.text_spans(NAMESPACE, collection, ids, words);
        Ok(quoting.await?)
    }

    async fn search_seeds(
        self: &Arc<Self>,
        query: &str,
        limit: i64,
        profile: &str,
    ) -> Result<SeedSearchResult> {
        let words = search_words(query)?;
        if limit < 0 {
            return refuse(
                REFUSAL_INVALID_INPUT,
                format!("asked for {limit} hits; a count of hits cannot be negative"),
            );
        }
        if limit > SEARCH_MAX_RESULTS {
            return refuse(
                REFUSAL_LIMIT,
                format!(
                    "max_results={SEARCH_MAX_RESULTS}, asked for {limit}; use a smaller limit or narrow the query"
                ),
            );
        }
        let limit = match limit as usize {
            0 => DEFAULT_SEARCH_RESULTS,
            limit => limit,
        };
        let read = self.read_garden(profile).await?;
        let seed_rows = self.match_seed_text(&words).await?;
        let note_rows = self.match_notes(&words).await?;
        let mut ranked = rank(&words, &seed_rows, &note_rows, read.seeds());
        ranked.hits.truncate(limit);
        let mut quotes: HashMap<&str, HashMap<String, TextQuote>> = HashMap::new();
        let places = [
            (Place::Title, COLLECTION_SEEDS),
            (Place::Body, COLLECTION_SEED_BODIES),
            (Place::Log, COLLECTION_NOTES),
        ];
        for (place, collection) in places {
            let found = ranked.hits.iter().filter(|hit| hit.place == place);
            let ids = found.map(|hit| hit.quoted_id.clone()).collect();
            let quoted = self.quotes(collection, ids, &words).await?;
            quotes.insert(place.as_str(), quoted);
        }
        let mut hits = Vec::with_capacity(ranked.hits.len());
        for hit in &ranked.hits {
            let quote = quotes[hit.place.as_str()].get(&hit.quoted_id);
            let quote = quote.and_then(|quote| Some((quote.text.first()?, quote.spans.first()?)));
            hits.push(SeedSearchHit {
                last_active: golang::sortable(hit.last_active),
                seed: self
                    .seed_row(&read, &hit.seed, read.stamp(&hit.seed.id))
                    .await,
                snippet: quote
                    .map(|(text, spans)| snippet(text, spans))
                    .unwrap_or_default(),
                r#where: hit.place.as_str().into(),
            });
        }
        Ok(SeedSearchResult {
            hits,
            limit: limit as i64,
            matched: ranked.matched as i64,
            partial: ranked.partial as i64,
            searched: read.seeds().len() as i64,
        })
    }

    async fn indexed_seeds(
        &self,
        read: &GardenRead,
        words: &[String],
    ) -> Result<HashMap<String, Indexed>> {
        let mut indexed: HashMap<String, Indexed> = HashMap::new();
        if words.is_empty() {
            return Ok(indexed);
        }
        let seed_rows = self.match_seed_text(words).await?;
        let note_rows = self.match_notes(words).await?;
        let blank = || Indexed {
            title: vec![false; words.len()],
            body: vec![false; words.len()],
            notes: Vec::new(),
            bm25: 0.0,
            last_active: golang::zero_time(),
        };
        for mut row in seed_rows {
            if read.plots().seed(&row.id).is_none() {
                continue;
            }
            let seed = indexed.entry(row.id).or_insert_with(blank);
            seed.last_active = seed.last_active.max(row.created_at);
            seed.body = row.carries.swap_remove(1);
            seed.title = row.carries.swap_remove(0);
            seed.bm25 = 10.0 * row.score[0] + 3.0 * row.score[1];
        }
        for mut row in note_rows {
            if read.plots().seed(&row.key).is_none() {
                continue;
            }
            let seed = indexed.entry(row.key).or_insert_with(blank);
            seed.last_active = seed.last_active.max(row.created_at);
            seed.bm25 += row.score[0].max(0.0);
            seed.notes
                .push((row.id, row.created_at, row.carries.swap_remove(0)));
        }
        Ok(indexed)
    }

    /// The app's search, which also finds seeds by who tends them, by bed and by state.
    pub async fn garden_search(
        self: &Arc<Self>,
        profile: &str,
        msg: &GardenSearchMessage,
    ) -> Result<GardenSearchResultMessage> {
        let offset = msg.offset.unwrap_or_default();
        let Ok(offset) = usize::try_from(offset) else {
            return Err(Error::Other(format!("offset {offset} cannot be negative")));
        };
        let limit = page_size(msg.limit)?;
        let mut terms = normalized(&msg.terms);
        terms.truncate(MAX_TERMS);
        let (is, tenders, beds) = (
            normalized(&msg.is),
            normalized(&msg.tenders),
            normalized(&msg.beds),
        );
        let bed_scope = msg.bed_scope.as_deref().unwrap_or_default().trim();
        let bed_id = msg.bed_id.as_deref().unwrap_or_default().trim();
        let no_bed = msg.no_bed.unwrap_or_default();
        let plot = msg.plot_id.as_deref().unwrap_or_default().trim();
        let no_plot = msg.no_plot.unwrap_or_default();
        let tender_id = msg.tender_id.as_deref().unwrap_or_default().trim();
        let no_tender = msg.no_tender.unwrap_or_default();
        let wide = msg.wide.unwrap_or_default();
        let above = msg.worker_of.as_deref().unwrap_or_default().trim();
        let after = msg.after.as_deref().unwrap_or_default().trim();
        let senders = match above {
            "" => None,
            _ => Some((self.dispatches().await, self.bot_chats().await)),
        };
        let mut reply = GardenSearchResultMessage::default();
        if profile.is_empty() {
            return Ok(reply);
        }
        let read = match self.read_garden(profile).await {
            Err(err) if err.is_undeclared() => return Ok(reply),
            read => read?,
        };
        let last_had = match after {
            "" => None,
            id => {
                let place = read.seeds().iter().position(|seed| seed.id == id);
                Some(place.ok_or_else(|| Error::Other(format!("no seed {}", quote(id))))?)
            }
        };
        let wanted = Wanted::of(terms);
        let indexed = self.indexed_seeds(&read, &wanted.words).await?;
        let blocked = blocked_by_open(&read);
        let below: HashSet<&str> = match plot {
            "" => HashSet::new(),
            plot => {
                let inside = read.plots().in_plot(plot).into_iter();
                let below = inside.filter(|seed| seed.id != plot);
                below.map(|seed| &seed.id[..]).collect()
            }
        };

        let named: Option<HashSet<&str>> =
            (msg.ids.as_ref()).map(|ids| ids.iter().map(String::as_str).collect());

        let tender_of = |seed: &Seed| {
            let tender = seed.tender.as_ref().map(|tender| read.parties.view(tender));
            let tender = tender.map(|view| match view.name.is_empty() {
                true => to_lower(view.r#ref.as_str()),
                false => to_lower(&view.name),
            });
            tender.unwrap_or_default()
        };
        let candidate_of = |seed: &Arc<Seed>, tender: &str| {
            let index = indexed.get(&seed.id);
            let pulse = to_lower(&seed.pulse);
            let mut found = Candidate::of(seed, &wanted, index, tender, &pulse)?;
            if !wanted.terms.is_empty() {
                let changed = state_changed(seed, read.stamp(&seed.id));
                found.last_active = index.map_or(changed, |index| index.last_active.max(changed));
            }
            Some(found)
        };

        let mut matched = Vec::new();
        for seed in read.seeds() {
            if named
                .as_ref()
                .is_some_and(|ids| !ids.contains(&seed.id[..]))
            {
                continue;
            }
            if let Some((dispatches, bots)) = &senders
                && (!dispatches.started(
                    above,
                    seed.last_execution_id.as_str().trim(),
                    profile,
                    bots,
                ) || is_step(&read, seed))
            {
                continue;
            }
            let tender = tender_of(seed);
            if !tenders.is_empty() && !tenders.iter().any(|wanted| tender.contains(wanted)) {
                continue;
            }
            if no_tender && seed.tender.is_some() {
                continue;
            }
            if !tender_id.is_empty() && !has_tender_id(&read, seed, tender_id) {
                continue;
            }
            if no_bed && read.effective_bed(seed).0.is_some() {
                continue;
            }
            if !bed_id.is_empty() && read.effective_bed(seed).0.as_deref() != Some(bed_id) {
                continue;
            }
            if no_plot && parent_of(seed).is_some() {
                continue;
            }
            let in_beds = match beds.is_empty() {
                false => is_in_a_bed_named(&read, seed, &beds),
                true => {
                    let named = || wanted.terms.iter().any(|term| term.text == seed.id);
                    read.is_in_bed_scope(seed, bed_scope) || bed_scope == "all" && named()
                }
            };
            if !in_beds {
                continue;
            }
            let Some(found) = candidate_of(seed, &tender) else {
                continue;
            };
            let inside = plot.is_empty() || below.contains(&seed.id[..]);
            if is.is_empty() && closed(&seed.status) {
                reply.hidden_closed += i64::from(wide || inside);
                continue;
            }
            if !satisfies(&read, seed, &is, &blocked) {
                continue;
            }
            if !wide && !inside {
                reply.outside += 1;
                continue;
            }
            reply.in_plot += i64::from(!plot.is_empty() && wide && inside);
            matched.push(found);
        }
        reply.total = matched.len() as i64;
        let last_had = last_had.map(|place| &read.seeds()[place]);
        let is_last_had = |found: &Candidate| last_had.is_some_and(|last| found.seed.id == last.id);
        let had = if wanted.terms.is_empty() {
            let newer = read.seeds().iter().map(|seed| &seed.id[..]);
            let newer: HashSet<&str> = match last_had {
                Some(last) => newer.take_while(|id| *id != last.id).collect(),
                None => HashSet::new(),
            };
            matched
                .partition_point(|found| is_last_had(found) || newer.contains(&found.seed.id[..]))
        } else {
            let matches = matched.iter().any(is_last_had);
            if !matches && let Some(last) = last_had {
                matched.extend(candidate_of(last, &tender_of(last)));
            }
            rank_candidates(&mut matched);
            let place = matched.iter().position(is_last_had);
            if !matches {
                matched.retain(|found| !is_last_had(found));
            }
            place.map_or(0, |place| place + usize::from(matches))
        };
        let start = had + offset;
        if start >= matched.len() {
            return Ok(reply);
        }
        let end = (start + limit).min(matched.len());
        reply.next_offset = (end < matched.len()).then_some((end - had) as i64);
        reply.hits = self
            .quoted_hits(&read, &wanted, &matched[start..end])
            .await?;
        Ok(reply)
    }

    async fn quoted_hits(
        self: &Arc<Self>,
        read: &GardenRead,
        wanted: &Wanted,
        page: &[Candidate],
    ) -> Result<Vec<GardenSearchHit>> {
        let ids = |of: &dyn Fn(&&Candidate) -> bool| -> Vec<String> {
            let found = page.iter().filter(of);
            found.map(|found| found.seed.id.clone()).collect()
        };
        let titles = ids(&|found| found.title_indexed);
        let bodies = ids(&|found| found.r#where == "body");
        let notes = page.iter().map(|found| found.note.clone());
        let notes = notes.filter(|note| !note.is_empty()).collect();
        let titles = self.quotes(COLLECTION_SEEDS, titles, &wanted.single_words);
        let titles = titles.await?;
        let bodies = self.quotes(COLLECTION_SEED_BODIES, bodies, &wanted.words);
        let bodies = bodies.await?;
        let notes = self.quotes(COLLECTION_NOTES, notes, &wanted.words).await?;
        let terms = wanted.texts();
        let mut hits = Vec::with_capacity(page.len());
        for found in page {
            let seed = &found.seed;
            let parent = parent_of(seed).and_then(|parent| read.plots().seed(parent));
            let mut hit = GardenSearchHit {
                id_hit: found.tier == Tier::Id,
                plot_title: parent.map(|parent| parent.title.clone()),
                seed: self
                    .seed_without_body(read, seed, read.stamp(&seed.id))
                    .await,
                snippet: None,
                snippet_ranges: None,
                title_ranges: None,
                r#where: found.r#where.into(),
            };
            if !terms.is_empty() {
                let quote = titles.get(&seed.id).and_then(|quote| quote.spans.first());
                let mut spans = quote.cloned().unwrap_or_default();
                spans.extend(text_ranges(&seed.title, &terms));
                hit.title_ranges = ranges(merge_spans(spans));
            }
            let sought = match found.unexplained.is_empty() {
                true => &terms,
                false => &found.unexplained,
            };
            let quote = match found.r#where {
                "body" => bodies.get(&seed.id),
                "log" => notes.get(&found.note),
                _ => None,
            };
            if found.r#where == "pulse" {
                quote_into(&mut hit, &seed.pulse, &text_ranges(&seed.pulse, sought));
            } else if let Some(quote) = quote
                && let Some(text) = quote.text.first()
            {
                let mut spans = text_ranges(text, sought);
                if spans.is_empty() {
                    spans = quote.spans.first().cloned().unwrap_or_default();
                }
                quote_into(&mut hit, text, &spans);
            }
            hits.push(hit);
        }
        Ok(hits)
    }
}

/// A word or a part of one that the app's search looks for, with the places of its words among those that the text
/// index is asked for.
struct Term {
    text: String,
    words: Vec<usize>,
    /// The index holds this term as several words or as part of a seed's id, so a title carries it only as text.
    compound: bool,
}

/// What the app's search looks for.
pub struct Wanted {
    terms: Vec<Term>,
    words: Vec<String>,
    /// The words of the terms that are one word.
    single_words: Vec<String>,
}

fn words_of_term(term: &str) -> (Vec<String>, bool) {
    if let Some(suffix) = term.strip_prefix("s-") {
        let id = validate_id(term).is_ok().then(|| suffix.to_string());
        return (id.into_iter().collect(), true);
    }
    let words = words(term);
    let compound = words.len() > 1;
    (words, compound)
}

fn normalized(values: &Option<Vec<String>>) -> Vec<String> {
    let values = values.iter().flatten().map(|value| to_lower(value.trim()));
    values.filter(|value| !value.is_empty()).collect()
}

impl Wanted {
    pub fn of(texts: Vec<String>) -> Wanted {
        let mut wanted = Wanted {
            terms: Vec::with_capacity(texts.len()),
            words: Vec::new(),
            single_words: Vec::new(),
        };
        for text in texts {
            let (words, compound) = words_of_term(&text);
            let mut places = Vec::with_capacity(words.len());
            for word in words {
                let known = wanted.words.iter().position(|known| *known == word);
                places.push(known.unwrap_or(wanted.words.len()));
                if !compound && !wanted.single_words.contains(&word) {
                    wanted.single_words.push(word.clone());
                }
                if known.is_none() {
                    wanted.words.push(word);
                }
            }
            wanted.terms.push(Term {
                text,
                words: places,
                compound,
            });
        }
        wanted
    }

    fn texts(&self) -> Vec<String> {
        self.terms.iter().map(|term| term.text.clone()).collect()
    }
}

impl Term {
    fn carried(&self, carries: &[bool]) -> bool {
        !self.words.is_empty() && self.words.iter().all(|at| carries.get(*at) == Some(&true))
    }
}

/// What the text index knows of a seed.
pub struct Indexed {
    title: Vec<bool>,
    body: Vec<bool>,
    /// Each entry of its log that matches, with when it was written.
    notes: Vec<(String, SystemTime, Vec<bool>)>,
    bm25: f64,
    last_active: SystemTime,
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Tier {
    Id,
    Title,
    Tender,
    Mixed,
}

struct Candidate {
    seed: Arc<Seed>,
    tier: Tier,
    title_at: usize,
    bm25: f64,
    last_active: SystemTime,
    rrf: f64,
    r#where: &'static str,
    title_indexed: bool,
    /// The entry of the log to quote.
    note: String,
    unexplained: Vec<String>,
}

impl Candidate {
    /// Whether and how a seed holds every term. None when it lacks one.
    pub fn of(
        seed: &Arc<Seed>,
        wanted: &Wanted,
        indexed: Option<&Indexed>,
        tender: &str,
        pulse: &str,
    ) -> Option<Candidate> {
        let mut found = Candidate {
            seed: Arc::clone(seed),
            tier: Tier::Tender,
            title_at: 0,
            bm25: indexed.map_or(0.0, |indexed| indexed.bm25),
            last_active: golang::zero_time(),
            rrf: 0.0,
            r#where: "title",
            title_indexed: false,
            note: String::new(),
            unexplained: Vec::new(),
        };
        if wanted.terms.is_empty() {
            return Some(found);
        }
        let (id, title) = (to_lower(&seed.id), to_lower(&seed.title));
        let (mut in_id, mut in_title, mut in_tender) = (0, 0, 0);
        let (mut in_body, mut in_pulse) = (0, 0);
        let mut unexplained: Vec<&Term> = Vec::new();
        let mut title_at: Option<usize> = None;
        for term in &wanted.terms {
            let hit_id = id.contains(&term.text);
            let at = title.find(&term.text);
            title_at = title_at.into_iter().chain(at).min();
            let by_index =
                !term.compound && indexed.is_some_and(|indexed| term.carried(&indexed.title));
            found.title_indexed |= by_index;
            let hit_title = at.is_some() || by_index;
            let hit_tender = tender.contains(&term.text);
            let hit_pulse = pulse.contains(&term.text);
            let hit_body = indexed.is_some_and(|indexed| term.carried(&indexed.body));
            let hit_log = indexed.is_some_and(|indexed| {
                let mut notes = indexed.notes.iter();
                notes.any(|(_, _, carries)| term.carried(carries))
            });
            in_id += usize::from(hit_id);
            in_title += usize::from(hit_title);
            in_tender += usize::from(hit_tender);
            if hit_id || hit_title || hit_tender {
                continue;
            }
            if !hit_pulse && !hit_body && !hit_log {
                return None;
            }
            in_body += usize::from(hit_body);
            in_pulse += usize::from(hit_pulse);
            unexplained.push(term);
        }
        let all = wanted.terms.len();
        if in_id == all {
            (found.tier, found.r#where) = (Tier::Id, "id");
            return Some(found);
        }
        if in_title == all {
            found.tier = Tier::Title;
            found.title_at = title_at.unwrap_or(seed.title.len());
            return Some(found);
        }
        if in_tender == all {
            found.r#where = "tender";
            return Some(found);
        }
        found.tier = Tier::Mixed;
        found.unexplained = unexplained.iter().map(|term| term.text.clone()).collect();
        let mut best: Option<(usize, SystemTime, &str)> = None;
        for (id, at, carries) in indexed.iter().flat_map(|indexed| &indexed.notes) {
            let held = unexplained
                .iter()
                .filter(|term| term.carried(carries))
                .count();
            let better = |(most, newest, _): &(usize, SystemTime, &str)| {
                held > *most || held == *most && at > newest
            };
            if held > 0 && best.as_ref().is_none_or(better) {
                best = Some((held, *at, id));
            }
        }
        let in_log = best.map_or(0, |(held, _, _)| held);
        found.r#where = if unexplained.is_empty() {
            match (in_id, in_title) {
                (0, 0) => "tender",
                (0, _) => "title",
                _ => "id",
            }
        } else if in_body > 0 && in_body >= in_pulse && in_body >= in_log {
            "body"
        } else if in_pulse > 0 && in_pulse >= in_log {
            "pulse"
        } else if let Some((_, _, note)) = best {
            found.note = note.into();
            "log"
        } else {
            "title"
        };
        Some(found)
    }
}

/// The best first: by tier, then where the title holds the terms, then what is open, then the fused rank.
fn rank_candidates(found: &mut [Candidate]) {
    let add_ranks = |found: &mut [Candidate], order: Vec<usize>| {
        for (at, index) in order.into_iter().enumerate() {
            found[index].rrf += 1.0 / (FIRST_RANK + at) as f64;
        }
    };
    let mut by_text: Vec<usize> = (0..found.len()).collect();
    by_text.sort_by(|a, b| found[*b].bm25.total_cmp(&found[*a].bm25));
    let mut by_time: Vec<usize> = (0..found.len()).collect();
    by_time.sort_by(|a, b| found[*b].last_active.cmp(&found[*a].last_active));
    add_ranks(found, by_text);
    add_ranks(found, by_time);
    found.sort_by(|a, b| {
        let tier = (a.tier as u8).cmp(&(b.tier as u8));
        let title = a.title_at.cmp(&b.title_at);
        let open = closed(&a.seed.status).cmp(&closed(&b.seed.status));
        let rank = b.rrf.total_cmp(&a.rrf);
        tier.then(title).then(open).then(rank)
    });
}

/// The seeds that an open seed blocks.
fn blocked_by_open(read: &GardenRead) -> HashSet<&str> {
    let open = read.seeds().iter().filter(|seed| !closed(&seed.status));
    let edges = open.flat_map(|seed| &seed.edges);
    let blocks = edges.filter(|edge| edge.kind == EDGE_BLOCKS);
    blocks.map(|edge| &edge.to[..]).collect()
}

fn satisfies(read: &GardenRead, seed: &Seed, is: &[String], blocked: &HashSet<&str>) -> bool {
    let closed = closed(&seed.status);
    if is.is_empty() {
        return !closed;
    }
    is.iter().any(|value| match &value[..] {
        "any" => true,
        "open" => !closed,
        "closed" => closed,
        "ready" => !closed && read.ready.contains(&seed.id),
        "blocked" => !closed && blocked.contains(&seed.id[..]),
        "parked" => seed.status == STATUS_PARKED,
        "waiting" => read.parties.waiting(seed),
        _ => false,
    })
}

/// Whether a seed is a step of the work of its agent, which has a seed above it too.
fn is_step(read: &GardenRead, seed: &Seed) -> bool {
    let agent = seed.last_execution_id.as_str().trim();
    let above = ancestors_of(seed, read.plots());
    above
        .iter()
        .any(|above| above.last_execution_id.as_str().trim() == agent)
}

fn has_tender_id(read: &GardenRead, seed: &Seed, wanted: &str) -> bool {
    seed.tender.as_ref().is_some_and(|tender| {
        tender.as_session() == Some(wanted)
            || tender.as_member().is_some_and(|key| key.as_str() == wanted)
            || read
                .parties
                .view(tender)
                .session_id
                .is_some_and(|id| id.as_str() == wanted)
    })
}

fn is_in_a_bed_named(read: &GardenRead, seed: &Seed, wanted: &[String]) -> bool {
    let root = root_of(seed, read.plots());
    let automated = root.automation_id > 0;
    let bed = read.own_bed(root);
    wanted.iter().any(|wanted| match &wanted[..] {
        "unassigned" | "none" => !automated && bed.is_none(),
        "automations" | "auto" => automated,
        wanted => {
            !automated
                && bed.is_some_and(|bed| {
                    to_lower(&bed.name).contains(wanted)
                        || to_lower(&bed.slug).contains(wanted)
                        || to_lower(&bed.id) == wanted
                })
        }
    })
}

fn ranges(spans: Vec<(usize, usize)>) -> Option<Vec<GardenSearchRange>> {
    let ranges = spans.into_iter().map(|(start, end)| GardenSearchRange {
        end: end as i64,
        start: start as i64,
    });
    Some(ranges.collect::<Vec<_>>()).filter(|ranges| !ranges.is_empty())
}

fn quote_into(hit: &mut GardenSearchHit, text: &str, spans: &[(usize, usize)]) {
    let (snippet, spans) = snippet_with_spans(text, spans);
    if !snippet.is_empty() {
        hit.snippet = Some(snippet);
        hit.snippet_ranges = ranges(spans);
    }
}
