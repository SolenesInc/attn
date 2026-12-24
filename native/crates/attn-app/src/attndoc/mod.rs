pub(crate) mod editor;
pub(crate) mod leaving;
pub(crate) mod ot;
pub(crate) mod session;

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use serde_json::{Map, Value};

pub(crate) const SCHEMA_VERSION: i64 = 1;

pub(crate) fn is_enabled(facts: &attn_client::Facts) -> bool {
    facts
        .settings
        .get("attn_docs_enabled")
        .is_some_and(|v| v == "true")
}

pub(crate) fn is_attndoc_path(path: &str) -> bool {
    path.rsplit_once('.')
        .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("attndoc"))
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Doc {
    pub(crate) v: i64,
    pub(crate) page: Option<Page>,
    pub(crate) blocks: Vec<Block>,
    pub(crate) extra: BTreeMap<String, Value>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Default)]
pub(crate) struct Page {
    pub(crate) width: Option<String>,
    pub(crate) extra: BTreeMap<String, Value>,
}

impl Page {
    fn is_empty(&self) -> bool {
        self.width.is_none() && self.extra.is_empty()
    }
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Block {
    pub(crate) id: String,
    pub(crate) t: String,
    pub(crate) attrs: BTreeMap<String, Value>,
    pub(crate) c: Vec<Run>,
    pub(crate) kids: Vec<Block>,
    pub(crate) extra: BTreeMap<String, Value>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
    pub(crate) text: String,
    pub(crate) marks: Vec<Mark>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub(crate) tag: String,
    pub(crate) args: Vec<Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FallbackReason {
    ConflictMarkers,
    InvalidJson,
    UnsupportedVersion,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IdRepair {
    pub(crate) old_id: String,
    pub(crate) new_id: String,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ParseOutcome {
    Parsed {
        doc: Doc,
        repaired_ids: Vec<IdRepair>,
    },
    RawFallback {
        reason: FallbackReason,
        detail: String,
    },
}

impl ParseOutcome {
    pub(crate) fn notice(&self) -> Option<String> {
        match self {
            ParseOutcome::Parsed { repaired_ids, .. } if !repaired_ids.is_empty() => Some(format!(
                "Repaired {} duplicate or missing block ID(s) in memory without dropping blocks.",
                repaired_ids.len()
            )),
            ParseOutcome::Parsed { .. } => None,
            ParseOutcome::RawFallback {
                reason: FallbackReason::ConflictMarkers,
                ..
            } => Some(
                "This .attndoc file contains git conflict markers. Showing editable raw text so you can repair it."
                    .to_owned(),
            ),
            ParseOutcome::RawFallback {
                reason: FallbackReason::InvalidJson,
                ..
            } => Some(
                "This .attndoc file has invalid JSON. Showing editable raw text so you can repair it."
                    .to_owned(),
            ),
            ParseOutcome::RawFallback {
                reason: FallbackReason::UnsupportedVersion,
                detail,
            } => Some(format!(
                "This .attndoc file uses an unsupported format ({detail}). Showing editable raw text."
            )),
        }
    }
}

pub(crate) fn parse_tolerant(raw: &str) -> ParseOutcome {
    if has_conflict_markers(raw) {
        return ParseOutcome::RawFallback {
            reason: FallbackReason::ConflictMarkers,
            detail: "file contains git merge conflict markers".to_owned(),
        };
    }
    let parsed: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(err) => {
            return ParseOutcome::RawFallback {
                reason: FallbackReason::InvalidJson,
                detail: err.to_string(),
            };
        }
    };
    let Some(obj) = parsed.as_object() else {
        return ParseOutcome::RawFallback {
            reason: FallbackReason::InvalidJson,
            detail: "expected a JSON object".to_owned(),
        };
    };

    let Some(v_val) = obj.get("v") else {
        return ParseOutcome::RawFallback {
            reason: FallbackReason::UnsupportedVersion,
            detail: "missing schema version field \"v\"".to_owned(),
        };
    };
    let Some(v) = v_val.as_i64() else {
        return ParseOutcome::RawFallback {
            reason: FallbackReason::InvalidJson,
            detail: "schema version \"v\" must be an integer".to_owned(),
        };
    };
    if v != SCHEMA_VERSION {
        return ParseOutcome::RawFallback {
            reason: FallbackReason::UnsupportedVersion,
            detail: format!("unsupported schema version {v} (want {SCHEMA_VERSION})"),
        };
    }

    let Some(raw_blocks) = obj.get("blocks").and_then(Value::as_array) else {
        return ParseOutcome::RawFallback {
            reason: FallbackReason::InvalidJson,
            detail: "missing \"blocks\" array".to_owned(),
        };
    };

    let page = match obj.get("page") {
        None | Some(Value::Null) => None,
        Some(val) => match decode_page(val) {
            Ok(p) if !p.is_empty() => Some(p),
            Ok(_) => None,
            Err(detail) => {
                return ParseOutcome::RawFallback {
                    reason: FallbackReason::InvalidJson,
                    detail,
                };
            }
        },
    };

    let mut extra = BTreeMap::new();
    for (k, val) in obj {
        if k == "v" || k == "page" || k == "blocks" {
            continue;
        }
        extra.insert(k.clone(), val.clone());
    }

    let mut blocks = Vec::with_capacity(raw_blocks.len());
    for (i, rb) in raw_blocks.iter().enumerate() {
        match decode_block(rb) {
            Ok(blk) => blocks.push(blk),
            Err(detail) => {
                return ParseOutcome::RawFallback {
                    reason: FallbackReason::InvalidJson,
                    detail: format!("block {i}: {detail}"),
                };
            }
        }
    }

    let mut seen = HashSet::new();
    let mut repaired_ids = Vec::new();
    repair_block_ids(&mut blocks, &mut seen, &mut repaired_ids);

    ParseOutcome::Parsed {
        doc: Doc {
            v,
            page,
            blocks,
            extra,
        },
        repaired_ids,
    }
}

#[cfg(test)]
pub(crate) fn parse_strict(raw: &str) -> Result<Doc, String> {
    match parse_tolerant(raw) {
        ParseOutcome::RawFallback { reason, detail } => Err(format!("{reason:?}: {detail}")),
        ParseOutcome::Parsed { doc, repaired_ids } => {
            if let Some(first) = repaired_ids.first() {
                if first.old_id.is_empty() {
                    return Err("block has empty id".to_owned());
                }
                return Err(format!("duplicate block id {:?}", first.old_id));
            }
            Ok(doc)
        }
    }
}

fn has_conflict_markers(raw: &str) -> bool {
    let mut has_open = false;
    let mut has_sep = false;
    let mut has_close = false;
    for line in raw.split('\n') {
        let trimmed = line.strip_suffix('\r').unwrap_or(line);
        if trimmed == "<<<<<<<" || trimmed.starts_with("<<<<<<< ") {
            has_open = true;
        } else if trimmed == "=======" {
            has_sep = true;
        } else if trimmed == ">>>>>>>" || trimmed.starts_with(">>>>>>> ") {
            has_close = true;
        }
    }
    has_open && (has_sep || has_close)
}

fn decode_page(val: &Value) -> Result<Page, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "invalid \"page\" object".to_owned())?;
    let mut page = Page::default();
    for (k, v) in obj {
        if k == "width" && !v.is_null() {
            let width = v
                .as_str()
                .ok_or_else(|| "page.width must be a string".to_owned())?;
            page.width = Some(width.to_owned());
        } else {
            page.extra.insert(k.clone(), v.clone());
        }
    }
    Ok(page)
}

pub(super) fn decode_block(val: &Value) -> Result<Block, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "block must be a JSON object".to_owned())?;

    let id = match obj.get("id") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(_) => return Err("block id must be a string".to_owned()),
    };

    let t = obj
        .get("t")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "block type \"t\" must be a non-empty string".to_owned())?
        .to_owned();

    let mut attrs = BTreeMap::new();
    match obj.get("attrs") {
        None | Some(Value::Null) => {}
        Some(Value::Object(map)) => {
            for (k, v) in map {
                attrs.insert(k.clone(), v.clone());
            }
        }
        Some(_) => return Err("block attrs must be a JSON object".to_owned()),
    }

    let c = match obj.get("c") {
        None | Some(Value::Null) => Vec::new(),
        Some(v) => decode_runs(v)?,
    };

    let mut kids = Vec::new();
    match obj.get("kids") {
        None | Some(Value::Null) => {}
        Some(Value::Array(arr)) => {
            kids.reserve(arr.len());
            for (i, item) in arr.iter().enumerate() {
                kids.push(decode_block(item).map_err(|e| format!("kids[{i}]: {e}"))?);
            }
        }
        Some(_) => return Err("block kids must be a JSON array".to_owned()),
    }

    let mut extra = BTreeMap::new();
    for (k, v) in obj {
        if matches!(k.as_str(), "id" | "t" | "attrs" | "c" | "kids") {
            continue;
        }
        extra.insert(k.clone(), v.clone());
    }

    Ok(Block {
        id,
        t,
        attrs,
        c,
        kids,
        extra,
    })
}

fn decode_runs(val: &Value) -> Result<Vec<Run>, String> {
    let arr = val
        .as_array()
        .ok_or_else(|| "c must be a JSON array".to_owned())?;
    let mut runs = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        match item {
            Value::String(text) => runs.push(Run {
                text: text.clone(),
                marks: Vec::new(),
            }),
            Value::Array(pair) if pair.len() == 2 => {
                let text = pair[0]
                    .as_str()
                    .ok_or_else(|| format!("run {i} text must be a string"))?
                    .to_owned();
                let marks = decode_marks(&pair[1]).map_err(|e| format!("run {i} marks: {e}"))?;
                runs.push(Run { text, marks });
            }
            _ => return Err(format!("run {i} must be string or [text, marks]")),
        }
    }
    Ok(runs)
}

pub(super) fn decode_mark(val: &Value) -> Result<Mark, String> {
    let elems = val
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| "mark must be a non-empty array".to_owned())?;
    let tag = elems[0]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "mark tag must be a non-empty string".to_owned())?
        .to_owned();
    Ok(Mark {
        tag,
        args: elems[1..].to_vec(),
    })
}

fn decode_marks(val: &Value) -> Result<Vec<Mark>, String> {
    let arr = val
        .as_array()
        .ok_or_else(|| "marks must be an array".to_owned())?;
    let mut marks = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let mark = decode_mark(item).map_err(|e| format!("mark {i}: {e}"))?;
        marks.push(mark);
    }
    Ok(marks)
}

fn repair_block_ids(blocks: &mut [Block], seen: &mut HashSet<String>, repairs: &mut Vec<IdRepair>) {
    for blk in blocks {
        if blk.id.is_empty() || seen.contains(&blk.id) {
            let next = if blk.id.is_empty() {
                (1usize..)
                    .map(|n| format!("b_missing_{n}"))
                    .find(|cand| !seen.contains(cand))
                    .unwrap()
            } else {
                (2usize..)
                    .map(|n| format!("{}_dup{n}", blk.id))
                    .find(|cand| !seen.contains(cand))
                    .unwrap()
            };
            repairs.push(IdRepair {
                old_id: blk.id.clone(),
                new_id: next.clone(),
            });
            blk.id = next;
        }
        seen.insert(blk.id.clone());
        if !blk.kids.is_empty() {
            repair_block_ids(&mut blk.kids, seen, repairs);
        }
    }
}

impl Block {
    pub(crate) fn new(id: impl Into<String>, t: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            t: t.into(),
            attrs: BTreeMap::new(),
            c: Vec::new(),
            kids: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    pub(crate) fn with_text(
        id: impl Into<String>,
        t: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        let s = text.into();
        let c = if s.is_empty() {
            Vec::new()
        } else {
            vec![Run {
                text: s,
                marks: Vec::new(),
            }]
        };
        Self {
            id: id.into(),
            t: t.into(),
            attrs: BTreeMap::new(),
            c,
            kids: Vec::new(),
            extra: BTreeMap::new(),
        }
    }

    pub(crate) fn plain_text(&self) -> String {
        let mut out = String::new();
        for run in &self.c {
            out.push_str(&run.text);
        }
        out
    }
}

impl Doc {
    pub(crate) fn block(&self, id: &str) -> Option<&Block> {
        find_block_ref(&self.blocks, id)
    }

    pub(crate) fn block_location(&self, id: &str) -> Option<(String, usize)> {
        find_block_loc(&self.blocks, "", id)
    }

    pub(crate) fn all_ids(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        collect_ids(&self.blocks, &mut ids);
        ids
    }

    pub(crate) fn next_id(&self, prefix: &str) -> String {
        let ids = self.all_ids();
        let mut n = ids.len() + 1;
        loop {
            let candidate = format!("{prefix}_{n:02}");
            if !ids.contains(&candidate) {
                return candidate;
            }
            n += 1;
        }
    }

    pub(crate) fn word_count(&self) -> usize {
        count_words(&self.blocks)
    }

    pub(crate) fn has_sync_conflict(&self) -> bool {
        blocks_have_sync_conflict(&self.blocks)
    }

    pub(crate) fn title(&self) -> Option<String> {
        for blk in &self.blocks {
            if matches!(blk.t.as_str(), "h1" | "h2" | "h3") {
                let s = blk.plain_text();
                let trimmed = s.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_owned());
                }
            }
        }
        None
    }
}

fn find_block_ref<'a>(blocks: &'a [Block], id: &str) -> Option<&'a Block> {
    for blk in blocks {
        if blk.id == id {
            return Some(blk);
        }
        if let Some(found) = find_block_ref(&blk.kids, id) {
            return Some(found);
        }
    }
    None
}

fn find_block_loc(blocks: &[Block], parent: &str, id: &str) -> Option<(String, usize)> {
    for (idx, blk) in blocks.iter().enumerate() {
        if blk.id == id {
            return Some((parent.to_owned(), idx));
        }
        if let Some(found) = find_block_loc(&blk.kids, &blk.id, id) {
            return Some(found);
        }
    }
    None
}

fn collect_ids(blocks: &[Block], out: &mut HashSet<String>) {
    for blk in blocks {
        out.insert(blk.id.clone());
        collect_ids(&blk.kids, out);
    }
}

fn count_words(blocks: &[Block]) -> usize {
    let mut total = 0usize;
    for blk in blocks {
        for run in &blk.c {
            total += run.text.split_whitespace().count();
        }
        total += count_words(&blk.kids);
    }
    total
}

fn blocks_have_sync_conflict(blocks: &[Block]) -> bool {
    for blk in blocks {
        if blk
            .attrs
            .get("sync_conflict")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return true;
        }
        if blocks_have_sync_conflict(&blk.kids) {
            return true;
        }
    }
    false
}

pub(crate) fn marshal_canonical(doc: &Doc) -> String {
    let mut out = String::new();
    let _ = write!(&mut out, "{{\"v\":{}", doc.v);
    if let Some(page) = doc.page.as_ref().filter(|p| !p.is_empty()) {
        out.push_str(",\"page\":");
        let mut fields = page.extra.clone();
        if let Some(width) = &page.width {
            fields.insert("width".to_owned(), Value::String(width.clone()));
        }
        write_canonical_btree(&mut out, &fields);
    }
    for (k, v) in &doc.extra {
        out.push(',');
        write_json_str(&mut out, k);
        out.push(':');
        write_canonical_value(&mut out, v);
    }
    if doc.blocks.is_empty() {
        out.push_str(",\"blocks\":[]}\n");
        return out;
    }
    out.push_str(",\"blocks\":[\n");
    for (i, blk) in doc.blocks.iter().enumerate() {
        write_canonical_block(&mut out, blk, 1);
        if i + 1 < doc.blocks.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("]}\n");
    out
}

fn write_canonical_block(out: &mut String, blk: &Block, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
    out.push_str("{\"id\":");
    write_json_str(out, &blk.id);
    out.push_str(",\"t\":");
    write_json_str(out, &blk.t);
    if !blk.attrs.is_empty() {
        out.push_str(",\"attrs\":");
        write_canonical_btree(out, &blk.attrs);
    }
    if !blk.c.is_empty() {
        out.push_str(",\"c\":[");
        for (i, r) in blk.c.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            write_canonical_run(out, r);
        }
        out.push(']');
    }
    for (k, v) in &blk.extra {
        out.push(',');
        write_json_str(out, k);
        out.push(':');
        write_canonical_value(out, v);
    }
    if !blk.kids.is_empty() {
        out.push_str(",\"kids\":[\n");
        for (i, kid) in blk.kids.iter().enumerate() {
            write_canonical_block(out, kid, depth + 1);
            if i + 1 < blk.kids.len() {
                out.push(',');
            }
            out.push('\n');
        }
        for _ in 0..depth {
            out.push_str("  ");
        }
        out.push_str("]}");
    } else {
        out.push('}');
    }
}

fn write_canonical_run(out: &mut String, run: &Run) {
    if run.marks.is_empty() {
        write_json_str(out, &run.text);
        return;
    }
    out.push('[');
    write_json_str(out, &run.text);
    out.push_str(",[");
    for (i, m) in run.marks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('[');
        write_json_str(out, &m.tag);
        for arg in &m.args {
            out.push(',');
            write_canonical_value(out, arg);
        }
        out.push(']');
    }
    out.push_str("]]");
}

fn write_canonical_btree(out: &mut String, map: &BTreeMap<String, Value>) {
    out.push('{');
    for (i, (k, v)) in map.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_json_str(out, k);
        out.push(':');
        write_canonical_value(out, v);
    }
    out.push('}');
}

fn write_canonical_map(out: &mut String, map: &Map<String, Value>) {
    let sorted: BTreeMap<&String, &Value> = map.iter().collect();
    out.push('{');
    for (i, (k, v)) in sorted.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_json_str(out, k);
        out.push(':');
        write_canonical_value(out, v);
    }
    out.push('}');
}

fn write_canonical_value(out: &mut String, val: &Value) {
    match val {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_json_str(out, s),
        Value::Array(arr) => {
            out.push('[');
            for (i, elem) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical_value(out, elem);
            }
            out.push(']');
        }
        Value::Object(map) => write_canonical_map(out, map),
    }
}

fn write_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
pub(crate) fn utf8_to_utf16_offset(s: &str, utf8_byte_offset: usize) -> Result<usize, String> {
    if utf8_byte_offset > s.len() || !s.is_char_boundary(utf8_byte_offset) {
        return Err(format!("invalid utf-8 offset {utf8_byte_offset}"));
    }
    Ok(s[..utf8_byte_offset].encode_utf16().count())
}

#[cfg(test)]
pub(crate) fn utf16_to_utf8_offset(s: &str, utf16_offset: usize) -> Result<usize, String> {
    let mut units = 0usize;
    for (byte_idx, ch) in s.char_indices() {
        if units == utf16_offset {
            return Ok(byte_idx);
        }
        let step = ch.len_utf16();
        if units + step > utf16_offset {
            return Err(format!(
                "utf-16 offset {utf16_offset} splits surrogate pair"
            ));
        }
        units += step;
    }
    if units == utf16_offset {
        Ok(s.len())
    } else {
        Err(format!("utf-16 offset {utf16_offset} out of range"))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn read_golden(name: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../internal/attndoc/testdata/golden")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn shared_golden_corpus_round_trips_canonical_and_unknowns() {
        for file in ["full.attndoc", "unknowns.attndoc"] {
            let raw = read_golden(file);
            let doc = parse_strict(&raw).unwrap_or_else(|e| panic!("parse_strict({file}): {e}"));
            assert_eq!(marshal_canonical(&doc), raw, "{file}");
        }
    }

    #[test]
    fn shared_golden_duplicate_ids_and_raw_fallbacks() {
        let dup_raw = read_golden("duplicate_ids.attndoc");
        assert!(parse_strict(&dup_raw).is_err());
        match parse_tolerant(&dup_raw) {
            ParseOutcome::Parsed { doc, repaired_ids } => {
                assert_eq!(repaired_ids.len(), 4);
                assert_eq!(
                    marshal_canonical(&doc),
                    read_golden("duplicate_ids.repaired.attndoc")
                );
            }
            ParseOutcome::RawFallback { reason, detail } => {
                panic!("unexpected raw fallback: {reason:?} {detail}");
            }
        }

        for (file, want) in [
            ("malformed_json.attndoc", FallbackReason::InvalidJson),
            ("conflict_markers.attndoc", FallbackReason::ConflictMarkers),
            (
                "unsupported_version.attndoc",
                FallbackReason::UnsupportedVersion,
            ),
        ] {
            match parse_tolerant(&read_golden(file)) {
                ParseOutcome::RawFallback { reason, .. } => assert_eq!(reason, want, "{file}"),
                ParseOutcome::Parsed { .. } => panic!("{file} parsed unexpectedly"),
            }
        }

        #[derive(serde::Deserialize)]
        struct InvalidCase {
            name: String,
            raw: String,
            reason: String,
        }
        #[derive(serde::Deserialize)]
        struct CanonicalCase {
            name: String,
            raw: String,
            want: String,
        }
        #[derive(serde::Deserialize)]
        struct ParityCases {
            invalid: Vec<InvalidCase>,
            canonical: Vec<CanonicalCase>,
        }
        let parity: ParityCases = serde_json::from_str(&read_golden("parity_cases.json"))
            .expect("parse parity_cases.json");
        for tc in parity.invalid {
            let want = match tc.reason.as_str() {
                "invalid_json" => FallbackReason::InvalidJson,
                "conflict_markers" => FallbackReason::ConflictMarkers,
                "unsupported_version" => FallbackReason::UnsupportedVersion,
                other => panic!("unknown fallback reason {other}"),
            };
            match parse_tolerant(&tc.raw) {
                ParseOutcome::RawFallback { reason, .. } => {
                    assert_eq!(reason, want, "{}", tc.name)
                }
                ParseOutcome::Parsed { .. } => panic!("{} parsed unexpectedly", tc.name),
            }
        }
        for tc in parity.canonical {
            let doc =
                parse_strict(&tc.raw).unwrap_or_else(|e| panic!("parse_strict({}): {e}", tc.name));
            assert_eq!(marshal_canonical(&doc), tc.want, "{}", tc.name);
        }
    }

    #[test]
    fn shared_golden_utf8_utf16_offset_parity() {
        #[derive(serde::Deserialize)]
        struct Pair {
            utf8: usize,
            utf16: usize,
        }
        #[derive(serde::Deserialize)]
        struct Case {
            name: String,
            text: String,
            pairs: Vec<Pair>,
        }
        let cases: Vec<Case> =
            serde_json::from_str(&read_golden("offsets.json")).expect("parse offsets.json");
        for tc in cases {
            for p in tc.pairs {
                assert_eq!(
                    utf8_to_utf16_offset(&tc.text, p.utf8).unwrap(),
                    p.utf16,
                    "{} utf8->utf16 {}",
                    tc.name,
                    p.utf8
                );
                assert_eq!(
                    utf16_to_utf8_offset(&tc.text, p.utf16).unwrap(),
                    p.utf8,
                    "{} utf16->utf8 {}",
                    tc.name,
                    p.utf16
                );
            }
        }
    }
}
