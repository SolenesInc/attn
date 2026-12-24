use std::collections::BTreeMap;

use attn_rt::golang;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

const HASHED_SUBJECT_HEX_LEN: usize = 12;
const SHA256_BLOCK: usize = 64;
/// Of encoding/json.
const MAX_JSON_DEPTH: usize = 10_000;

/// What a text field ships as: itself, or a hash that joins the records about one subject. An actor is hashed unless it is
/// one of the names that attn gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Safe,
    Id,
    Actor,
}

/// By path, such as `usage.models.model`. The items of a list have the path of the list.
pub type Fields = [(&'static str, Field)];

const NAMED_ACTORS: [&str; 3] = ["user", "attn", "supervisor"];

fn is_identifier(key: &str) -> bool {
    !key.starts_with(|c: char| c.is_ascii_digit())
        && !key.is_empty()
        && key
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_'))
}

/// What is still to be written. A list of these takes the place of recursion, which a deep payload would run out of stack.
enum Step<'a> {
    Value { value: &'a RawValue, path: String },
    Text(String),
}

/// How many lists and objects lie in one another.
fn depth(json: &str) -> usize {
    let (mut open, mut deepest) = (0_usize, 0);
    let (mut in_text, mut escaped) = (false, false);
    for byte in json.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_text => escaped = true,
            b'"' => in_text = !in_text,
            b'[' | b'{' if !in_text => {
                open += 1;
                deepest = deepest.max(open);
            }
            b']' | b'}' if !in_text => open -= 1,
            _ => {}
        }
    }
    deepest
}

/// None for a payload that is empty, not JSON, or deeper than Go reads.
pub fn redact(payload: &str, fields: &Fields, secret: &[u8]) -> Option<String> {
    let payload = golang::tolerant_json(payload.as_bytes());
    let mut values = serde_json::Deserializer::from_str(&payload).into_iter::<&RawValue>();
    let value = values.next()?.ok()?;
    if depth(value.get()) > MAX_JSON_DEPTH {
        return None;
    }
    let mut redacted = String::with_capacity(payload.len());
    let path = String::new();
    let mut steps = vec![Step::Value { value, path }];
    while let Some(step) = steps.pop() {
        match step {
            Step::Text(text) => redacted.push_str(&text),
            Step::Value { value, path } => {
                let raw = value.get().trim();
                match raw.as_bytes()[0] {
                    b'"' => redacted.push_str(&redact_text(raw, &path, fields, secret).ok()?),
                    b'{' => steps.extend(object(raw, &path).ok()?.into_iter().rev()),
                    b'[' => steps.extend(list(raw, &path).ok()?.into_iter().rev()),
                    _ => redacted.push_str(raw),
                }
            }
        }
    }
    Some(redacted)
}

fn redact_text(
    raw: &str,
    path: &str,
    fields: &Fields,
    secret: &[u8],
) -> serde_json::Result<String> {
    let text: String = serde_json::from_str(raw)?;
    let class = fields.iter().find(|(at, _)| *at == path);
    let shipped = match class.map(|(_, class)| class) {
        Some(Field::Safe) => text,
        Some(Field::Actor) if NAMED_ACTORS.contains(&&text[..]) => text,
        Some(Field::Id | Field::Actor) => hash_subject(secret, &text),
        None => return Ok(format!("{{\"s\":{}}}", text.len())),
    };
    golang::json(&shipped)
}

fn object<'a>(raw: &'a str, path: &str) -> serde_json::Result<Vec<Step<'a>>> {
    let object: BTreeMap<String, &RawValue> = serde_json::from_str(raw)?;
    if !object.keys().all(|key| is_identifier(key)) {
        return Ok(vec![Step::Text(format!("{{\"n\":{}}}", object.len()))]);
    }
    let mut steps = vec![Step::Text("{".into())];
    for (at, (key, value)) in object.into_iter().enumerate() {
        let comma = if at == 0 { "" } else { "," };
        steps.push(Step::Text(format!("{comma}\"{key}\":")));
        let path = match path {
            "" => key,
            parent => format!("{parent}.{key}"),
        };
        steps.push(Step::Value { value, path });
    }
    steps.push(Step::Text("}".into()));
    Ok(steps)
}

/// Numbers keep their digits, so nothing is decoded that is not a text, a list or an object.
fn list<'a>(raw: &'a str, path: &str) -> serde_json::Result<Vec<Step<'a>>> {
    let items: Vec<&RawValue> = serde_json::from_str(raw)?;
    let mut steps = vec![Step::Text("[".into())];
    for (at, value) in items.into_iter().enumerate() {
        if at > 0 {
            steps.push(Step::Text(",".into()));
        }
        let path = path.to_string();
        steps.push(Step::Value { value, path });
    }
    steps.push(Step::Text("]".into()));
    Ok(steps)
}

/// Empty for an empty subject.
pub fn hash_subject(secret: &[u8], subject: &str) -> String {
    if subject.is_empty() {
        return String::new();
    }
    let mac = hmac_sha256(secret, subject.as_bytes());
    let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
    format!("h:{}", &hex[..HASHED_SUBJECT_HEX_LEN])
}

fn hmac_sha256(secret: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key = [0u8; SHA256_BLOCK];
    if secret.len() > SHA256_BLOCK {
        key[..32].copy_from_slice(&Sha256::digest(secret));
    } else {
        key[..secret.len()].copy_from_slice(secret);
    }
    let inner = Sha256::new()
        .chain_update(key.map(|b| b ^ 0x36))
        .chain_update(message)
        .finalize();
    let outer = Sha256::new()
        .chain_update(key.map(|b| b ^ 0x5c))
        .chain_update(inner)
        .finalize();
    outer.into()
}
