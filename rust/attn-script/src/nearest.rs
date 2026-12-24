use std::collections::{BTreeMap, HashMap, HashSet};

const WEIGHT_NAME: f64 = 3.0;
const WEIGHT_FAMILY: f64 = 2.0;

const BM25_K1: f64 = 1.2;
const BM25_B: f64 = 0.75;
const BREVITY_BOOST: f64 = 0.5;
const PREFIX_WEIGHT: f64 = 0.3;
const MIN_PREFIX_LEN: usize = 4;

struct IndexedName {
    name_key: String,
    local_key: String,
    name_length: usize,
    fields: [Field; 2],
}

struct Field {
    weight: f64,
    words: Vec<String>,
}

struct Posting {
    name: usize,
    weight: f64,
}

type Postings = BTreeMap<String, Vec<Posting>>;

/// Go's catalog.NearestNames: the names a query comes closest to, best first.
pub fn nearest_names<'a>(query: &str, names: &'a [String], limit: usize) -> Vec<&'a str> {
    let index: Vec<IndexedName> = names.iter().map(|name| index_name(name)).collect();
    let postings = postings_of(&index);
    let query_key = normalize_key(query);

    let mut scores = vec![0.0; index.len()];
    let mut matched = HashSet::new();
    let mut seen = HashSet::new();
    for term in search_words(query) {
        if !seen.insert(term.clone()) {
            continue;
        }
        for (name, score) in best_scores(&term, &postings, index.len()) {
            scores[name] += score;
            matched.insert(name);
        }
    }

    let tier = |at: usize| {
        let entry = &index[at];
        if query_key.is_empty() {
            0
        } else if entry.name_key == query_key
            && index[..at]
                .iter()
                .all(|earlier| earlier.name_key != query_key)
        {
            2
        } else {
            i32::from(entry.local_key == query_key)
        }
    };
    let mut ranked: Vec<_> = (0..index.len())
        .map(|at| (tier(at), at))
        .filter(|(tier, at)| *tier > 0 || matched.contains(at))
        .map(|(tier, at)| {
            let entry = &index[at];
            let score = scores[at] * (1.0 + BREVITY_BOOST / entry.name_length as f64);
            let prefix = common_prefix_len(&query_key, &entry.name_key);
            (tier, score, prefix, at)
        })
        .collect();
    ranked.sort_by(|a, b| {
        (b.0.cmp(&a.0))
            .then(b.1.total_cmp(&a.1))
            .then(b.2.cmp(&a.2))
            .then(a.3.cmp(&b.3))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|(_, _, _, at)| names[at].as_str())
        .collect()
}

fn index_name(name: &str) -> IndexedName {
    let family = name.split_once('_').map_or("", |(family, _)| family);
    let family_key = normalize_key(family);
    let name_key = normalize_key(name);
    let local = local_command_name(name, &family_key);
    let family_words = if !family_key.is_empty() && family_key != name_key {
        search_words(family)
    } else {
        Vec::new()
    };
    IndexedName {
        local_key: normalize_key(local),
        name_length: tokenize(local).0.len().max(1),
        fields: [
            Field {
                weight: WEIGHT_NAME,
                words: search_words(local),
            },
            Field {
                weight: WEIGHT_FAMILY,
                words: family_words,
            },
        ],
        name_key,
    }
}

fn local_command_name<'a>(name: &'a str, family_key: &str) -> &'a str {
    let prefix = format!("{family_key}_");
    if !family_key.is_empty() && name.len() > prefix.len() && lower(name).starts_with(&prefix) {
        return name.get(prefix.len()..).unwrap_or(name);
    }
    name
}

fn postings_of(index: &[IndexedName]) -> Postings {
    let average: [f64; 2] = std::array::from_fn(|field| {
        let total: usize = index.iter().map(|e| e.fields[field].words.len()).sum();
        if total == 0 {
            1.0
        } else {
            total as f64 / index.len() as f64
        }
    });
    let mut postings = Postings::new();
    for (name, entry) in index.iter().enumerate() {
        let mut weights: HashMap<&str, f64> = HashMap::new();
        for (field, average) in entry.fields.iter().zip(average) {
            let norm = 1.0 - BM25_B + BM25_B * field.words.len() as f64 / average;
            for word in &field.words {
                *weights.entry(word).or_default() += field.weight / norm;
            }
        }
        for (word, weight) in weights {
            let list = postings.entry(word.to_string()).or_default();
            list.push(Posting { name, weight });
        }
    }
    postings
}

fn best_scores(term: &str, postings: &Postings, names: usize) -> HashMap<usize, f64> {
    let mut best: HashMap<usize, f64> = HashMap::new();
    let begins = term.len() >= MIN_PREFIX_LEN;
    let near = postings
        .range(term.to_string()..)
        .take_while(|(word, _)| word.starts_with(term))
        .filter(|(word, _)| begins || *word == term);
    for (word, list) in near {
        let factor = if word == term { 1.0 } else { PREFIX_WEIGHT };
        let df = list.len() as f64;
        let idf = (1.0 + (names as f64 - df + 0.5) / (df + 0.5)).ln();
        for posting in list {
            let score =
                (factor * idf * posting.weight * (BM25_K1 + 1.0)) / (posting.weight + BM25_K1);
            let kept = best.entry(posting.name).or_insert(score);
            *kept = kept.max(score);
        }
    }
    best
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
    parts
        .iter()
        .chain(&wholes)
        .map(|word| stem_plural(word))
        .collect()
}

fn tokenize(text: &str) -> (Vec<String>, Vec<String>) {
    let (mut parts, mut wholes) = (Vec::new(), Vec::new());
    for run in text.split(|c: char| !c.is_ascii_alphanumeric()) {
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
        if !run.is_empty() {
            parts.push(run[start..].to_ascii_lowercase());
        }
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
