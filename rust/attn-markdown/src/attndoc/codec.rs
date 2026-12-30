use crate::nested::{Nested, deep};
use std::collections::HashSet;
use std::fmt::Write as _;

use crate::json::{Map, Value, write_object, write_string};

use super::doc::{Block, Doc, Mark, Page, Run, SCHEMA_VERSION};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackReason {
    ConflictMarkers,
    InvalidJson,
    UnsupportedVersion,
}

impl FallbackReason {
    pub fn as_str(self) -> &'static str {
        match self {
            FallbackReason::ConflictMarkers => "conflict_markers",
            FallbackReason::InvalidJson => "invalid_json",
            FallbackReason::UnsupportedVersion => "unsupported_version",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdRepair {
    pub old_id: String,
    pub new_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParseOutcome {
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
    pub fn notice(&self) -> Option<String> {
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

pub fn parse_tolerant(raw: &str) -> ParseOutcome {
    if has_conflict_markers(raw) {
        return ParseOutcome::RawFallback {
            reason: FallbackReason::ConflictMarkers,
            detail: "file contains git merge conflict markers".to_owned(),
        };
    }
    let parsed = if raw.trim_start().starts_with('{') {
        Value::parse(raw.trim())
    } else {
        Err("expected a JSON object".to_owned())
    };
    let obj = match parsed {
        Ok(Value::Object(obj)) => obj,
        Ok(_) => unreachable!("the text starts with a brace"),
        Err(detail) => {
            return ParseOutcome::RawFallback {
                reason: FallbackReason::InvalidJson,
                detail,
            };
        }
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

    let mut extra = Map::new();
    for (k, val) in &obj {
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

pub fn parse_strict(raw: &str) -> Result<Doc, String> {
    match parse_tolerant(raw) {
        ParseOutcome::RawFallback { reason, detail } => {
            Err(format!("attndoc: {}: {detail}", reason.as_str()))
        }
        ParseOutcome::Parsed { doc, repaired_ids } => {
            if let Some(first) = repaired_ids.first() {
                if first.old_id.is_empty() {
                    return Err("attndoc: block has empty id".to_owned());
                }
                return Err(format!("attndoc: duplicate block id {:?}", first.old_id));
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
        match v {
            Value::String(width) if k == "width" && !width.is_empty() => {
                page.width = Some(width.clone());
            }
            Value::String(_) | Value::Null => {
                page.extra.insert(k.clone(), v.clone());
            }
            _ if k == "width" => return Err("page.width must be a string".to_owned()),
            _ => {
                page.extra.insert(k.clone(), v.clone());
            }
        }
    }
    Ok(page)
}

pub fn decode_block(val: &Value) -> Result<Block, String> {
    deep(|| {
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
            .ok_or_else(|| "missing block type \"t\"".to_owned())?
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "block type \"t\" must be a non-empty string".to_owned())?
            .to_owned();

        let mut attrs = Map::new();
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
            Some(v) => decode_runs(v).map_err(|e| format!("c: {e}"))?,
        };

        let mut kids = Nested::<Vec<Block>>::new();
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

        let mut extra = Map::new();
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
    })
}

fn decode_runs(val: &Value) -> Result<Vec<Run>, String> {
    let arr = val
        .as_array()
        .ok_or_else(|| "must be a JSON array".to_owned())?;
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
            Value::Array(_) => return Err(format!("run {i} tuple must be [text, marks]")),
            _ => return Err(format!("run {i} must be string or [text, marks]")),
        }
    }
    Ok(runs)
}

pub fn decode_mark(val: &Value) -> Result<Mark, String> {
    decode_mark_at(0, val)
}

fn decode_mark_at(i: usize, val: &Value) -> Result<Mark, String> {
    let elems = val
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| format!("mark {i} must be non-empty array"))?;
    let tag = elems[0]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("mark {i} tag must be non-empty string"))?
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
        marks.push(decode_mark_at(i, item)?);
    }
    Ok(marks)
}

fn repair_block_ids(blocks: &mut [Block], seen: &mut HashSet<String>, repairs: &mut Vec<IdRepair>) {
    deep(|| {
        for blk in blocks {
            if blk.id.is_empty() || seen.contains(&blk.id) {
                let mut n = if blk.id.is_empty() { 1usize } else { 2usize };
                let next = loop {
                    let cand = if blk.id.is_empty() {
                        format!("b_missing_{n}")
                    } else {
                        format!("{}_dup{n}", blk.id)
                    };
                    if !seen.contains(&cand) {
                        break cand;
                    }
                    n += 1;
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
    })
}

/// Refuses a document that `parse_strict` could not read back.
pub fn marshal_canonical(doc: &Doc) -> Result<String, String> {
    if doc.v != SCHEMA_VERSION && doc.v != 0 {
        return Err(format!("attndoc: unsupported schema version {}", doc.v));
    }
    check_blocks(&doc.blocks)?;
    Ok(canonical_text(doc))
}

fn check_blocks(blocks: &[Block]) -> Result<(), String> {
    deep(|| {
        for blk in blocks {
            if blk.id.is_empty() {
                return Err("attndoc: block id is required".to_owned());
            }
            if blk.t.is_empty() {
                return Err(format!("attndoc: block {:?} type is required", blk.id));
            }
            check_blocks(&blk.kids)?;
        }
        Ok(())
    })
}

pub fn canonical_text(doc: &Doc) -> String {
    let mut out = String::new();
    let version = if doc.v == 0 { SCHEMA_VERSION } else { doc.v };
    let _ = write!(&mut out, "{{\"v\":{version}");
    if let Some(page) = doc.page.as_ref().filter(|p| !p.is_empty()) {
        out.push_str(",\"page\":");
        let mut fields = page.extra.clone();
        if let Some(width) = &page.width {
            fields.insert("width".to_owned(), Value::String(width.clone()));
        }
        write_object(&mut out, &fields);
    }
    for (k, v) in &doc.extra {
        out.push(',');
        write_string(&mut out, k);
        out.push(':');
        v.write(&mut out);
    }
    if doc.blocks.is_empty() {
        out.push_str(",\"blocks\":[]}\n");
        return out;
    }
    out.push_str(",\"blocks\":[\n");
    for (i, blk) in doc.blocks.iter().enumerate() {
        write_block_in(&mut out, blk, Layout::Lines { depth: 1 });
        if i + 1 < doc.blocks.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("]}\n");
    out
}

#[derive(Clone, Copy)]
enum Layout {
    Lines { depth: usize },
    Compact,
}

impl Layout {
    fn indent(self, out: &mut String) {
        if let Layout::Lines { depth } = self {
            out.extend(std::iter::repeat_n("  ", depth));
        }
    }

    fn end_line(self, out: &mut String) {
        if let Layout::Lines { .. } = self {
            out.push('\n');
        }
    }

    fn deeper(self) -> Self {
        match self {
            Layout::Lines { depth } => Layout::Lines { depth: depth + 1 },
            Layout::Compact => Layout::Compact,
        }
    }
}

/// The block on lines of its own, as Go's Block.MarshalJSON writes it.
pub fn block_text(block: &Block) -> String {
    let mut out = String::new();
    write_block_in(&mut out, block, Layout::Lines { depth: 0 });
    out
}

pub(super) fn write_block(out: &mut String, block: &Block) {
    write_block_in(out, block, Layout::Compact);
}

fn write_block_in(out: &mut String, blk: &Block, layout: Layout) {
    deep(|| {
        layout.indent(out);
        out.push_str("{\"id\":");
        write_string(out, &blk.id);
        out.push_str(",\"t\":");
        write_string(out, &blk.t);
        if !blk.attrs.is_empty() {
            out.push_str(",\"attrs\":");
            write_object(out, &blk.attrs);
        }
        if !blk.c.is_empty() {
            out.push_str(",\"c\":[");
            for (i, run) in blk.c.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_run(out, run);
            }
            out.push(']');
        }
        for (key, value) in &blk.extra {
            out.push(',');
            write_string(out, key);
            out.push(':');
            value.write(out);
        }
        if !blk.kids.is_empty() {
            out.push_str(",\"kids\":[");
            layout.end_line(out);
            for (i, kid) in blk.kids.iter().enumerate() {
                write_block_in(out, kid, layout.deeper());
                if i + 1 < blk.kids.len() {
                    out.push(',');
                }
                layout.end_line(out);
            }
            layout.indent(out);
            out.push(']');
        }
        out.push('}');
    })
}

fn write_run(out: &mut String, run: &Run) {
    if run.marks.is_empty() {
        write_string(out, &run.text);
        return;
    }
    out.push('[');
    write_string(out, &run.text);
    out.push_str(",[");
    for (i, mark) in run.marks.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_mark(out, mark);
    }
    out.push_str("]]");
}

pub(super) fn write_mark(out: &mut String, mark: &Mark) {
    out.push('[');
    write_string(out, &mark.tag);
    for arg in &mark.args {
        out.push(',');
        arg.write(out);
    }
    out.push(']');
}
