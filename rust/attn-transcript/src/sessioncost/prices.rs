use super::RateCard;

pub(super) fn built_in_rate_card(model: &str) -> Option<RateCard> {
    let card = BUILT_IN_RATE_CARDS.iter().find(|(name, _)| *name == model);
    card.map(|(_, card)| *card)
}

const BUILT_IN_RATE_CARDS: &[(&str, RateCard)] = &[
    (
        "claude-fable-5-2",
        with_cache_read(anthropic_rates(8.0, 40.0), 0.2),
    ),
    (
        "claude-fable-5-1",
        with_cache_read(anthropic_rates(10.0, 50.0), 0.25),
    ),
    ("claude-fable-5", anthropic_rates(10.0, 50.0)),
    // https://platform.claude.com/docs/en/about-claude/pricing (2026-12-23).
    (
        "claude-opus-5-6",
        with_cache_read(anthropic_rates(4.0, 20.0), 0.2),
    ),
    (
        "claude-sonnet-5-6",
        with_cache_read(anthropic_rates(2.0, 10.0), 0.1),
    ),
    (
        "claude-opus-5-5",
        with_cache_read(anthropic_rates(4.0, 20.0), 0.2),
    ),
    ("claude-opus-5", anthropic_rates(5.0, 25.0)),
    ("claude-opus-4-8", anthropic_rates(5.0, 25.0)),
    ("claude-opus-4-6", anthropic_rates(5.0, 25.0)),
    (
        "claude-sonnet-5-5",
        with_cache_read(anthropic_rates(2.0, 10.0), 0.1),
    ),
    ("claude-sonnet-5", anthropic_rates(2.0, 10.0)),
    ("claude-sonnet-4-6", anthropic_rates(3.0, 15.0)),
    ("claude-haiku-4-5", anthropic_rates(1.0, 5.0)),
    ("claude-haiku-4-5-20251001", anthropic_rates(1.0, 5.0)),
    ("gpt-5-codex", open_ai_rates(1.25, 10.0, 0.125, 0.0)),
    ("gpt-5.3-codex", open_ai_rates(1.75, 14.0, 0.175, 0.0)),
    ("gpt-5.4-mini", open_ai_rates(0.75, 4.5, 0.075, 0.0)),
    ("gpt-5.5", open_ai_rates(5.0, 30.0, 0.5, 0.0)),
    ("gpt-5.6-sol", open_ai_rates(4.0, 20.0, 0.4, 5.0)),
    ("gpt-5.6-terra", open_ai_rates(2.0, 12.0, 0.2, 2.5)),
    ("gpt-5.6-luna", open_ai_rates(0.2, 1.2, 0.02, 0.25)),
    ("gpt-6-astra", open_ai_rates(10.0, 50.0, 1.0, 12.5)),
    ("gpt-6-sol", open_ai_rates(2.0, 10.0, 0.2, 2.5)),
    ("gpt-6-luna", open_ai_rates(0.1, 0.5, 0.01, 0.125)),
    // https://developers.openai.com/api/docs/models/gpt-6.1-sol (2026-09-29).
    ("gpt-6.1-sol", open_ai_rates(2.0, 10.0, 0.1, 2.5)),
    // https://developers.openai.com/api/docs/models/gpt-6.1-terra (2026-12-07).
    ("gpt-6.1-terra", open_ai_rates(1.0, 5.0, 0.05, 1.25)),
    // https://developers.openai.com/api/docs/models/gpt-6.2-sol (2026-12-23).
    ("gpt-6.2-sol", open_ai_rates(2.0, 10.0, 0.1, 2.5)),
    // https://developers.openai.com/api/docs/models/gpt-6.3-astra (2026-12-23).
    ("gpt-6.3-astra", open_ai_rates(8.0, 40.0, 0.4, 10.0)),
];

pub(super) fn fast_rate_multiplier(model: &str) -> Option<f64> {
    Some(match model {
        // https://platform.claude.com/docs/en/about-claude/pricing (2026-12-23), Fast mode pricing.
        "claude-opus-5-6" => 2.0,
        "claude-fable-5-2" => 2.0,
        "claude-opus-5-5" => 2.0,
        "claude-opus-5" => 2.0,
        "claude-opus-4-8" => 2.0,
        "claude-opus-4-6" => 6.0,
        // https://developers.openai.com/api/docs/pricing (2026-12-23), Fast table.
        "gpt-6.3-astra" => 2.0,
        "gpt-6.2-sol" => 2.0,
        "gpt-6.1-sol" => 2.0,
        "gpt-6.1-terra" => 2.0,
        "gpt-6-astra" => 2.0,
        "gpt-6-sol" => 2.0,
        "gpt-6-luna" => 2.0,
        "gpt-5.6-sol" => 2.0,
        "gpt-5.6-terra" => 2.0,
        "gpt-5.6-luna" => 2.0,
        "gpt-5.5" => 2.5,
        "gpt-5.4-mini" => 2.0,
        "gpt-5.3-codex" => 2.0,
        _ => return None,
    })
}

impl RateCard {
    fn times(self, input: f64, output: f64) -> RateCard {
        RateCard {
            input_usd_per_mtok: self.input_usd_per_mtok * input,
            output_usd_per_mtok: self.output_usd_per_mtok * output,
            cache_read_usd_per_mtok: self.cache_read_usd_per_mtok * input,
            cache_write_5m_usd_per_mtok: self.cache_write_5m_usd_per_mtok * input,
            cache_write_1h_usd_per_mtok: self.cache_write_1h_usd_per_mtok * input,
        }
    }

    pub(super) fn fast(self, multiplier: f64) -> RateCard {
        self.times(multiplier, multiplier)
    }

    pub(super) fn long_context(self) -> RateCard {
        self.times(
            OPEN_AI_LONG_CONTEXT_INPUT_MULTIPLIER,
            OPEN_AI_LONG_CONTEXT_OUTPUT_MULTIPLIER,
        )
    }
}

pub const CODEX_AUTO_REVIEW_ALIAS: &str = "codex-auto-review";

pub const OPEN_AI_BILLING_MODELS: [&str; 14] = [
    "gpt-6.3-astra",
    "gpt-6.2-sol",
    "gpt-6.1-terra",
    "gpt-6.1-sol",
    "gpt-6-luna",
    "gpt-6-sol",
    "gpt-6-astra",
    "gpt-5.6-luna",
    "gpt-5.6-terra",
    "gpt-5.6-sol",
    "gpt-5.5",
    "gpt-5.4-mini",
    "gpt-5.3-codex",
    "gpt-5-codex",
];

pub fn default_billed_as(alias: &str) -> Option<&'static str> {
    (alias == CODEX_AUTO_REVIEW_ALIAS).then_some("gpt-6-luna")
}

pub(super) const OPEN_AI_LONG_CONTEXT_PROMPT_TOKENS: i64 = 272_000;
const OPEN_AI_LONG_CONTEXT_INPUT_MULTIPLIER: f64 = 2.0;
const OPEN_AI_LONG_CONTEXT_OUTPUT_MULTIPLIER: f64 = 1.5;

pub(super) fn has_open_ai_long_context(model: &str) -> bool {
    matches!(
        model,
        "gpt-5.5"
            | "gpt-5.6-sol"
            | "gpt-5.6-terra"
            | "gpt-5.6-luna"
            | "gpt-6-astra"
            | "gpt-6-sol"
            | "gpt-6-luna"
            | "gpt-6.1-sol"
            | "gpt-6.1-terra"
            | "gpt-6.2-sol"
            | "gpt-6.3-astra"
    )
}

const fn anthropic_rates(input: f64, output: f64) -> RateCard {
    RateCard {
        input_usd_per_mtok: input,
        output_usd_per_mtok: output,
        cache_read_usd_per_mtok: input * 0.1,
        cache_write_5m_usd_per_mtok: input * 1.25,
        cache_write_1h_usd_per_mtok: input * 2.0,
    }
}

const fn with_cache_read(card: RateCard, cache_read: f64) -> RateCard {
    RateCard {
        cache_read_usd_per_mtok: cache_read,
        ..card
    }
}

const fn open_ai_rates(input: f64, output: f64, cache_read: f64, cache_write: f64) -> RateCard {
    RateCard {
        input_usd_per_mtok: input,
        output_usd_per_mtok: output,
        cache_read_usd_per_mtok: cache_read,
        cache_write_5m_usd_per_mtok: cache_write,
        cache_write_1h_usd_per_mtok: cache_write,
    }
}
