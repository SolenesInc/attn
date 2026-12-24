use crate::claudesdk::opt::{Null, Raw, Record, marshal, parse, raw};
use crate::claudesdk::{decode_utf8, json_stringify};

#[derive(Debug, Clone, Default)]
pub(super) struct Fields(pub(super) Vec<(String, Raw)>);

impl Fields {
    /// The value JSON.parse keeps for a key: of two equal keys, the later one.
    pub(super) fn last(&self, key: &str) -> Option<&Raw> {
        self.0.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub(super) fn set(&mut self, key: &str, value: Raw) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, old)) => *old = value,
            None => self.0.push((key.to_string(), value)),
        }
    }

    pub(super) fn text(&self) -> String {
        let members: Vec<String> = self
            .0
            .iter()
            .map(|(k, v)| format!("{}:{}", quote(k), v.get()))
            .collect();
        format!("{{{}}}", members.join(","))
    }

    pub(super) fn str(&self, key: &str) -> Option<String> {
        parse::<Option<String>>(self.last(key)?.get())
            .ok()
            .flatten()
    }

    pub(super) fn finite(&self, key: &str) -> Option<f64> {
        serde_json::from_str::<Option<f64>>(self.last(key)?.get())
            .ok()
            .flatten()
    }

    /// 0 for a field that holds no finite number.
    pub(super) fn number(&self, key: &str) -> f64 {
        self.finite(key).unwrap_or_default()
    }
}

pub(super) fn read_fields(text: &str) -> Option<Fields> {
    parse::<Option<Record<Raw>>>(text)
        .ok()
        .map(|record| Fields(record.unwrap_or_default().0))
}

pub(super) fn quote(s: &str) -> String {
    json_stringify(&marshal(s))
}

pub(super) fn literal(text: &str) -> Raw {
    raw(text).unwrap_or_else(crate::claudesdk::opt::null_raw)
}

/// One line of a transcript. A line that is no JSON object has no kind.
#[derive(Debug, Clone, Default)]
pub(super) struct Entry {
    pub(super) text: String,
    pub(super) fields: Fields,
    pub(super) object: bool,
    pub(super) kind: String,
}

pub(super) fn read_entry(text: String) -> Entry {
    let fields = read_fields(text.trim_start_matches('\0'));
    let object = fields.is_some();
    let fields = fields.unwrap_or_default();
    let kind = fields.str("type").unwrap_or_default();
    Entry {
        text,
        fields,
        object,
        kind,
    }
}

pub(super) fn read_line(line: &[u8]) -> Entry {
    read_entry(decode_utf8(line))
}

impl Entry {
    pub(super) fn str(&self, key: &str) -> Option<String> {
        self.fields.str(key)
    }

    /// Whether a field holds what JavaScript takes for true.
    pub(super) fn is(&self, key: &str) -> bool {
        truthy(self.fields.last(key))
    }

    pub(super) fn parent(&self) -> Null<String> {
        if self
            .fields
            .last("parentUuid")
            .is_some_and(|v| v.get() == "null")
        {
            return Null::Null;
        }
        self.str("parentUuid").map_or(Null::Absent, Null::Some)
    }

    /// Whether the line starts a conversation. One after a compaction goes on with the one before it.
    pub(super) fn root(&self) -> bool {
        self.kind != "progress"
            && self.text.contains("\"parentUuid\":null")
            && self.parent().is_null()
            && self.str("subtype").as_deref() != Some("compact_boundary")
            && !self.is("isSidechain")
    }

    /// The line as JSON.stringify writes it, field by field.
    pub(super) fn canonical(&self) -> Fields {
        read_fields(&json_stringify(self.text.trim_start_matches('\0'))).unwrap_or_default()
    }

    pub(super) fn state(&self) -> Option<StateLine> {
        let named = self.str("sessionId").is_some();
        let is_array = |key: &str| {
            self.fields
                .last(key)
                .is_some_and(|v| v.get().starts_with('['))
        };
        let holds = match self.kind.as_str() {
            "tools-used" => named && is_array("tools"),
            "content-replacement" => named && is_array("replacements"),
            "atis-latch" => {
                named
                    && self
                        .str("atis")
                        .is_some_and(|atis| atis.chars().all(|c| c > ' ' && c <= '~'))
            }
            "api-request-route" => true,
            _ => false,
        };
        holds.then(|| StateLine {
            fields: self.canonical(),
            seen: 0,
            after_cut: false,
        })
    }
}

/// A line whose state a resumed session looks up by its own session id.
#[derive(Debug, Clone)]
pub(super) struct StateLine {
    pub(super) fields: Fields,
    pub(super) seen: usize,
    pub(super) after_cut: bool,
}

impl StateLine {
    /// The state, whatever session wrote it.
    pub(super) fn holds(&self) -> String {
        let mut fields = self.fields.clone();
        fields.0.retain(|(k, _)| k != "sessionId");
        fields.text()
    }

    pub(super) fn session(&self) -> &str {
        self.fields.last("sessionId").map_or("", |v| v.get())
    }

    pub(super) fn of(&self, session: &str) -> String {
        let mut fields = self.fields.clone();
        fields.set("sessionId", literal(session));
        fields.text()
    }
}

/// JavaScript's reading of a value as a condition; a missing one is false.
pub(super) fn truthy(value: Option<&Raw>) -> bool {
    value.is_some_and(|v| {
        !matches!(
            json_stringify(v.get()).as_str(),
            "" | "null" | "false" | "0" | "\"\""
        )
    })
}
