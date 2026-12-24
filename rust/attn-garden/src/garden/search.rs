use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::SystemTime;

use attn_protocol::go_values::{MAX_TITLE_CHARS, REFUSAL_INVALID_INPUT, REFUSAL_LIMIT};
use attn_rt::docstore::{self, Schema, TextMatch};
use attn_rt::golang;
use attn_rt::golang::text::to_lower;

use super::{
    Refusable, Seed, chars, closed, notes_schema, refuse, seed_bodies_schema, seeds_schema,
};

pub const DEFAULT_SEARCH_RESULTS: usize = 10;
pub const MAX_SEARCH_QUERY_CHARS: i64 = MAX_TITLE_CHARS;
pub const SNIPPET_CHARS: usize = 160;

/// Where a stretch of text is, in bytes: its start and its end.
pub type Span = (usize, usize);

/// Where a search found a seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Title,
    Body,
    Log,
}

impl Place {
    pub fn as_str(self) -> &'static str {
        match self {
            Place::Title => "title",
            Place::Body => "body",
            Place::Log => "log",
        }
    }

    pub fn schema(self) -> Schema {
        match self {
            Place::Title => seeds_schema(),
            Place::Body => seed_bodies_schema(),
            Place::Log => notes_schema(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    pub seed: Arc<Seed>,
    pub place: Place,
    /// The document of the place's collection to quote.
    pub quoted_id: String,
    pub last_active: SystemTime,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ranked {
    pub hits: Vec<SearchHit>,
    /// How many seeds carry every word.
    pub matched: usize,
    pub partial: usize,
}

pub fn search_words(query: &str) -> Refusable<Vec<String>> {
    let query = query.trim();
    let length = chars(query);
    if length > MAX_SEARCH_QUERY_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_query_chars={MAX_SEARCH_QUERY_CHARS}, asked for {length}; search takes the words that name the work, not a whole body"
            ),
        );
    }
    let words = docstore::words(query);
    if words.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a search needs words to look for: `{attn seed search <words>}`",
        );
    }
    Ok(words)
}

/// The matches of titles and of bodies as matches with two fields, the title first.
pub fn join_seed_text(
    title_rows: Vec<TextMatch>,
    body_rows: Vec<TextMatch>,
    words: usize,
) -> Vec<TextMatch> {
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut joined: Vec<TextMatch> = Vec::with_capacity(title_rows.len() + body_rows.len());
    for (field, rows) in [title_rows, body_rows].into_iter().enumerate() {
        for mut row in rows {
            let at = *index.entry(row.id.clone()).or_insert_with(|| {
                joined.push(TextMatch {
                    id: row.id.clone(),
                    key: row.key.clone(),
                    created_at: row.created_at,
                    score: vec![0.0; 2],
                    carries: vec![vec![false; words]; 2],
                });
                joined.len() - 1
            });
            joined[at].score[field] = row.score[0];
            joined[at].carries[field] = row.carries.swap_remove(0);
        }
    }
    joined
}

struct Candidate<'a> {
    seed: &'a Arc<Seed>,
    last_active: SystemTime,
    carries: Vec<bool>,
    title_all: bool,
    coverage: usize,
    quoted: Option<(Place, &'a str)>,
    quoted_coverage: usize,
    quoted_at: SystemTime,
    bm25: f64,
    log_score: f64,
    rrf: f64,
}

fn state_changed(seed: &Seed) -> SystemTime {
    golang::parse_rfc3339(&seed.state_changed_at).unwrap_or_else(golang::zero_time)
}

fn highest_first(a: f64, b: f64) -> Ordering {
    b.partial_cmp(&a).unwrap_or(Ordering::Equal)
}

/// The rank of the best in each of the two lists that are added up.
const FIRST_RANK: usize = 10;
/// How many places an open seed gains.
const OPEN_GAINS: usize = 5;

/// Orders the seeds that match by how well the words fit and how lately they were worked on.
pub fn rank(
    words: &[String],
    seed_rows: &[TextMatch],
    note_rows: &[TextMatch],
    seeds: &[Arc<Seed>],
) -> Ranked {
    let candidates = seeds.iter().map(|seed| Candidate {
        seed,
        last_active: state_changed(seed),
        carries: vec![false; words.len()],
        title_all: false,
        coverage: 0,
        quoted: None,
        quoted_coverage: 0,
        quoted_at: golang::zero_time(),
        bm25: 0.0,
        log_score: 0.0,
        rrf: 0.0,
    });
    let mut rows: Vec<Candidate> = candidates.collect();
    let index = seeds.iter().enumerate();
    let index: HashMap<&str, usize> = index.map(|(at, seed)| (&seed.id[..], at)).collect();
    for match_ in seed_rows {
        let Some(at) = index.get(&match_.id[..]) else {
            continue;
        };
        let row = &mut rows[*at];
        row.last_active = row.last_active.max(match_.created_at);
        for (place, carried) in [Place::Title, Place::Body].into_iter().zip(&match_.carries) {
            let count = merge_carried(&mut row.carries, carried);
            if place == Place::Title {
                row.title_all = count == words.len();
            }
            if count > row.quoted_coverage {
                row.quoted_coverage = count;
                row.quoted = Some((place, &match_.id));
            }
        }
        row.bm25 = 10.0 * match_.score[0] + 3.0 * match_.score[1];
    }
    for note in note_rows {
        let Some(at) = index.get(&note.key[..]) else {
            continue;
        };
        let row = &mut rows[*at];
        row.last_active = row.last_active.max(note.created_at);
        row.log_score = row.log_score.max(note.score[0]);
        let count = merge_carried(&mut row.carries, &note.carries[0]);
        let from_log = matches!(row.quoted, Some((Place::Log, _)));
        let newer = from_log && note.created_at > row.quoted_at;
        if count > row.quoted_coverage || count == row.quoted_coverage && newer {
            row.quoted_coverage = count;
            row.quoted_at = note.created_at;
            row.quoted = Some((Place::Log, &note.id));
        }
    }
    for row in &mut rows {
        row.coverage = row.carries.iter().filter(|carried| **carried).count();
        row.bm25 += row.log_score;
    }
    rows.retain(|row| row.coverage > 0);
    let matched = rows
        .iter()
        .filter(|row| row.coverage == words.len())
        .count();
    let partial = rows.len() - matched;

    rows.sort_by(|a, b| highest_first(a.bm25, b.bm25));
    add_ranks(&mut rows);
    rows.sort_by_key(|row| std::cmp::Reverse(row.last_active));
    add_ranks(&mut rows);
    rows.sort_by(|a, b| {
        let title = b.title_all.cmp(&a.title_all);
        title
            .then(b.coverage.cmp(&a.coverage))
            .then(highest_first(a.rrf, b.rrf))
    });
    let mut placed: Vec<(usize, Candidate)> = rows.into_iter().enumerate().collect();
    placed.sort_by_key(|(at, row)| match closed(&row.seed.status) {
        true => at + OPEN_GAINS,
        false => *at,
    });
    let hits = placed.into_iter().filter_map(|(_, row)| {
        let (place, quoted) = row.quoted?;
        Some(SearchHit {
            seed: Arc::clone(row.seed),
            place,
            quoted_id: quoted.into(),
            last_active: row.last_active,
        })
    });
    Ranked {
        hits: hits.collect(),
        matched,
        partial,
    }
}

fn add_ranks(rows: &mut [Candidate]) {
    for (at, row) in rows.iter_mut().enumerate() {
        row.rrf += 1.0 / (FIRST_RANK + at) as f64;
    }
}

fn merge_carried(into: &mut [bool], from: &[bool]) -> usize {
    let mut count = 0;
    for (held, carried) in into.iter_mut().zip(from) {
        if *carried {
            *held = true;
            count += 1;
        }
    }
    count
}

#[derive(Debug, Clone, PartialEq)]
pub struct SimilarHit {
    pub seed: Arc<Seed>,
    pub last_active: SystemTime,
    pub title_index: usize,
}

const MAX_SIMILAR: usize = 3;

/// The open seeds that look like the titles about to be planted, the best of each title first.
pub fn similar(
    title_rows: &[Vec<TextMatch>],
    seeds: &[Arc<Seed>],
    excluded_ids: &[String],
) -> Vec<SimilarHit> {
    let open = seeds
        .iter()
        .filter(|seed| !closed(&seed.status) && !excluded_ids.contains(&seed.id));
    let open: HashMap<&str, &Arc<Seed>> = open.map(|seed| (&seed.id[..], seed)).collect();
    let lists = title_rows.iter().map(|rows| {
        let mut rows: Vec<&TextMatch> = rows
            .iter()
            .filter(|row| open.contains_key(&row.id[..]))
            .collect();
        let score = |row: &TextMatch| 10.0 * row.score[0] + row.score[1];
        rows.sort_by(|a, b| highest_first(score(a), score(b)));
        rows
    });
    let lists: Vec<Vec<&TextMatch>> = lists.collect();
    let longest = lists.iter().map(Vec::len).max().unwrap_or(0);
    let mut seen = HashSet::new();
    let mut similar = Vec::new();
    for rank in 0..longest {
        for (title_index, rows) in lists.iter().enumerate() {
            let Some(row) = rows.get(rank).filter(|row| seen.insert(&row.id[..])) else {
                continue;
            };
            let seed = open[&row.id[..]];
            similar.push(SimilarHit {
                seed: Arc::clone(seed),
                last_active: state_changed(seed).max(row.created_at),
                title_index,
            });
            if similar.len() == MAX_SIMILAR {
                return similar;
            }
        }
    }
    similar
}

pub fn snippet(text: &str, spans: &[Span]) -> String {
    snippet_with_spans(text, spans).0
}

/// The line with the most spans, cut to a length around the first, and the spans within it.
pub fn snippet_with_spans(text: &str, spans: &[Span]) -> (String, Vec<Span>) {
    let (line, line_start, at) = best_line(text, spans);
    let trimmed = line.trim_start_matches([' ', '\t']);
    let left = line.len() - trimmed.len();
    let line = trimmed.trim_end_matches([' ', '\t']);
    let (line_start, at) = (line_start + left, at.saturating_sub(left).min(line.len()));
    let length = line.chars().count();
    if length <= SNIPPET_CHARS {
        let spans = project_spans(spans, line_start, line_start + line.len(), 0);
        return (line.into(), spans);
    }
    let start = chars_before(line, at).saturating_sub(SNIPPET_CHARS / 3);
    let start = start.min(length - SNIPPET_CHARS);
    let end = start + SNIPPET_CHARS;
    let offset = |chars| {
        line.char_indices()
            .nth(chars)
            .map_or(line.len(), |(at, _)| at)
    };
    let (from, to) = (offset(start), offset(end));
    let before = if start > 0 { "…" } else { "" };
    let after = if end < length { "…" } else { "" };
    let spans = project_spans(spans, line_start + from, line_start + to, before.len());
    (format!("{before}{}{after}", &line[from..to]), spans)
}

/// Go counts each byte of a character that the offset cuts.
fn chars_before(line: &str, at: usize) -> usize {
    let whole = line.floor_char_boundary(at);
    line[..whole].chars().count() + (at - whole)
}

fn project_spans(spans: &[Span], start: usize, end: usize, shift: usize) -> Vec<Span> {
    let inside = spans
        .iter()
        .map(|span| (span.0.max(start), span.1.min(end)))
        .filter(|span| span.0 < span.1);
    merge_spans(
        inside
            .map(|span| (span.0 - start + shift, span.1 - start + shift))
            .collect(),
    )
}

pub fn merge_spans(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_unstable();
    spans.dedup_by(|next, held| {
        let touch = next.0 <= held.1;
        if touch {
            held.1 = held.1.max(next.1);
        }
        touch
    });
    spans
}

pub fn text_ranges(haystack: &str, terms: &[String]) -> Vec<Span> {
    let lower = to_lower(haystack);
    if lower.len() != haystack.len() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for term in terms {
        let term = to_lower(term);
        if !term.is_empty() {
            let matches = lower.match_indices(&term);
            found.extend(matches.map(|(at, _)| (at, at + term.len())));
        }
    }
    merge_spans(found)
}

fn best_line<'a>(text: &'a str, spans: &[Span]) -> (&'a str, usize, usize) {
    let mut best = (text.split('\n').next().unwrap_or(text), 0, 0);
    let (mut most, mut offset) = (0, 0);
    for line in text.split_inclusive('\n') {
        let within = offset..offset + line.len();
        let starts = spans.iter().map(|span| span.0);
        let starts: Vec<usize> = starts.filter(|start| within.contains(start)).collect();
        if starts.len() > most
            && let Some(first) = starts.iter().min()
        {
            most = starts.len();
            best = (line.trim_end_matches('\n'), offset, first - offset);
        }
        offset += line.len();
    }
    best
}
