use std::sync::LazyLock;

use attn_rt::golang::{tolerant_json, tolerant_text};
use regex::Regex;
use serde::de::IgnoredAny;
use serde_json::{Map, Value};

use crate::gojson::with_value;
use crate::prompts::render_text;

pub const VERDICT_PARKED: &str = "parked";

pub const VERDICT_SCHEMA: &str = r#"{"type":"object","properties":{"verdict":{"type":"string","enum":["WAITING","DONE","PARKED"]}},"required":["verdict"],"additionalProperties":false}"#;

pub const MAX_TURNS: usize = 2;

const LOG_SNIPPET_MAX_CHARS: usize = 600;

static VERDICT_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)
        ^ [\t\n\f\r\ ]* (?: VERDICT [\t\n\f\r\ ]* [:=] [\t\n\f\r\ ]* )?
        (WAITING_INPUT|WAITING|DONE|IDLE|PARKED)
        (?: [\t\n\f\r\ ]* (?: [-:] [\t\n\f\r\ ]+ .* | \([^)]*\) | [.!?] ) )?
        [\t\n\f\r\ ]* $",
    )
    .expect("the pattern is valid")
});

pub fn compose_yield_input(last_message: &str, running_background_tasks: &[String]) -> String {
    let running = running_background_tasks.join("; ");
    format!("{last_message}\n\n[harness facts] Still running when the turn ended: {running}.")
}

pub fn build_prompt(text: &str) -> String {
    render_text("turn-classifier", "classify", &[("message", text)])
}

fn verdict_in_token(value: &str) -> Option<&'static str> {
    let named = VERDICT_LINE.captures(value.trim())?;
    match &named[1].to_uppercase()[..] {
        "WAITING" | "WAITING_INPUT" => Some("waiting_input"),
        "DONE" | "IDLE" => Some("idle"),
        "PARKED" => Some(VERDICT_PARKED),
        _ => None,
    }
}

fn verdict_in_value(value: &Value) -> Option<&'static str> {
    match value {
        Value::String(token) => verdict_in_token(token),
        Value::Object(fields) => verdict_in_object(fields),
        _ => None,
    }
}

fn verdict_in_object(fields: &Map<String, Value>) -> Option<&'static str> {
    let names = ["verdict", "state", "status", "classification"];
    let mut named = names.iter().filter_map(|name| fields.get(*name));
    named.find_map(verdict_in_value).or_else(|| {
        let needs_input = fields.get("needs_input")?.as_bool()?;
        Some(if needs_input { "waiting_input" } else { "idle" })
    })
}

/// The verdict of an answer that is JSON, or of the last object in it that holds one.
fn verdict_in_json(response: &str) -> Option<&'static str> {
    let response = tolerant_json(response.trim().as_bytes());
    if let Some(found) = with_value(&response, |value| verdict_in_value(&value)) {
        return found;
    }
    let mut found = None;
    let mut rest = &response[..];
    while let Some(start) = rest.find('{') {
        rest = &rest[start..];
        let mut objects = serde_json::Deserializer::from_str(rest).into_iter::<IgnoredAny>();
        let object = matches!(objects.next(), Some(Ok(_)));
        let object = object.then(|| &rest[..objects.byte_offset()]);
        let read = object.and_then(|text| with_value(text, |value| verdict_in_value(&value)));
        found = read.flatten().or(found);
        let past = object.filter(|_| read.is_some()).map_or(1, str::len);
        rest = &rest[past..];
    }
    found
}

/// The verdict of the structured output that a harness took from the model.
pub fn parse_verdict(structured_output: &str) -> Option<&'static str> {
    verdict_in_json(structured_output)
}

pub fn parse_verdict_text(text: &str) -> Option<&'static str> {
    verdict_in_json(text).or_else(|| text.trim().split('\n').find_map(verdict_in_token))
}

pub fn truncate_for_log(value: &str) -> String {
    if value.len() <= LOG_SNIPPET_MAX_CHARS {
        return value.into();
    }
    let kept = tolerant_text(&value.as_bytes()[..LOG_SNIPPET_MAX_CHARS]);
    format!("{kept}...(truncated)")
}
