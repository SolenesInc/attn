use std::sync::LazyLock;

use attn_rt::golang;
use attn_rt::golang::text::to_lower;
use regex::Regex;
use serde_json::Value;

use crate::gojson::{Decoded, with_value};

/// Go's word boundary and white space are those of ASCII.
fn pattern(text: &str) -> Regex {
    let text = text.replace(r"\b", r"(?-u:\b)");
    let text = text.replace(r"[^\s", r"[^\t\n\f\r ");
    let text = text.replace(r"\s", r"[\t\n\f\r ]");
    Regex::new(&text).expect("the pattern is valid")
}

static BEARER_SECRET: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(bearer\s+)[A-Za-z0-9._~+/=-]+"));
static ASSIGNMENT_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)(\b(?:api[_-]?key|access[_-]?token|auth[_-]?token|token|password|passwd|secret|authorization|cookie|private[_-]?key)\b\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;}]+)"#,
    )
});
static KNOWN_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"\b(?:github_pat_[A-Za-z0-9_]{12,}|gh[opusr]_[A-Za-z0-9_]{20,}|sk-[A-Za-z0-9_-]{20,}|AKIA[0-9A-Z]{16})\b",
    )
});
static URL_CREDENTIAL: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(https?://[^\s:/@]+:)[^\s/@]+(@)"));
static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----")
});
static TOOL_FAILURE: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)(?:process|script|command) exited with (?:code )?[1-9][0-9]*|["']?exit_code["']?\s*[:=]\s*[1-9][0-9]*"#,
    )
});

pub(super) fn is_failure(text: &str) -> bool {
    TOOL_FAILURE.is_match(text)
}

pub fn redact_text(text: &str) -> String {
    let text = PRIVATE_KEY.replace_all(text, "[REDACTED PRIVATE KEY]");
    let text = BEARER_SECRET.replace_all(&text, "${1}[REDACTED]");
    let text = ASSIGNMENT_SECRET.replace_all(&text, "${1}[REDACTED]");
    let text = KNOWN_TOKEN.replace_all(&text, "[REDACTED]");
    let text = URL_CREDENTIAL.replace_all(&text, "${1}[REDACTED]${2}");
    text.into_owned()
}

/// JSON to read, without its secrets. Text that holds JSON is shown as that JSON.
pub fn render_json(raw: &str) -> String {
    if matches!(raw.trim(), "" | "null") {
        return String::new();
    }
    let shown = with_value(
        &golang::tolerant_json(raw.as_bytes()),
        |value| match redact_value(value, "") {
            Value::String(text) => Err(text),
            value => Ok(encode(&value)),
        },
    );
    match shown {
        None => raw.trim().into(),
        Some(Ok(shown)) => shown,
        Some(Err(text)) => {
            let nested = golang::tolerant_json(text.as_bytes());
            with_value(&nested, |nested| encode(&redact_value(nested, "")))
                .unwrap_or_else(|| redact_text(&text))
        }
    }
}

fn encode(value: &Value) -> String {
    golang::json(&Decoded(value)).unwrap_or_default()
}

fn redact_value(value: Value, key: &str) -> Value {
    if is_sensitive_key(key) {
        return "[REDACTED]".into();
    }
    match value {
        Value::Object(fields) => {
            let fields = fields.into_iter();
            let redacted = fields.map(|(key, value)| {
                let value = redact_value(value, &key);
                (key, value)
            });
            Value::Object(redacted.collect())
        }
        Value::Array(items) => {
            let items = items.into_iter().map(|item| redact_value(item, ""));
            Value::Array(items.collect())
        }
        Value::String(text) => redact_text(&text).into(),
        plain => plain,
    }
}

fn is_sensitive_key(key: &str) -> bool {
    let key = to_lower(&key.replace(['-', '_', ' '], ""));
    let named = ["apikey", "passwd", "authorization", "cookie", "privatekey"];
    let endings = ["token", "secret", "password"];
    named.contains(&&key[..]) || endings.iter().any(|ending| key.ends_with(ending))
}
