use std::io::ErrorKind;

use attn_markdown::json::Value;
use attn_rt::files::Fs;
use attn_rt::golang::filepath;
use attn_rt::golang::text::{PathError, equal_fold};
use attn_rt::golang::{json_indent, parse_rfc3339, quote, tolerant_json};
use serde::Serialize;
use serde::de::{MapAccess, Visitor};
use serde_json::value::RawValue;

use super::{Error, read_all};

pub const SOURCE_KIND_GIT: &str = "git";
pub const SOURCE_KIND_PATH: &str = "path";
pub const SOURCE_KIND_ARCHIVE: &str = "archive";

pub const PROVENANCE_NAME: &str = ".attn-source.json";

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Provenance {
    pub source: String,
    pub kind: String,
    pub installed_at: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub commit: String,
}

pub(super) fn write_provenance(fs: &Fs, dir: &str, provenance: &Provenance) -> Result<(), Error> {
    let body = json_indent(provenance)
        .map_err(|err| Error::new(format!("encode plugin provenance: {err}")))?;
    let path = filepath::join(&[dir, PROVENANCE_NAME]);
    fs.write(&path, format!("{body}\n"), 0o644).map_err(|err| {
        let err = PathError::new("open", &path, err);
        Error::new(format!("write plugin provenance: {err}"))
    })
}

pub(super) fn read_provenance(fs: &Fs, dir: &str) -> Result<Provenance, Error> {
    let path = filepath::join(&[dir, PROVENANCE_NAME]);
    let body = match read_all(fs, &path) {
        Ok(body) => body,
        Err(err) if err.err.kind() == ErrorKind::NotFound => return Ok(Provenance::default()),
        Err(err) => return Err(Error::new(format!("read plugin provenance: {err}"))),
    };
    decode(&body).map_err(|err| Error::new(format!("decode {PROVENANCE_NAME}: {err}")))
}

struct Fields(Vec<(String, Box<RawValue>)>);

impl<'de> serde::Deserialize<'de> for Fields {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Fields, D::Error> {
        struct InOrder;

        impl<'de> Visitor<'de> for InOrder {
            type Value = Fields;

            fn expecting(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                to.write_str("an object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Fields, A::Error> {
                let mut fields = Vec::new();
                while let Some(field) = map.next_entry()? {
                    fields.push(field);
                }
                Ok(Fields(fields))
            }
        }

        from.deserialize_map(InOrder)
    }
}

fn kind_of(json: &str) -> &'static str {
    match json.as_bytes().first() {
        Some(b'{') => "object",
        Some(b'[') => "array",
        Some(b'"') => "string",
        Some(b't' | b'f') => "bool",
        _ => "number",
    }
}

const JSON_SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

fn decode(body: &[u8]) -> Result<Provenance, String> {
    let text = tolerant_json(body);
    check_syntax(&text)?;
    let json = text.trim_matches(JSON_SPACE);
    let mut provenance = Provenance::default();
    if json == "null" {
        return Ok(provenance);
    }
    if !json.starts_with('{') {
        return Err(format!(
            "json: cannot unmarshal {} into Go value of type plugins.Provenance",
            kind_of(json)
        ));
    }
    let Fields(fields) = serde_json::from_str(json).map_err(|err| err.to_string())?;
    for (name, raw) in fields {
        let raw = raw.get();
        if raw == "null" {
            continue;
        }
        let mismatch = |go_name: &str, go_type: &str| {
            format!(
                "json: cannot unmarshal {} into Go struct field Provenance.{go_name} of type {go_type}",
                kind_of(raw)
            )
        };
        if equal_fold(&name, "installed_at") {
            if kind_of(raw) != "string" {
                return Err(mismatch("installed_at", "time.Time"));
            }
            check_time(raw.trim_matches('"'))?;
            continue;
        }
        let (field, go_name, go_type) = if equal_fold(&name, "source") {
            (&mut provenance.source, "source", "string")
        } else if equal_fold(&name, "kind") {
            (&mut provenance.kind, "kind", "plugins.SourceKind")
        } else if equal_fold(&name, "commit") {
            (&mut provenance.commit, "commit", "string")
        } else {
            continue;
        };
        *field = serde_json::from_str(raw).map_err(|_| mismatch(go_name, go_type))?;
    }
    Ok(provenance)
}

fn check_time(text: &str) -> Result<(), String> {
    match parse_rfc3339(text) {
        Some(_) => Ok(()),
        None => Err(format!(
            "parsing time {} as \"2006-01-02T15:04:05Z07:00\"",
            quote(text)
        )),
    }
}

fn check_syntax(text: &str) -> Result<(), String> {
    match Value::parse_first(text) {
        Ok((_, end)) => match text[end..].trim_start_matches(JSON_SPACE).chars().next() {
            Some(found) => Err(format!(
                "invalid character {} after top-level value",
                quote_char(found)
            )),
            None => Ok(()),
        },
        Err(err) => Err(in_gos_words(text, &err)),
    }
}

fn quote_char(c: char) -> String {
    match c {
        '\'' => r"'\''".into(),
        '"' => r#"'"'"#.into(),
        c => {
            let quoted = quote(&c.to_string());
            format!("'{}'", &quoted[1..quoted.len() - 1])
        }
    }
}

fn in_gos_words(text: &str, err: &str) -> String {
    let Some((what, at)) = err.rsplit_once(" at byte ") else {
        return err.to_owned();
    };
    let at = at.parse().unwrap_or(text.len());
    let words = [
        (
            "looking for the beginning of a value",
            "looking for beginning of value",
        ),
        (
            "looking for the beginning of an object key",
            "looking for beginning of object key string",
        ),
        ("after an object key", "after object key"),
        ("after an object value", "after object key:value pair"),
        ("after an array element", "after array element"),
        ("in a number", "in numeric literal"),
    ];
    let rest = text.get(at..).unwrap_or_default();
    let literal = ["null", "true", "false"]
        .into_iter()
        .find(|word| rest.as_bytes().first() == word.as_bytes().first());
    if let Some(word) = literal
        && what.ends_with(words[0].0)
    {
        let mismatch = word
            .chars()
            .zip(rest.chars())
            .find(|(want, got)| want != got);
        return match mismatch {
            Some((want, got)) => format!(
                "invalid character {} in literal {word} (expecting {})",
                quote_char(got),
                quote_char(want)
            ),
            None => "unexpected end of JSON input".into(),
        };
    }
    match words.iter().find(|(ours, _)| what.ends_with(ours)) {
        Some((_, gos)) => {
            let found = rest.chars().next().map_or_else(String::new, quote_char);
            format!("invalid character {found} {gos}")
        }
        None => what.to_owned(),
    }
}
