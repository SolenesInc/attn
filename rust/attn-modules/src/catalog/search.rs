use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use attn_rt::golang::zero_if_null;
use serde::{Deserialize, Serialize};

use super::Effect;

pub const DEFAULT_SEARCH_LIMIT: i64 = 10;
pub const MAX_SEARCH_LIMIT: i64 = 25;

const WEIGHT_NAME: f64 = 3.0;
const WEIGHT_FAMILY: f64 = 2.0;
const WEIGHT_DESCRIPTION: f64 = 1.0;
const WEIGHT_ARGS: f64 = 0.3;

const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;
const BREVITY_BOOST: f64 = 0.5;
const PREFIX_WEIGHT: f64 = 0.3;
const MIN_PREFIX_LEN: usize = 4;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchArg {
    pub name: String,
    #[serde(rename = "type", skip_serializing_if = "String::is_empty")]
    pub type_name: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub doc: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchDoc {
    pub name: String,
    pub family: String,
    pub effect: Effect,
    pub signature: String,
    pub summary: String,
    pub description: String,
    pub args: Vec<SearchArg>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchOptions {
    #[serde(
        skip_serializing_if = "String::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub query: String,
    #[serde(
        skip_serializing_if = "String::is_empty",
        deserialize_with = "zero_if_null"
    )]
    pub family: String,
    #[serde(skip_serializing_if = "is_zero", deserialize_with = "zero_if_null")]
    pub limit: i64,
    #[serde(skip_serializing_if = "is_zero", deserialize_with = "zero_if_null")]
    pub offset: i64,
}

fn is_zero(n: &i64) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SearchHit {
    pub name: String,
    pub family: String,
    pub effect: Effect,
    pub signature: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<SearchArg>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct SearchNext {
    pub offset: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SearchResult {
    pub items: Vec<SearchHit>,
    pub total: usize,
    pub remaining: usize,
    pub next: Option<SearchNext>,
}

const FIELD_COUNT: usize = 4;
const FIELD_WEIGHTS: [f64; FIELD_COUNT] =
    [WEIGHT_NAME, WEIGHT_FAMILY, WEIGHT_DESCRIPTION, WEIGHT_ARGS];

struct Posting {
    doc: usize,
    weight: f64,
}

struct IndexedDoc {
    doc: SearchDoc,
    family_key: String,
    name_key: String,
    local_key: String,
    name_length: usize,
}

pub struct SearchIndex {
    docs: Vec<IndexedDoc>,
    postings: HashMap<String, Vec<Posting>>,
    words: Vec<String>,
    by_name: HashMap<String, usize>,
    by_local: HashMap<String, Vec<usize>>,
}

struct Scored {
    pos: usize,
    score: f64,
    exact: u8,
}

/// The names a query comes closest to, best first.
pub fn nearest_names<'a>(query: &str, names: &'a [String], limit: usize) -> Vec<&'a str> {
    if limit == 0 || names.is_empty() {
        return Vec::new();
    }
    let docs = names.iter().map(|name| SearchDoc {
        name: name.clone(),
        family: name
            .split_once('_')
            .map_or("", |(family, _)| family)
            .to_string(),
        ..SearchDoc::default()
    });
    let index = SearchIndex::new(docs.collect());
    let query_key = normalize_key(query);
    let prefix = |at: usize| common_prefix_len(&query_key, &index.docs[at].name_key);
    let mut ranked = index.rank(query, "", false);
    ranked.sort_by(|a, b| {
        (b.exact.cmp(&a.exact))
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| prefix(b.pos).cmp(&prefix(a.pos)))
            .then_with(|| a.pos.cmp(&b.pos))
    });
    let best = ranked.into_iter().take(limit);
    best.map(|hit| names[hit.pos].as_str()).collect()
}

fn index_doc(doc: SearchDoc) -> IndexedDoc {
    let family_key = normalize_key(&doc.family);
    let name_key = normalize_key(&doc.name);
    let local = local_command_name(&doc.name, &family_key);
    let local_key = normalize_key(&local);
    let name_length = tokenize(&local).0.len().max(1);
    IndexedDoc {
        doc,
        family_key,
        name_key,
        local_key,
        name_length,
    }
}

fn local_command_name(name: &str, family_key: &str) -> String {
    if !family_key.is_empty() {
        let prefix = format!("{family_key}_");
        if name.len() > prefix.len() && lower(name).starts_with(&prefix) {
            return String::from_utf8_lossy(&name.as_bytes()[prefix.len()..]).into_owned();
        }
    }
    name.to_string()
}

fn field_words(entry: &IndexedDoc) -> [Vec<String>; FIELD_COUNT] {
    let doc = &entry.doc;
    let local = local_command_name(&doc.name, &entry.family_key);
    let family = if !entry.family_key.is_empty() && entry.family_key != entry.name_key {
        search_words(&doc.family)
    } else {
        Vec::new()
    };
    let mut description = search_words(&doc.summary);
    description.extend(search_words(&doc.description));
    let args = doc.args.iter();
    let args = args.flat_map(|a| [search_words(&a.name), search_words(&a.doc)]);
    [
        search_words(&local),
        family,
        description,
        args.flatten().collect(),
    ]
}

impl SearchIndex {
    pub fn new(docs: Vec<SearchDoc>) -> SearchIndex {
        let docs: Vec<IndexedDoc> = docs.into_iter().map(index_doc).collect();
        let tokens: Vec<[Vec<String>; FIELD_COUNT]> = docs.iter().map(field_words).collect();
        let mut by_name = HashMap::new();
        let mut by_local: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, entry) in docs.iter().enumerate() {
            if !entry.name_key.is_empty() {
                by_name.entry(entry.name_key.clone()).or_insert(i);
            }
            if !entry.local_key.is_empty() {
                by_local.entry(entry.local_key.clone()).or_default().push(i);
            }
        }
        let average: [f64; FIELD_COUNT] = std::array::from_fn(|field| {
            let total: usize = tokens.iter().map(|doc| doc[field].len()).sum();
            if total == 0 {
                1.0
            } else {
                total as f64 / docs.len() as f64
            }
        });
        let mut postings: HashMap<String, Vec<Posting>> = HashMap::new();
        for (doc, fields) in tokens.iter().enumerate() {
            let mut weights: HashMap<&str, f64> = HashMap::new();
            for (field, words) in fields.iter().enumerate() {
                if words.is_empty() {
                    continue;
                }
                let norm = 1.0 - BM25_B + BM25_B * words.len() as f64 / average[field];
                let weight = FIELD_WEIGHTS[field] / norm;
                for word in words {
                    *weights.entry(word).or_default() += weight;
                }
            }
            for (word, weight) in weights {
                let list = postings.entry(word.to_string()).or_default();
                list.push(Posting { doc, weight });
            }
        }
        let mut words: Vec<String> = postings.keys().cloned().collect();
        words.sort();
        SearchIndex {
            docs,
            postings,
            words,
            by_name,
            by_local,
        }
    }

    pub fn search(&self, options: &SearchOptions) -> SearchResult {
        let limit = match options.limit {
            ..=0 => DEFAULT_SEARCH_LIMIT,
            limit => limit.min(MAX_SEARCH_LIMIT),
        } as usize;
        let offset = usize::try_from(options.offset.max(0)).unwrap_or(usize::MAX);
        let family_key = normalize_key(&options.family);
        let ranked = self.rank(&options.query, &family_key, true);
        let total = ranked.len();
        if offset >= total {
            return SearchResult {
                total,
                ..SearchResult::default()
            };
        }
        let page = ranked[offset..].iter().take(limit);
        let items: Vec<SearchHit> = page.map(|hit| self.hit_for(hit.pos)).collect();
        let remaining = total - offset - items.len();
        let next = (remaining > 0).then(|| SearchNext {
            offset: offset + items.len(),
        });
        SearchResult {
            items,
            total,
            remaining,
            next,
        }
    }

    fn hit_for(&self, pos: usize) -> SearchHit {
        let doc = &self.docs[pos].doc;
        SearchHit {
            name: doc.name.clone(),
            family: doc.family.clone(),
            effect: doc.effect.clone(),
            signature: doc.signature.clone(),
            summary: doc.summary.clone(),
            args: doc.args.clone(),
            note: String::new(),
        }
    }

    fn in_scope(&self, pos: usize, family_key: &str) -> bool {
        if family_key.is_empty() {
            return true;
        }
        let entry = &self.docs[pos];
        entry.family_key == family_key
            || entry.name_key == family_key
            || entry
                .name_key
                .strip_prefix(family_key)
                .is_some_and(|rest| rest.starts_with('_'))
    }

    fn by_doc_name(&self, a: &Scored, b: &Scored) -> Ordering {
        self.docs[a.pos].doc.name.cmp(&self.docs[b.pos].doc.name)
    }

    fn rank(&self, query: &str, family_key: &str, browse_on_empty: bool) -> Vec<Scored> {
        let mut terms = search_words(query);
        let mut unique = HashSet::new();
        terms.retain(|term| unique.insert(term.clone()));
        if terms.is_empty() {
            if !browse_on_empty {
                return Vec::new();
            }
            let in_scope = (0..self.docs.len()).filter(|&pos| self.in_scope(pos, family_key));
            let mut all: Vec<Scored> = in_scope
                .map(|pos| Scored {
                    pos,
                    score: 0.0,
                    exact: 0,
                })
                .collect();
            all.sort_by(|a, b| self.by_doc_name(a, b));
            return all;
        }

        let n = self.docs.len();
        let mut scores = vec![0.0; n];
        let mut matched = Vec::new();
        let mut seen = vec![false; n];
        let mut best = vec![0.0; n];
        let mut touched = Vec::new();

        for term in &terms {
            touched.clear();
            self.score_word(term, 1.0, family_key, &mut best, &mut touched);
            if term.len() >= MIN_PREFIX_LEN {
                for word in self.prefix_matches(term) {
                    self.score_word(word, PREFIX_WEIGHT, family_key, &mut best, &mut touched);
                }
            }
            for &pos in &touched {
                if !std::mem::replace(&mut seen[pos], true) {
                    matched.push(pos);
                }
                scores[pos] += std::mem::take(&mut best[pos]);
            }
        }

        let mut exact = vec![0; n];
        let key = normalize_key(query);
        if !key.is_empty() {
            let local = self.by_local.get(&key).into_iter().flatten();
            let named = self.by_name.get(&key);
            for (tier, &pos) in local.map(|pos| (1, pos)).chain(named.map(|pos| (2, pos))) {
                if !self.in_scope(pos, family_key) {
                    continue;
                }
                exact[pos] = tier;
                if !std::mem::replace(&mut seen[pos], true) {
                    matched.push(pos);
                }
            }
        }

        let mut out: Vec<Scored> = matched
            .into_iter()
            .map(|pos| Scored {
                pos,
                score: scores[pos] * (1.0 + BREVITY_BOOST / self.docs[pos].name_length as f64),
                exact: exact[pos],
            })
            .collect();
        out.sort_by(|a, b| {
            (b.exact.cmp(&a.exact))
                .then_with(|| b.score.total_cmp(&a.score))
                .then_with(|| self.by_doc_name(a, b))
        });
        out
    }

    fn score_word(
        &self,
        word: &str,
        factor: f64,
        family_key: &str,
        best: &mut [f64],
        touched: &mut Vec<usize>,
    ) {
        let Some(list) = self.postings.get(word) else {
            return;
        };
        let df = list.len() as f64;
        let idf = (1.0 + (self.docs.len() as f64 - df + 0.5) / (df + 0.5)).ln();
        for posting in list {
            if !self.in_scope(posting.doc, family_key) {
                continue;
            }
            let score =
                (factor * idf * posting.weight * (BM25_K1 + 1.0)) / (posting.weight + BM25_K1);
            if score > best[posting.doc] {
                if best[posting.doc] == 0.0 {
                    touched.push(posting.doc);
                }
                best[posting.doc] = score;
            }
        }
    }

    fn prefix_matches<'a>(&'a self, term: &'a str) -> impl Iterator<Item = &'a str> {
        let start = self.words.partition_point(|word| word.as_str() < term);
        self.words[start..]
            .iter()
            .map(String::as_str)
            .take_while(move |word| word.starts_with(term))
            .filter(move |word| *word != term)
    }
}

fn lower(text: &str) -> String {
    text.chars().flat_map(|c| c.to_lowercase().next()).collect()
}

fn normalize_key(text: &str) -> String {
    let lowered = lower(text.trim());
    let words = lowered.split([' ', '_', '-', '\t']);
    let words: Vec<&str> = words.filter(|word| !word.is_empty()).collect();
    words.join("_")
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(a, b)| a == b).count()
}

fn search_words(text: &str) -> Vec<String> {
    let (parts, wholes) = tokenize(text);
    let words = parts.iter().chain(&wholes);
    words.map(|word| stem_plural(word)).collect()
}

fn tokenize(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut parts, mut wholes) = (Vec::new(), Vec::new());
    let runs = text.split(|c: char| !c.is_ascii_alphanumeric());
    for run in runs.filter(|run| !run.is_empty()) {
        let letters = run.as_bytes();
        let mut start = 0;
        for at in 1..letters.len() {
            let (before, here) = (letters[at - 1], letters[at]);
            let word_begins = !before.is_ascii_uppercase() && here.is_ascii_uppercase();
            let acronym_ends = before.is_ascii_uppercase()
                && here.is_ascii_uppercase()
                && letters.get(at + 1).is_some_and(u8::is_ascii_lowercase);
            if word_begins || acronym_ends {
                parts.push(run[start..at].to_ascii_lowercase());
                start = at;
            }
        }
        parts.push(run[start..].to_ascii_lowercase());
        if start > 0 {
            wholes.push(run.to_ascii_lowercase());
        }
    }
    (parts, wholes)
}

fn stem_plural(word: &str) -> String {
    let ends = |endings: &[&str]| endings.iter().any(|ending| word.ends_with(ending));
    let length = word.len();
    if length > 4 && ends(&["ies"]) {
        return format!("{}y", &word[..length - 3]);
    }
    if length > 4 && ends(&["sses", "shes", "ches", "xes", "zes", "uses"]) {
        return word[..length - 2].to_string();
    }
    if length > 2 && ends(&["s"]) && !ends(&["ss", "us", "is"]) {
        return word[..length - 1].to_string();
    }
    word.to_string()
}
