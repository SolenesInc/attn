//! Go's internal/store/legacy_migration_policy.go.

use attn_rt::golang::text::to_lower;
use attn_transcript::sessioncost::{LedgerKey, Usage};

use crate::session_cost::{SessionCostObservation, SessionCostState};

const LEGACY_LONG_CONTEXT_PROMPT_TOKENS: i64 = 272_000;

const LEGACY_LONG_CONTEXT_MODELS: &[&str] = &[
    "gpt-5.5",
    "gpt-5.6-sol",
    "gpt-5.6-terra",
    "gpt-5.6-luna",
    "gpt-6-astra",
    "gpt-6-sol",
    "gpt-6-luna",
    "gpt-6.1-sol",
    "codex-auto-review",
];

fn legacy_cost_ledger_key(model: &str, purpose: &str) -> LedgerKey {
    LedgerKey::new(model, purpose)
}

fn legacy_observation_ledger_key(observation: &SessionCostObservation) -> LedgerKey {
    let mut key = legacy_cost_ledger_key(&observation.model, &observation.purpose);
    let usage = &observation.usage;
    let prompt_tokens = [
        usage.input_tokens,
        usage.cache_read_input_tokens,
        usage.cache_write_5m_input_tokens,
        usage.cache_write_1h_input_tokens,
        usage.unclassified_cache_write_tokens,
    ]
    .into_iter()
    .fold(0, i64::wrapping_add);
    key.long_context = LEGACY_LONG_CONTEXT_MODELS.contains(&key.model.as_str())
        && prompt_tokens > LEGACY_LONG_CONTEXT_PROMPT_TOKENS;
    key.fast_mode = observation.fast_mode;
    key
}

pub fn rekey_legacy_long_context_observations(
    state: &mut SessionCostState,
    only_model: &str,
) -> bool {
    let Some(ledger) = &mut state.ledger else {
        return false;
    };
    let mut changed = false;
    for observation in state.observations.values() {
        let left = match only_model {
            "" => observation.model == "gpt-6.1-sol",
            only => observation.model != only,
        };
        if left {
            continue;
        }
        let standard = legacy_cost_ledger_key(&observation.model, &observation.purpose);
        let key = legacy_observation_ledger_key(observation);
        if key == standard {
            continue;
        }
        let rest = ledger.get(&standard).copied().unwrap_or_default();
        let rest = rest.subtract(&observation.usage);
        if rest == Usage::default() {
            ledger.remove(&standard);
        } else {
            ledger.insert(standard, rest);
        }
        let moved = ledger.get(&key).copied().unwrap_or_default();
        ledger.insert(key, moved.add(&observation.usage));
        changed = true;
    }
    changed
}

const LEGACY_SLUG_MAX_WORDS: usize = 6;
const LEGACY_SLUG_MAX_CHARS: usize = 100;

const LEGACY_SLUG_STOP_WORDS: &[&str] = &[
    "a", "an", "the", "of", "in", "on", "at", "to", "for", "with", "by", "from", "and", "or", "as",
    "is", "into", "its", "it",
];

pub fn legacy_garden_step_slug(title: &str) -> String {
    let words = legacy_slug_words(title);
    let mut kept: Vec<&String> = words
        .iter()
        .filter(|word| !LEGACY_SLUG_STOP_WORDS.contains(&word.as_str()))
        .collect();
    if kept.is_empty() {
        kept = words.iter().collect();
    }
    kept.truncate(LEGACY_SLUG_MAX_WORDS);
    let mut slug = kept
        .into_iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join("-");
    if slug.len() > LEGACY_SLUG_MAX_CHARS {
        slug.truncate(LEGACY_SLUG_MAX_CHARS);
        slug = slug.trim_matches('-').to_string();
    }
    if slug.is_empty() {
        return "seed".to_string();
    }
    slug
}

fn legacy_slug_words(title: &str) -> Vec<String> {
    to_lower(title.trim())
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit()))
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}
