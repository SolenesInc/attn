use std::fs::File;

use super::Format;
use super::lines::previous_complete_line;
use crate::gojson::{self, from_json};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TokenUsage {
    pub key: String,
    pub is_final: bool,
    pub model: String,
    pub purpose: String,
    pub fast_mode: bool,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_write_5m_tokens: i64,
    pub cache_write_1h_tokens: i64,
    pub cache_write_unclassified_tokens: i64,
    pub cache_read_tokens: i64,
    pub reported_cost_usd: f64,
}

impl TokenUsage {
    pub fn has_tokens(&self) -> bool {
        let tokens = [
            self.input_tokens,
            self.output_tokens,
            self.cache_write_5m_tokens,
            self.cache_write_1h_tokens,
            self.cache_write_unclassified_tokens,
            self.cache_read_tokens,
        ];
        tokens.iter().any(|tokens| *tokens > 0)
    }

    /// False, with nothing added, for tokens that cannot be: fewer than none, or more than fit.
    fn add_claude(&mut self, src: &ClaudeUsageFields) -> bool {
        let written = &src.cache_creation;
        let (written_5m, written_1h) = (
            written.ephemeral_5m_input_tokens,
            written.ephemeral_1h_input_tokens,
        );
        let tokens = [
            src.input_tokens,
            src.output_tokens,
            src.cache_creation_input_tokens,
            src.cache_read_input_tokens,
            written_5m,
            written_1h,
        ];
        let Some(classified) = written_5m.checked_add(written_1h) else {
            return false;
        };
        if tokens.iter().any(|tokens| *tokens < 0) {
            return false;
        }
        let unclassified = (src.cache_creation_input_tokens - classified).max(0);
        let sums = || {
            Some([
                self.input_tokens.checked_add(src.input_tokens)?,
                self.output_tokens.checked_add(src.output_tokens)?,
                self.cache_write_5m_tokens.checked_add(written_5m)?,
                self.cache_write_1h_tokens.checked_add(written_1h)?,
                self.cache_write_unclassified_tokens
                    .checked_add(unclassified)?,
                self.cache_read_tokens
                    .checked_add(src.cache_read_input_tokens)?,
            ])
        };
        let Some(sums) = sums() else {
            return false;
        };
        [
            self.input_tokens,
            self.output_tokens,
            self.cache_write_5m_tokens,
            self.cache_write_1h_tokens,
            self.cache_write_unclassified_tokens,
            self.cache_read_tokens,
        ] = sums;
        true
    }
}

from_json! {
    struct ClaudeUsageFields {
        input_tokens: i64,
        output_tokens: i64,
        cache_creation_input_tokens: i64,
        cache_read_input_tokens: i64,
        cache_creation: CacheCreation,
        iterations: Vec<ClaudeUsageFields>,
        speed: String,
    }

    struct CacheCreation {
        ephemeral_5m_input_tokens: i64,
        ephemeral_1h_input_tokens: i64,
    }

    struct ClaudeEntry {
        #[serde(rename = "type")]
        kind: String,
        message: ClaudeMessage,
    }

    struct ClaudeMessage {
        id: String,
        model: String,
        usage: Option<ClaudeUsageFields>,
    }

    struct CodexEnvelope {
        #[serde(rename = "type")]
        kind: String,
        |
        payload,
    }

    struct TurnContext {
        model: String,
    }

    struct PayloadKind {
        #[serde(rename = "type")]
        kind: String,
    }

    struct CodexRecord {
        #[serde(rename = "type")]
        kind: String,
        payload: PayloadKind,
    }

    struct CodexUsageEvent {
        #[serde(rename = "type")]
        kind: String,
        thread_settings: Option<ThreadSettings>,
        info: Option<TokenInfo>,
    }

    struct ThreadSettings {
        service_tier: String,
    }

    struct TokenInfo {
        last_token_usage: LastTokenUsage,
    }

    struct LastTokenUsage {
        input_tokens: i64,
        cached_input_tokens: i64,
        cache_write_input_tokens: i64,
        output_tokens: i64,
    }
}

#[derive(Debug, Default)]
pub struct UsageExtractor {
    format: Format,
    codex_model: String,
    codex_fast_mode: bool,
    codex_turn_fast_mode: bool,
    codex_usage_started: bool,
    last: Option<TokenUsage>,
}

impl UsageExtractor {
    pub fn new(format: Format) -> UsageExtractor {
        UsageExtractor {
            format,
            ..UsageExtractor::default()
        }
    }

    /// Nothing for a line that repeats the usage of the line before it.
    pub fn observe(&mut self, line: &[u8], source_key: &str) -> Option<TokenUsage> {
        let usage = match self.format {
            Format::Claude => extract_claude_usage(line),
            Format::Codex => self.extract_codex_usage(line, source_key),
            Format::None => None,
        }?;
        if self.last.as_ref() == Some(&usage) {
            return None;
        }
        self.last = Some(usage.clone());
        Some(usage)
    }

    /// Catches up on the model and the service tier that the lines before this offset set.
    pub(super) fn seed_codex_usage_before(
        &mut self,
        file: &File,
        mut before: u64,
    ) -> std::io::Result<()> {
        if self.format != Format::Codex {
            return Ok(());
        }
        let mut records = Vec::new();
        let mut found_context = false;
        while before > 0 {
            let Some((line, start)) = previous_complete_line(file, before)? else {
                break;
            };
            let kind = codex_usage_record_kind(&line);
            if found_context && kind == Some(CodexUsageRecord::Settings) {
                records.push(line);
                break;
            }
            if !found_context && kind.is_some() {
                records.push(line);
            }
            found_context |= kind == Some(CodexUsageRecord::TurnContext);
            before = start;
        }
        for line in records.iter().rev() {
            self.extract_codex_usage(line, "bootstrap");
        }
        Ok(())
    }

    fn extract_codex_usage(&mut self, line: &[u8], source_key: &str) -> Option<TokenUsage> {
        let envelope: CodexEnvelope = gojson::read(line)?;
        if envelope.kind == "turn_context" {
            let context: TurnContext = envelope.payload.read()?;
            self.codex_model = context.model.trim().into();
            self.codex_turn_fast_mode = self.codex_fast_mode;
            self.codex_usage_started = false;
            return None;
        }
        let source_key = source_key.trim();
        if envelope.kind != "event_msg" || source_key.is_empty() {
            return None;
        }
        let event: CodexUsageEvent = envelope.payload.read()?;
        match (event.kind.as_str(), event.thread_settings, event.info) {
            ("thread_settings_applied", Some(settings), _) => {
                let tier = settings.service_tier;
                self.codex_fast_mode = tier == "priority" || tier == "fast";
                if !self.codex_usage_started {
                    self.codex_turn_fast_mode = self.codex_fast_mode;
                }
                None
            }
            ("token_count", _, Some(info)) => {
                let last = info.last_token_usage;
                let (read, written) = (last.cached_input_tokens, last.cache_write_input_tokens);
                let tokens = [last.input_tokens, read, written, last.output_tokens];
                let cached = read.checked_add(written)?;
                if tokens.iter().any(|tokens| *tokens < 0) || cached > last.input_tokens {
                    return None;
                }
                self.codex_usage_started = true;
                Some(TokenUsage {
                    key: format!("codex:{source_key}"),
                    is_final: true,
                    model: self.codex_model.clone(),
                    fast_mode: self.codex_turn_fast_mode,
                    input_tokens: last.input_tokens - cached,
                    output_tokens: last.output_tokens,
                    cache_read_tokens: read,
                    cache_write_5m_tokens: written,
                    ..TokenUsage::default()
                })
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum CodexUsageRecord {
    TurnContext,
    Settings,
    TokenCount,
}

fn codex_usage_record_kind(line: &[u8]) -> Option<CodexUsageRecord> {
    let entry: CodexRecord = gojson::read(line)?;
    match (entry.kind.as_str(), entry.payload.kind.as_str()) {
        ("turn_context", _) => Some(CodexUsageRecord::TurnContext),
        ("event_msg", "thread_settings_applied") => Some(CodexUsageRecord::Settings),
        ("event_msg", "token_count") => Some(CodexUsageRecord::TokenCount),
        _ => None,
    }
}

fn extract_claude_usage(line: &[u8]) -> Option<TokenUsage> {
    let entry: ClaudeEntry = gojson::read(line)?;
    let id = entry.message.id.trim();
    let spent = entry.message.usage?;
    if entry.kind != "assistant" || id.is_empty() {
        return None;
    }
    let mut usage = TokenUsage {
        key: format!("claude:{id}"),
        model: entry.message.model.trim().into(),
        fast_mode: spent.speed == "fast",
        ..TokenUsage::default()
    };
    let parts = match &spent.iterations[..] {
        [] => std::slice::from_ref(&spent),
        iterations => iterations,
    };
    parts
        .iter()
        .all(|part| usage.add_claude(part))
        .then_some(usage)
}
