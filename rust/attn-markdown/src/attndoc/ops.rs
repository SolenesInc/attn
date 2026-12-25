use crate::nested::{Nested, deep};
use std::collections::{BTreeMap, HashSet};
use std::fmt;

use super::codec::{decode_block, decode_mark, write_block, write_mark};
use super::doc::{Block, Doc, Mark, Page, Run, SCHEMA_VERSION};
use super::import::coalesce_runs;
use crate::json::{Map, Value, json, write_string};

// Apply clamps an index to the number of blocks. A document has at most one block per byte.
const DOCUMENT_END: usize = 1 << 30;

#[derive(Clone, Debug, PartialEq)]
pub enum BlockOp {
    Insert {
        parent_id: String,
        index: usize,
        block: Block,
    },
    Delete {
        block_id: String,
        parent_id: String,
        index: usize,
        deleted_ids: Vec<String>,
        split_off: Vec<String>,
    },
    Move {
        block_id: String,
        parent_id: String,
        index: usize,
        from_parent_id: String,
        from_index: Option<usize>,
    },
    SetAttr {
        block_id: String,
        key: String,
        value: Option<Value>,
    },
    Replace {
        block_id: String,
        block: Block,
        deleted_ids: Vec<String>,
        old_text: Option<OldText>,
    },
    Splice {
        block_id: String,
        at: usize,
        del: usize,
        ins: String,
    },
    Format {
        block_id: String,
        start: usize,
        end: usize,
        mark: Mark,
        add: bool,
    },
    Split {
        block_id: String,
        at: usize,
        new_id: String,
        new_type: String,
        parent_id: String,
        index: usize,
    },
    Join(JoinOp),
}

#[derive(Clone, Debug, PartialEq)]
pub struct OldText {
    pub text: Option<String>,
    pub rewritten_kids: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct JoinOp {
    pub target_id: String,
    pub source_id: String,
    pub parent_id: String,
    pub index: usize,
    pub target_type: String,
    pub target_len: usize,
    pub target_mark_tags: Vec<String>,
    pub target_kids_len: usize,
    pub source: Block,
}

impl JoinOp {
    pub fn new(target_id: impl Into<String>, source_id: impl Into<String>) -> Self {
        let source_id = source_id.into();
        Self {
            target_id: target_id.into(),
            source: Block::new(source_id.clone(), "p"),
            source_id,
            parent_id: String::new(),
            index: 0,
            target_type: String::new(),
            target_len: 0,
            target_mark_tags: Vec::new(),
            target_kids_len: 0,
        }
    }
}

impl BlockOp {
    pub fn kind(&self) -> &'static str {
        match self {
            BlockOp::Insert { .. } => "insert",
            BlockOp::Delete { .. } => "delete",
            BlockOp::Move { .. } => "move",
            BlockOp::SetAttr { .. } => "set_attr",
            BlockOp::Replace { .. } => "replace",
            BlockOp::Splice { .. } => "splice",
            BlockOp::Format { .. } => "format",
            BlockOp::Split { .. } => "split",
            BlockOp::Join(_) => "join",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpError {
    pub move_cycle: bool,
    text: String,
}

impl OpError {
    pub fn invalid(detail: impl fmt::Display) -> Self {
        Self {
            move_cycle: false,
            text: format!("attndoc: invalid op: {detail}"),
        }
    }

    fn malformed(text: String) -> Self {
        Self {
            move_cycle: false,
            text,
        }
    }

    pub fn within(self, place: impl fmt::Display) -> Self {
        Self {
            text: format!("{place}: {}", self.text),
            ..self
        }
    }
}

impl fmt::Display for OpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for OpError {}

impl From<OpError> for String {
    fn from(err: OpError) -> Self {
        err.text
    }
}

fn not_found(id: &str) -> OpError {
    OpError::invalid(format_args!("block {id:?} not found"))
}

fn duplicate(id: &str) -> OpError {
    OpError::invalid(format_args!("duplicate block id {id:?}"))
}

/// The fields of an object that Go decodes into a struct: a null is a missing field.
pub struct Fields<'a>(&'a Map);

impl<'a> Fields<'a> {
    pub fn of(value: &'a Value) -> Result<Self, OpError> {
        value
            .as_object()
            .map(Self)
            .ok_or_else(|| OpError::invalid("an op must be a JSON object"))
    }

    pub fn names(&self) -> impl Iterator<Item = &'a String> {
        self.0.keys()
    }

    pub fn get(&self, key: &str) -> Option<&'a Value> {
        self.0.get(key).filter(|value| !value.is_null())
    }

    fn read<T>(
        &self,
        key: &str,
        wanted: &str,
        read: impl FnOnce(&'a Value) -> Option<T>,
    ) -> Result<Option<T>, OpError> {
        self.get(key)
            .map(|value| {
                read(value)
                    .ok_or_else(|| OpError::invalid(format_args!("{key:?} must be {wanted}")))
            })
            .transpose()
    }

    pub fn text(&self, key: &str) -> Result<String, OpError> {
        Ok(self.optional_text(key)?.unwrap_or_default())
    }

    pub fn optional_text(&self, key: &str) -> Result<Option<String>, OpError> {
        self.read(key, "a string", |value| value.as_str().map(str::to_owned))
    }

    pub fn number(&self, key: &str) -> Result<i64, OpError> {
        Ok(self.optional_number(key)?.unwrap_or_default())
    }

    fn optional_number(&self, key: &str) -> Result<Option<i64>, OpError> {
        self.read(key, "an integer", Value::as_i64)
    }

    fn index(&self, key: &str) -> Result<usize, OpError> {
        self.number(key).map(clamped_index)
    }

    fn offset(&self, key: &str) -> Result<usize, OpError> {
        text_offset(key, self.number(key)?)
    }

    fn texts(&self, key: &str) -> Result<Vec<String>, OpError> {
        Ok(self
            .read(key, "an array of strings", |value| {
                value
                    .as_array()?
                    .iter()
                    .map(|text| text.as_str().map(str::to_owned))
                    .collect()
            })?
            .unwrap_or_default())
    }

    fn texts_by_id(&self, key: &str) -> Result<BTreeMap<String, String>, OpError> {
        let Some(value) = self.get(key).filter(|value| !value.is_null()) else {
            return Ok(BTreeMap::new());
        };
        let texts = Fields::of(value)?;
        texts
            .names()
            .map(|id| Ok((id.clone(), texts.text(id)?)))
            .collect()
    }

    pub fn block(&self, key: &str) -> Result<Option<Block>, OpError> {
        self.get(key)
            .map(|value| decode_block(value).map_err(OpError::invalid))
            .transpose()
    }

    pub fn mark(&self, key: &str) -> Result<Option<Mark>, OpError> {
        self.get(key)
            .map(|value| decode_mark(value).map_err(OpError::invalid))
            .transpose()
    }
}

pub fn clamped_index(index: i64) -> usize {
    usize::try_from(index).unwrap_or_default()
}

pub fn text_offset(name: &str, offset: i64) -> Result<usize, OpError> {
    usize::try_from(offset)
        .map_err(|_| OpError::invalid(format_args!("{name} {offset} out of range")))
}

pub fn decode_op(value: &Value) -> Result<BlockOp, OpError> {
    let fields = Fields::of(value)?;
    let kind = fields.text("op")?;
    Ok(match kind.as_str() {
        "insert" => BlockOp::Insert {
            parent_id: fields.text("parent_id")?,
            index: fields.index("index")?,
            block: fields
                .block("block")?
                .ok_or_else(|| OpError::invalid("insert requires block with id and type"))?,
        },
        "delete" => BlockOp::Delete {
            block_id: fields.text("block_id")?,
            parent_id: fields.text("parent_id")?,
            index: fields.index("index")?,
            deleted_ids: fields.texts("deleted_ids")?,
            split_off: Vec::new(),
        },
        "move" => BlockOp::Move {
            block_id: fields.text("block_id")?,
            parent_id: fields.text("parent_id")?,
            index: fields.index("index")?,
            from_parent_id: fields.text("from_parent_id")?,
            from_index: fields.optional_number("from_index")?.map(clamped_index),
        },
        "set_attr" => BlockOp::SetAttr {
            block_id: fields.text("block_id")?,
            key: fields.text("key")?,
            value: fields.0.get("value").cloned(),
        },
        "replace" => {
            let block = fields
                .block("block")?
                .ok_or_else(|| OpError::invalid("replace requires block with type"))?;
            let block_id = match fields.text("block_id")? {
                id if id.is_empty() => block.id.clone(),
                id => id,
            };
            BlockOp::Replace {
                block_id,
                block,
                deleted_ids: fields.texts("deleted_ids")?,
                old_text: Some(OldText {
                    text: fields.optional_text("old_text")?,
                    rewritten_kids: fields.texts_by_id("old_texts")?,
                }),
            }
        }
        "splice" => BlockOp::Splice {
            block_id: fields.text("block_id")?,
            at: fields.offset("at")?,
            del: fields.offset("del")?,
            ins: fields.text("ins")?,
        },
        "format" => BlockOp::Format {
            block_id: fields.text("block_id")?,
            start: fields.offset("start")?,
            end: fields.offset("end")?,
            mark: fields
                .mark("mark")?
                .ok_or_else(|| OpError::invalid("format requires block_id and mark"))?,
            add: match fields.text("mode")?.as_str() {
                "add" => true,
                "remove" => false,
                _ => return Err(OpError::invalid("format mode must be add or remove")),
            },
        },
        "split" => BlockOp::Split {
            block_id: fields.text("block_id")?,
            at: fields.offset("at")?,
            new_id: fields.text("new_id")?,
            new_type: fields.text("new_type")?,
            parent_id: fields.text("parent_id")?,
            index: fields.index("index")?,
        },
        "join" => {
            let mut join = JoinOp::new(fields.text("target_id")?, fields.text("source_id")?);
            join.parent_id = fields.text("parent_id")?;
            join.index = fields.index("index")?;
            join.target_type = fields.text("target_type")?;
            join.target_len = fields.index("target_len")?;
            join.target_mark_tags = fields.texts("target_mark_tags")?;
            join.target_kids_len = fields.index("target_kids_len")?;
            if let Some(source) = fields.block("source")? {
                join.source = source;
            }
            BlockOp::Join(join)
        }
        other => {
            return Err(OpError::invalid(format_args!("unknown op {other:?}")));
        }
    })
}

pub fn decode_ops_json(raw: &str) -> Result<Vec<BlockOp>, OpError> {
    match Value::parse(raw).map_err(OpError::malformed)? {
        Value::Null => Ok(Vec::new()),
        Value::Array(ops) => ops
            .iter()
            .enumerate()
            .map(|(i, op)| {
                let kind = op.get("op").and_then(Value::as_str).unwrap_or_default();
                decode_op(op).map_err(|err| err.within(format_args!("op {i} ({kind})")))
            })
            .collect(),
        _ => Err(OpError::invalid("ops must be a JSON array")),
    }
}

/// Go's json.Marshal of the ops: its field order, no empty fields, and <, > and & escaped.
pub fn encode_ops_json(ops: &[BlockOp]) -> String {
    let mut out = String::from("[");
    for (i, op) in ops.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        encode_op(&mut out, op);
    }
    out.push(']');
    escape_html(&out)
}

fn escape_html(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    for ch in json.chars() {
        match ch {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out
}

struct OpWriter<'a>(&'a mut String);

impl OpWriter<'_> {
    fn field(&mut self, key: &str) -> &mut String {
        self.0.push(',');
        write_string(self.0, key);
        self.0.push(':');
        self.0
    }

    fn text(&mut self, key: &str, value: &str) {
        if !value.is_empty() {
            write_string(self.field(key), value);
        }
    }

    fn number(&mut self, key: &str, value: usize) {
        if value > 0 {
            self.field(key).push_str(&value.to_string());
        }
    }

    fn texts(&mut self, key: &str, values: &[String]) {
        if !values.is_empty() {
            let values = values.iter().cloned().map(Value::String).collect();
            Value::Array(values).write(self.field(key));
        }
    }

    fn texts_by_id(&mut self, key: &str, texts: &BTreeMap<String, String>) {
        if texts.is_empty() {
            return;
        }
        let out = self.field(key);
        for (i, (id, text)) in texts.iter().enumerate() {
            out.push(if i == 0 { '{' } else { ',' });
            write_string(out, id);
            out.push(':');
            write_string(out, text);
        }
        out.push('}');
    }

    fn block(&mut self, key: &str, block: &Block) {
        write_block(self.field(key), block);
    }
}

fn encode_op(out: &mut String, op: &BlockOp) {
    out.push_str("{\"op\":");
    write_string(out, op.kind());
    let mut op_out = OpWriter(out);
    match op {
        BlockOp::Insert {
            parent_id,
            index,
            block,
        } => {
            op_out.text("parent_id", parent_id);
            op_out.number("index", *index);
            op_out.block("block", block);
        }
        BlockOp::Delete {
            block_id,
            parent_id,
            index,
            deleted_ids,
            ..
        } => {
            op_out.text("block_id", block_id);
            op_out.text("parent_id", parent_id);
            op_out.number("index", *index);
            op_out.texts("deleted_ids", deleted_ids);
        }
        BlockOp::Move {
            block_id,
            parent_id,
            index,
            from_parent_id,
            from_index,
        } => {
            op_out.text("block_id", block_id);
            op_out.text("parent_id", parent_id);
            op_out.number("index", *index);
            op_out.text("from_parent_id", from_parent_id);
            if let Some(from) = from_index {
                op_out.field("from_index").push_str(&from.to_string());
            }
        }
        BlockOp::SetAttr {
            block_id,
            key,
            value,
        } => {
            op_out.text("block_id", block_id);
            op_out.text("key", key);
            if let Some(value) = value {
                value.write(op_out.field("value"));
            }
        }
        BlockOp::Replace {
            block_id,
            block,
            deleted_ids,
            old_text,
        } => {
            op_out.text("block_id", block_id);
            op_out.block("block", block);
            op_out.texts("deleted_ids", deleted_ids);
            if let Some(old_text) = old_text {
                if let Some(text) = &old_text.text {
                    write_string(op_out.field("old_text"), text);
                }
                op_out.texts_by_id("old_texts", &old_text.rewritten_kids);
            }
        }
        BlockOp::Splice {
            block_id,
            at,
            del,
            ins,
        } => {
            op_out.text("block_id", block_id);
            op_out.number("at", *at);
            op_out.number("del", *del);
            op_out.text("ins", ins);
        }
        BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        } => {
            op_out.text("block_id", block_id);
            op_out.number("start", *start);
            op_out.number("end", *end);
            write_mark(op_out.field("mark"), mark);
            op_out.text("mode", if *add { "add" } else { "remove" });
        }
        BlockOp::Split {
            block_id,
            at,
            new_id,
            new_type,
            parent_id,
            index,
        } => {
            op_out.text("block_id", block_id);
            op_out.text("parent_id", parent_id);
            op_out.number("index", *index);
            op_out.number("at", *at);
            op_out.text("new_id", new_id);
            op_out.text("new_type", new_type);
        }
        BlockOp::Join(join) => {
            op_out.text("parent_id", &join.parent_id);
            op_out.number("index", join.index);
            op_out.text("target_id", &join.target_id);
            op_out.text("source_id", &join.source_id);
            op_out.text("target_type", &join.target_type);
            op_out.number("target_len", join.target_len);
            op_out.texts("target_mark_tags", &join.target_mark_tags);
            op_out.number("target_kids_len", join.target_kids_len);
            op_out.block("source", &join.source);
        }
    }
    out.push('}');
}

pub fn apply_ops(doc: &Doc, ops: &[BlockOp]) -> Result<(Doc, Vec<BlockOp>), OpError> {
    let mut cur = doc.clone();
    if cur.v == 0 {
        cur.v = SCHEMA_VERSION;
    }
    let mut committed = Vec::with_capacity(ops.len());
    for (i, op) in ops.iter().enumerate() {
        let applied = apply_op(&mut cur, op.clone())
            .map_err(|err| err.within(format_args!("op {i} ({})", op.kind())))?;
        committed.push(applied);
    }
    Ok((cur, committed))
}

/// On an error the document may already be changed.
pub fn apply_op(doc: &mut Doc, op: BlockOp) -> Result<BlockOp, OpError> {
    match op {
        BlockOp::Insert {
            parent_id,
            index,
            block,
        } => {
            if block.id.is_empty() || block.t.is_empty() {
                return Err(OpError::invalid("insert requires block with id and type"));
            }
            let existing = collect_ids(&doc.blocks);
            for id in collect_ids(std::slice::from_ref(&block)) {
                if existing.contains(&id) {
                    return Err(duplicate(&id));
                }
            }
            validate_subtree(&block)?;
            let parent_type = parent_type_of(&doc.blocks, &parent_id)?;
            validate_child_placement(&parent_type, &block.t)?;
            let list = target_children_mut(doc, &parent_id)?;
            let idx = index.min(list.len());
            list.insert(idx, block.clone());
            Ok(BlockOp::Insert {
                parent_id,
                index: idx,
                block,
            })
        }
        BlockOp::Delete { block_id, .. } => {
            if block_id.is_empty() {
                return Err(OpError::invalid("delete requires block_id"));
            }
            let (parent_id, index) =
                find_slot(&doc.blocks, "", &block_id).ok_or_else(|| not_found(&block_id))?;
            let removed =
                remove_block(&mut doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
            let deleted_ids = collect_ordered_ids(std::slice::from_ref(&removed));
            Ok(BlockOp::Delete {
                block_id,
                parent_id,
                index,
                deleted_ids,
                split_off: Vec::new(),
            })
        }
        BlockOp::Move {
            block_id,
            parent_id,
            index,
            ..
        } => {
            if block_id.is_empty() {
                return Err(OpError::invalid("move requires block_id"));
            }
            let blk = find_block(&doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
            if !parent_id.is_empty()
                && (parent_id == block_id || find_block(&blk.kids, &parent_id).is_some())
            {
                return Err(OpError {
                    move_cycle: true,
                    text: format!(
                        "attndoc: move would create a cycle: cannot move {block_id:?} into {parent_id:?}"
                    ),
                });
            }
            let blk_t = blk.t.clone();
            let parent_type = parent_type_of(&doc.blocks, &parent_id)?;
            validate_child_placement(&parent_type, &blk_t)?;
            let (from_parent_id, from_index) =
                find_slot(&doc.blocks, "", &block_id).ok_or_else(|| not_found(&block_id))?;
            let moved =
                remove_block(&mut doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
            let list = target_children_mut(doc, &parent_id)?;
            let idx = index.min(list.len());
            list.insert(idx, moved);
            Ok(BlockOp::Move {
                block_id,
                parent_id,
                index: idx,
                from_parent_id,
                from_index: Some(from_index),
            })
        }
        BlockOp::SetAttr {
            block_id,
            key,
            value,
        } => {
            if key.is_empty() {
                return Err(OpError::invalid("set_attr requires key"));
            }
            if block_id.is_empty() && key == "page.width" {
                let value = value.filter(|value| !value.is_null());
                match value {
                    Some(Value::String(ref width)) => {
                        let page = doc.page.get_or_insert_with(Page::default);
                        page.width = (!width.is_empty()).then(|| width.clone());
                    }
                    None => {
                        if let Some(page) = doc.page.as_mut() {
                            page.width = None;
                            if page.extra.is_empty() {
                                doc.page = None;
                            }
                        }
                    }
                    _ => return Err(OpError::invalid("page.width must be a JSON string")),
                }
                return Ok(BlockOp::SetAttr {
                    block_id,
                    key,
                    value,
                });
            }
            if block_id.is_empty() {
                return Err(OpError::invalid("set_attr requires block_id and key"));
            }
            let blk =
                find_block_mut(&mut doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
            let value = value.filter(|value| !value.is_null());
            match value {
                Some(ref v) => {
                    blk.attrs.insert(key.clone(), v.clone());
                }
                None => {
                    blk.attrs.remove(&key);
                }
            }
            Ok(BlockOp::SetAttr {
                block_id,
                key,
                value,
            })
        }
        BlockOp::Replace {
            block_id,
            mut block,
            ..
        } => {
            if block_id.is_empty() || block.t.is_empty() {
                return Err(OpError::invalid("replace requires block_id"));
            }
            block.id = block_id.clone();
            let parent_type =
                find_parent_type(&doc.blocks, "", &block_id).ok_or_else(|| not_found(&block_id))?;
            validate_child_placement(&parent_type, &block.t)?;
            validate_subtree(&block)?;
            let new_ordered_ids = collect_ordered_ids(std::slice::from_ref(&block));
            let mut new_ids = HashSet::with_capacity(new_ordered_ids.len());
            for id in &new_ordered_ids {
                if !new_ids.insert(id.clone()) {
                    return Err(duplicate(id));
                }
            }
            let mut other_ids = collect_ids(&doc.blocks);
            let old_ids = {
                let blk = find_block(&doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
                collect_ordered_ids(std::slice::from_ref(blk))
            };
            for id in &old_ids {
                other_ids.remove(id);
            }
            for id in &new_ids {
                if other_ids.contains(id) {
                    return Err(duplicate(id));
                }
            }
            let blk =
                find_block_mut(&mut doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
            let old_text = OldText {
                text: Some(runs_plain_text(&blk.c)),
                rewritten_kids: rewritten_kid_texts(&blk.kids, &block.kids),
            };
            let deleted_ids: Vec<String> = old_ids
                .into_iter()
                .filter(|id| id != &block_id && !new_ids.contains(id))
                .collect();
            *blk = block.clone();
            Ok(BlockOp::Replace {
                block_id,
                block,
                deleted_ids,
                old_text: Some(old_text),
            })
        }
        BlockOp::Splice {
            block_id,
            at,
            del,
            ins,
        } => {
            if block_id.is_empty() {
                return Err(OpError::invalid("splice requires block_id"));
            }
            let blk =
                find_block_mut(&mut doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
            blk.c = apply_splice_to_runs(&blk.c, at, del, &ins)?;
            Ok(BlockOp::Splice {
                block_id,
                at,
                del,
                ins,
            })
        }
        BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        } => {
            if block_id.is_empty() {
                return Err(OpError::invalid("format requires block_id and mark"));
            }
            let blk =
                find_block_mut(&mut doc.blocks, &block_id).ok_or_else(|| not_found(&block_id))?;
            blk.c = apply_format_to_runs(&blk.c, start, end, &mark, add)?;
            Ok(BlockOp::Format {
                block_id,
                start,
                end,
                mark,
                add,
            })
        }
        BlockOp::Split {
            block_id,
            at,
            new_id,
            new_type,
            ..
        } => {
            if block_id.is_empty() || new_id.is_empty() {
                return Err(OpError::invalid("split requires block_id and new_id"));
            }
            if find_block(&doc.blocks, &new_id).is_some() {
                return Err(duplicate(&new_id));
            }
            let (parent_id, idx) =
                find_slot(&doc.blocks, "", &block_id).ok_or_else(|| not_found(&block_id))?;
            let parent_type = parent_type_of(&doc.blocks, &parent_id)?;
            let list = target_children_mut(doc, &parent_id)?;
            let (left, right) = split_runs_at(&list[idx].c, at)?;
            let resolved_type = if !new_type.is_empty() {
                new_type
            } else if list[idx].t == "li" || list[idx].t == "todo" {
                list[idx].t.clone()
            } else {
                "p".to_owned()
            };
            validate_child_placement(&parent_type, &resolved_type)?;
            list[idx].c = left;
            let mut attrs = Map::new();
            if resolved_type == "todo" {
                attrs.insert("checked".to_owned(), json!(false));
            }
            let sibling = Block {
                id: new_id.clone(),
                t: resolved_type.clone(),
                attrs,
                c: right,
                kids: Nested::new(),
                extra: Map::new(),
            };
            list.insert(idx + 1, sibling);
            Ok(BlockOp::Split {
                block_id,
                at,
                new_id,
                new_type: resolved_type,
                parent_id,
                index: idx + 1,
            })
        }
        BlockOp::Join(JoinOp {
            target_id,
            source_id,
            ..
        }) => {
            if target_id.is_empty() || source_id.is_empty() || target_id == source_id {
                return Err(OpError::invalid(
                    "join requires distinct target_id and source_id",
                ));
            }
            let target = find_block(&doc.blocks, &target_id)
                .ok_or_else(|| OpError::invalid("join block not found"))?;
            let source = find_block(&doc.blocks, &source_id)
                .ok_or_else(|| OpError::invalid("join block not found"))?;
            if find_block(&target.kids, &source_id).is_some()
                || find_block(&source.kids, &target_id).is_some()
            {
                return Err(OpError::invalid("cannot join ancestor and descendant"));
            }
            for kid in &source.kids {
                validate_child_placement(&target.t, &kid.t)?;
            }
            let target_type = target.t.clone();
            let target_len = runs_plain_text(&target.c).len();
            let target_mark_tags = distinct_mark_tags(&target.c);
            let target_kids_len = target.kids.len();
            let (parent_id, index) =
                find_slot(&doc.blocks, "", &source_id).ok_or_else(|| not_found(&source_id))?;
            let removed =
                remove_block(&mut doc.blocks, &source_id).ok_or_else(|| not_found(&source_id))?;
            let source = removed.clone();
            let target_mut =
                find_block_mut(&mut doc.blocks, &target_id).ok_or_else(|| not_found(&target_id))?;
            let mut combined = std::mem::take(&mut target_mut.c);
            combined.extend(removed.c);
            target_mut.c = coalesce_runs(combined);
            target_mut.kids.extend(removed.kids);
            Ok(BlockOp::Join(JoinOp {
                target_id,
                source_id,
                parent_id,
                index,
                target_type,
                target_len,
                target_mark_tags,
                target_kids_len,
                source,
            }))
        }
    }
}

pub fn transform_ops(
    client_ops: &[BlockOp],
    server_ops: &[BlockOp],
    client_first: bool,
) -> Vec<BlockOp> {
    let a = expand_atomic_ops(client_ops);
    let b = expand_atomic_ops(server_ops);
    let (a_after, _) = transform_op_seq(a, b, client_first);
    a_after
}

fn expand_atomic_ops(ops: &[BlockOp]) -> Vec<BlockOp> {
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        if let BlockOp::Splice {
            block_id,
            at,
            del,
            ins,
        } = op
            && *del > 0
            && !ins.is_empty()
        {
            out.push(BlockOp::Splice {
                block_id: block_id.clone(),
                at: *at,
                del: *del,
                ins: String::new(),
            });
            out.push(BlockOp::Splice {
                block_id: block_id.clone(),
                at: *at,
                del: 0,
                ins: ins.clone(),
            });
            continue;
        }
        out.push(op.clone());
    }
    out
}

fn transform_op_seq(
    mut a: Vec<BlockOp>,
    b: Vec<BlockOp>,
    a_first: bool,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    let mut b_out = Vec::with_capacity(b.len());
    for bs in b {
        let mut pieces = vec![bs];
        let mut next_a = Vec::with_capacity(a.len());
        for as_item in a {
            let (after_a, rem) = transform_op_over_pieces(as_item, pieces, a_first);
            next_a.extend(after_a);
            pieces = rem;
        }
        a = next_a;
        b_out.extend(pieces);
    }
    (a, b_out)
}

fn transform_op_over_pieces(
    c: BlockOp,
    pieces: Vec<BlockOp>,
    a_first: bool,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    let mut c_after = vec![c];
    let mut pieces_after = Vec::new();
    for p in pieces {
        let mut ps = vec![p];
        let mut next_c = Vec::with_capacity(c_after.len());
        for x in c_after {
            let (after_x, next_ps) = if ps.len() == 1 {
                transform_op_pair(x, ps.remove(0), a_first)
            } else {
                transform_op_seq(vec![x], ps, a_first)
            };
            next_c.extend(after_x);
            ps = next_ps;
        }
        c_after = next_c;
        pieces_after.extend(ps);
    }
    (c_after, pieces_after)
}

fn transform_op_pair(a: BlockOp, b: BlockOp, a_first: bool) -> (Vec<BlockOp>, Vec<BlockOp>) {
    if let (
        BlockOp::Delete {
            block_id: a_id,
            deleted_ids: a_del,
            ..
        },
        BlockOp::Delete {
            block_id: b_id,
            deleted_ids: b_del,
            ..
        },
    ) = (&a, &b)
        && (a_id == b_id || b_del.iter().any(|id| id == a_id) || a_del.iter().any(|id| id == b_id))
    {
        return (Vec::new(), Vec::new());
    }
    if let Some((a_after, b_after)) = transform_move_into_delete(&a, &b) {
        return (a_after, b_after);
    }
    if let Some((b_after, a_after)) = transform_move_into_delete(&b, &a) {
        return (a_after, b_after);
    }
    if let Some((a_after, b_after)) = transform_move_into_replace(&a, &b) {
        return (a_after, b_after);
    }
    if let Some((b_after, a_after)) = transform_move_into_replace(&b, &a) {
        return (a_after, b_after);
    }
    if let BlockOp::Join(join) = &a
        && removes_one_side_of_join(&b, join)
    {
        return (Vec::new(), removal_after_join(b, join));
    }
    if let BlockOp::Join(join) = &b
        && removes_one_side_of_join(&a, join)
    {
        return (removal_after_join(a, join), Vec::new());
    }
    if let BlockOp::Delete {
        block_id,
        deleted_ids,
        ..
    } = &b
        && op_targets_any(&a, block_id, deleted_ids)
    {
        return (Vec::new(), vec![delete_after_dropping(b, &a)]);
    }
    if let BlockOp::Delete {
        block_id,
        deleted_ids,
        ..
    } = &a
        && op_targets_any(&b, block_id, deleted_ids)
    {
        return (vec![delete_after_dropping(a, &b)], Vec::new());
    }

    if let (BlockOp::Replace { block_id: a_id, .. }, BlockOp::Replace { block_id: b_id, .. }) =
        (&a, &b)
        && a_id == b_id
    {
        return if a_first {
            (vec![a], Vec::new())
        } else {
            (Vec::new(), vec![b])
        };
    }

    if let BlockOp::Replace {
        deleted_ids: b_del, ..
    } = &b
        && op_targets_list(&a, b_del)
    {
        return (Vec::new(), vec![b]);
    }
    if let BlockOp::Replace {
        deleted_ids: a_del, ..
    } = &a
        && op_targets_list(&b, a_del)
    {
        return (vec![a], Vec::new());
    }

    if let BlockOp::Replace { block_id: b_id, .. } = &b
        && is_inline_op_on(&a, b_id)
    {
        return transform_inline_vs_replace(a, b, a_first);
    }
    if let BlockOp::Replace { block_id: a_id, .. } = &a
        && is_inline_op_on(&b, a_id)
    {
        let (b_after, a_after) = transform_inline_vs_replace(b, a, !a_first);
        return (a_after, b_after);
    }
    if let Some((a_after, b_after)) = transform_op_inside_replace(&a, &b, a_first) {
        return (a_after, b_after);
    }
    if let Some((b_after, a_after)) = transform_op_inside_replace(&b, &a, !a_first) {
        return (a_after, b_after);
    }

    if let Some((halves, split)) = transform_move_vs_split(&a, &b) {
        return (halves, vec![split]);
    }
    if let Some((halves, split)) = transform_move_vs_split(&b, &a) {
        return (vec![split], halves);
    }

    match (a, b) {
        (
            BlockOp::Splice {
                block_id: a_bid,
                at: a_at,
                del: a_del,
                ins: a_ins,
            },
            BlockOp::Splice {
                block_id: b_bid,
                at: b_at,
                del: b_del,
                ins: b_ins,
            },
        ) => {
            if a_bid != b_bid {
                return (
                    vec![BlockOp::Splice {
                        block_id: a_bid,
                        at: a_at,
                        del: a_del,
                        ins: a_ins,
                    }],
                    vec![BlockOp::Splice {
                        block_id: b_bid,
                        at: b_at,
                        del: b_del,
                        ins: b_ins,
                    }],
                );
            }
            let (a_parts, b_parts) = transform_splice_pair(
                TextSplice {
                    at: a_at,
                    del: a_del,
                    ins: a_ins,
                },
                TextSplice {
                    at: b_at,
                    del: b_del,
                    ins: b_ins,
                },
                a_first,
            );
            (
                splices_to_ops(&a_bid, a_parts),
                splices_to_ops(&b_bid, b_parts),
            )
        }
        (a @ BlockOp::Splice { .. }, b @ BlockOp::Split { .. }) => {
            transform_splice_vs_split(a, b, a_first)
        }
        (a @ BlockOp::Split { .. }, b @ BlockOp::Splice { .. }) => {
            let (b_after, a_after) = transform_splice_vs_split(b, a, !a_first);
            (a_after, b_after)
        }
        (a @ BlockOp::Format { .. }, b @ BlockOp::Splice { .. }) => {
            let a_after = transform_format_vs_splice(a, &b);
            (a_after, vec![b])
        }
        (a @ BlockOp::Splice { .. }, b @ BlockOp::Format { .. }) => {
            let b_after = transform_format_vs_splice(b, &a);
            (vec![a], b_after)
        }
        (a @ BlockOp::Format { .. }, b @ BlockOp::Split { .. }) => {
            let a_after = transform_format_vs_split(a, &b);
            (a_after, vec![b])
        }
        (a @ BlockOp::Split { .. }, b @ BlockOp::Format { .. }) => {
            let b_after = transform_format_vs_split(b, &a);
            (vec![a], b_after)
        }
        (
            BlockOp::Split {
                block_id: mut a_bid,
                at: mut a_at,
                new_id: a_new,
                new_type: a_nt,
                parent_id: a_p,
                index: a_idx,
            },
            BlockOp::Split {
                block_id: mut b_bid,
                at: mut b_at,
                new_id: b_new,
                new_type: b_nt,
                parent_id: b_p,
                index: b_idx,
            },
        ) => {
            if a_bid == b_bid {
                if a_at == b_at {
                    return (Vec::new(), Vec::new());
                }
                if a_at < b_at {
                    b_bid = a_new.clone();
                    b_at -= a_at;
                } else {
                    a_bid = b_new.clone();
                    a_at -= b_at;
                }
            }
            (
                vec![BlockOp::Split {
                    block_id: a_bid,
                    at: a_at,
                    new_id: a_new,
                    new_type: a_nt,
                    parent_id: a_p,
                    index: a_idx,
                }],
                vec![BlockOp::Split {
                    block_id: b_bid,
                    at: b_at,
                    new_id: b_new,
                    new_type: b_nt,
                    parent_id: b_p,
                    index: b_idx,
                }],
            )
        }
        (a, BlockOp::Join(b)) => transform_op_vs_join(a, b),
        (BlockOp::Join(a), b) => {
            let (b_after, a_after) = transform_op_vs_join(b, a);
            (a_after, b_after)
        }
        (
            BlockOp::Insert {
                parent_id: a_p,
                index: mut a_idx,
                block: a_blk,
            },
            BlockOp::Insert {
                parent_id: b_p,
                index: mut b_idx,
                block: b_blk,
            },
        ) => {
            if a_p == b_p {
                if a_idx < b_idx || (a_idx == b_idx && a_first) {
                    b_idx += 1;
                } else {
                    a_idx += 1;
                }
            }
            (
                vec![BlockOp::Insert {
                    parent_id: a_p,
                    index: a_idx,
                    block: a_blk,
                }],
                vec![BlockOp::Insert {
                    parent_id: b_p,
                    index: b_idx,
                    block: b_blk,
                }],
            )
        }
        (a @ BlockOp::SetAttr { .. }, b @ BlockOp::SetAttr { .. })
            if matches!(
                (&a, &b),
                (
                    BlockOp::SetAttr {
                        block_id: a_bid,
                        key: a_k,
                        ..
                    },
                    BlockOp::SetAttr {
                        block_id: b_bid,
                        key: b_k,
                        ..
                    },
                ) if a_bid == b_bid && a_k == b_k
            ) =>
        {
            if a_first {
                (vec![a], Vec::new())
            } else {
                (Vec::new(), vec![b])
            }
        }
        (a @ BlockOp::Move { .. }, b @ BlockOp::Move { .. })
            if matches!(
                (&a, &b),
                (
                    BlockOp::Move { block_id: a_bid, .. },
                    BlockOp::Move { block_id: b_bid, .. },
                ) if a_bid == b_bid
            ) =>
        {
            if a_first {
                (vec![move_from(a, &b)], Vec::new())
            } else {
                (Vec::new(), vec![move_from(b, &a)])
            }
        }
        (a, b) => {
            let a_after = adjust_sibling_index(a.clone(), &b, a_first);
            let b_after = adjust_sibling_index(b, &a, !a_first);
            (vec![a_after], vec![b_after])
        }
    }
}

fn id_in_deleted(id: &str, root_id: &str, deleted: &[String]) -> bool {
    !id.is_empty() && (id == root_id || deleted.iter().any(|d| d == id))
}

fn is_inline_op_on(op: &BlockOp, target_id: &str) -> bool {
    match op {
        BlockOp::Splice { block_id, .. }
        | BlockOp::Format { block_id, .. }
        | BlockOp::Split { block_id, .. } => block_id == target_id,
        _ => false,
    }
}

fn supports_inline_text_block_type(t: &str) -> bool {
    matches!(
        t,
        "p" | "h1"
            | "h2"
            | "h3"
            | "li"
            | "todo"
            | "toggle"
            | "quote"
            | "callout"
            | "code"
            | "mermaid"
            | "td"
            | "raw_md"
    )
}

fn diff_replace_text_ops(block_id: &str, old_text: &str, new_text: &str) -> Vec<BlockOp> {
    if old_text == new_text {
        return Vec::new();
    }
    let (at, del, ins) = changed_span(old_text, new_text);
    expand_atomic_ops(&[BlockOp::Splice {
        block_id: block_id.to_owned(),
        at,
        del,
        ins: ins.to_owned(),
    }])
}

/// Where the texts differ, how many bytes the old one has there, and what the new one says.
pub fn changed_span<'a>(old_text: &str, new_text: &'a str) -> (usize, usize, &'a str) {
    let old_bytes = old_text.as_bytes();
    let new_bytes = new_text.as_bytes();
    let mut start = 0;
    while start < old_bytes.len() && start < new_bytes.len() && old_bytes[start] == new_bytes[start]
    {
        start += 1;
    }
    while start > 0 && (!old_text.is_char_boundary(start) || !new_text.is_char_boundary(start)) {
        start -= 1;
    }
    let mut old_end = old_bytes.len();
    let mut new_end = new_bytes.len();
    while old_end > start && new_end > start && old_bytes[old_end - 1] == new_bytes[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    while (old_end < old_bytes.len() && !old_text.is_char_boundary(old_end))
        || (new_end < new_bytes.len() && !new_text.is_char_boundary(new_end))
    {
        old_end += 1;
        new_end += 1;
    }
    (start, old_end - start, &new_text[start..new_end])
}

fn drop_inline_against_replace(
    inline_op: &BlockOp,
    mut repl: BlockOp,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    if let (BlockOp::Split { new_id, .. }, BlockOp::Replace { deleted_ids, .. }) =
        (inline_op, &mut repl)
        && !new_id.is_empty()
        && !deleted_ids.iter().any(|id| id == new_id)
    {
        deleted_ids.push(new_id.clone());
    }
    (Vec::new(), vec![repl])
}

fn rewritten_kid_texts(before: &[Block], after: &[Block]) -> BTreeMap<String, String> {
    let mut old = block_texts(before);
    block_texts(after)
        .into_iter()
        .filter_map(|(id, text)| Some((old.remove(&id).filter(|was| *was != text)?, id)))
        .map(|(was, id)| (id, was))
        .collect()
}

fn block_texts(blocks: &[Block]) -> BTreeMap<String, String> {
    fn walk(list: &[Block], out: &mut BTreeMap<String, String>) {
        deep(|| {
            for b in list {
                out.insert(b.id.clone(), runs_plain_text(&b.c));
                walk(&b.kids, out);
            }
        })
    }
    let mut texts = BTreeMap::new();
    walk(blocks, &mut texts);
    texts
}

fn rewritten_kids(old_text: &Option<OldText>) -> BTreeMap<String, String> {
    old_text
        .as_ref()
        .map(|old| old.rewritten_kids.clone())
        .unwrap_or_default()
}

fn with_rewritten_kids(
    old_text: &Option<OldText>,
    rewritten_kids: BTreeMap<String, String>,
) -> Option<OldText> {
    Some(OldText {
        text: old_text.as_ref().and_then(|old| old.text.clone()),
        rewritten_kids,
    })
}

fn old_kid_text(rewritten_kids: &BTreeMap<String, String>, kid: &Block) -> String {
    match rewritten_kids.get(&kid.id) {
        Some(old) => old.clone(),
        None => runs_plain_text(&kid.c),
    }
}

fn transform_op_inside_replace(
    c: &BlockOp,
    repl: &BlockOp,
    c_first: bool,
) -> Option<(Vec<BlockOp>, Vec<BlockOp>)> {
    let BlockOp::Replace {
        block_id: repl_id,
        block,
        deleted_ids,
        old_text,
    } = repl
    else {
        return None;
    };
    let keeps = |id: &str| !id.is_empty() && find_block(&block.kids, id).is_some();
    let holds = |parent_id: &str| parent_id == repl_id || keeps(parent_id);
    let mut root = block.clone();
    root.id = repl_id.clone();
    let mut blocks = vec![root];
    match c {
        BlockOp::Splice { block_id, .. }
        | BlockOp::Format { block_id, .. }
        | BlockOp::Split { block_id, .. } => {
            return keeps(block_id)
                .then(|| transform_inline_inside_replace(c, block_id, repl, c_first))
                .flatten();
        }
        BlockOp::SetAttr { block_id, .. }
        | BlockOp::Delete { block_id, .. }
        | BlockOp::Replace { block_id, .. }
            if keeps(block_id) => {}
        BlockOp::Insert { parent_id, .. } if holds(parent_id) => {}
        BlockOp::Move {
            block_id,
            parent_id,
            ..
        } if keeps(block_id) => {
            if !holds(parent_id) {
                return transform_move_out_of_replace(c, block_id, repl);
            }
        }
        BlockOp::Join(join) if keeps(&join.target_id) && join.source_id != *repl_id => {
            if !keeps(&join.source_id) {
                blocks.push(join.source.clone());
            }
        }
        _ => return None,
    }
    let before = Doc {
        v: SCHEMA_VERSION,
        page: None,
        blocks,
        extra: Map::new(),
    };
    let (mut after, mut committed) = apply_ops(&before, std::slice::from_ref(c)).ok()?;
    let gone = |known: &[String]| -> Vec<String> {
        known
            .iter()
            .filter(|id| find_block(&after.blocks, id).is_none())
            .cloned()
            .collect()
    };
    let mut rewritten_kids = rewritten_kids(old_text);
    match (c, committed.first_mut()) {
        (
            BlockOp::Delete {
                deleted_ids: known, ..
            },
            Some(BlockOp::Delete { deleted_ids, .. }),
        ) => *deleted_ids = union_distinct_strings(deleted_ids, &gone(known)),
        (BlockOp::Join(join), Some(BlockOp::Join(done))) => {
            if !keeps(&join.source_id) {
                done.parent_id.clone_from(&join.parent_id);
                done.index = join.index;
            }
            let target = find_block(&before.blocks, &join.target_id)?;
            let source = find_block(&before.blocks, &join.source_id)?;
            let joined =
                old_kid_text(&rewritten_kids, target) + &old_kid_text(&rewritten_kids, source);
            rewritten_kids.insert(join.target_id.clone(), joined);
        }
        (
            BlockOp::Replace {
                deleted_ids: known, ..
            },
            Some(BlockOp::Replace {
                block, deleted_ids, ..
            }),
        ) => {
            *deleted_ids = union_distinct_strings(deleted_ids, &gone(known));
            rewritten_kids.extend(block_texts(std::slice::from_ref(block)));
        }
        _ => {}
    }
    let next = BlockOp::Replace {
        block_id: repl_id.clone(),
        block: after.blocks.swap_remove(0),
        deleted_ids: deleted_ids.clone(),
        old_text: with_rewritten_kids(old_text, rewritten_kids),
    };
    Some((committed, vec![next]))
}

fn transform_move_out_of_replace(
    mv: &BlockOp,
    kid_id: &str,
    repl: &BlockOp,
) -> Option<(Vec<BlockOp>, Vec<BlockOp>)> {
    let (mut mv, mut rest) = (mv.clone(), repl.clone());
    let (
        BlockOp::Move {
            from_parent_id,
            from_index,
            ..
        },
        BlockOp::Replace {
            block_id,
            block,
            deleted_ids,
            old_text,
        },
    ) = (&mut mv, &mut rest)
    else {
        return None;
    };
    let (parent_id, index) = find_slot(&block.kids, block_id, kid_id)?;
    let moved = remove_block(&mut block.kids, kid_id)?;
    (*from_parent_id, *from_index) = (parent_id, Some(index));
    let kid = BlockOp::Replace {
        block_id: moved.id.clone(),
        deleted_ids: deleted_ids.clone(),
        old_text: Some(OldText {
            text: Some(old_kid_text(&rewritten_kids(old_text), &moved)),
            rewritten_kids: rewritten_kids(old_text),
        }),
        block: moved,
    };
    Some((vec![mv], vec![rest, kid]))
}

fn move_to(block_id: &str, parent_id: &str, index: usize) -> BlockOp {
    BlockOp::Move {
        block_id: block_id.to_owned(),
        parent_id: parent_id.to_owned(),
        index,
        from_parent_id: String::new(),
        from_index: None,
    }
}

fn move_from(mut mv: BlockOp, earlier: &BlockOp) -> BlockOp {
    if let (
        BlockOp::Move {
            from_parent_id,
            from_index,
            ..
        },
        BlockOp::Move {
            parent_id, index, ..
        },
    ) = (&mut mv, earlier)
    {
        from_parent_id.clone_from(parent_id);
        *from_index = Some(*index);
    }
    mv
}

fn evacuate_move(
    block_id: &str,
    from: (&str, Option<usize>),
    otherwise: (&str, usize),
) -> (Vec<BlockOp>, BlockOp) {
    if let (from_parent_id, Some(from_index)) = from {
        return (Vec::new(), move_to(block_id, from_parent_id, from_index));
    }
    let evacuate = move_to(block_id, otherwise.0, otherwise.1);
    (vec![evacuate.clone()], evacuate)
}

fn transform_move_into_delete(mv: &BlockOp, del: &BlockOp) -> Option<(Vec<BlockOp>, Vec<BlockOp>)> {
    let (
        BlockOp::Move {
            block_id,
            parent_id,
            from_parent_id,
            from_index,
            ..
        },
        BlockOp::Delete {
            block_id: del_id,
            parent_id: del_parent,
            index: del_index,
            deleted_ids,
            ..
        },
    ) = (mv, del)
    else {
        return None;
    };
    if id_in_deleted(block_id, del_id, deleted_ids)
        || !id_in_deleted(parent_id, del_id, deleted_ids)
    {
        return None;
    }
    let (mv_after, evacuate) = evacuate_move(
        block_id,
        (from_parent_id, *from_index),
        (del_parent, *del_index),
    );
    Some((mv_after, vec![evacuate, del.clone()]))
}

fn transform_move_into_replace(
    mv: &BlockOp,
    repl: &BlockOp,
) -> Option<(Vec<BlockOp>, Vec<BlockOp>)> {
    let (
        BlockOp::Move {
            block_id,
            parent_id,
            index,
            from_parent_id,
            from_index,
        },
        BlockOp::Replace {
            block_id: repl_id,
            block,
            deleted_ids,
            ..
        },
    ) = (mv, repl)
    else {
        return None;
    };
    let kept = |id: &str| !id.is_empty() && find_block(&block.kids, id).is_some();
    let inside = |id: &str| id_in_deleted(id, repl_id, deleted_ids) || kept(id);
    if !inside(parent_id) || inside(block_id) {
        return None;
    }
    let parent = if parent_id == repl_id {
        Some(block)
    } else {
        find_block(&block.kids, parent_id)
    };
    if parent.is_none_or(|p| validate_child_placement(&p.t, "p").is_err()) {
        let (mv_after, move_back) =
            evacuate_move(block_id, (from_parent_id, *from_index), ("", DOCUMENT_END));
        return Some((mv_after, vec![move_back, repl.clone()]));
    }
    let step_aside = move_to(block_id, "", DOCUMENT_END);
    let put_back = move_to(block_id, parent_id, *index);
    Some((vec![mv.clone()], vec![step_aside, repl.clone(), put_back]))
}

fn transform_move_vs_split(mv: &BlockOp, split: &BlockOp) -> Option<(Vec<BlockOp>, BlockOp)> {
    let (
        BlockOp::Move {
            block_id,
            parent_id,
            index,
            ..
        },
        BlockOp::Split {
            block_id: split_id,
            at,
            new_id,
            new_type,
            parent_id: split_parent,
            index: split_index,
        },
    ) = (mv, split)
    else {
        return None;
    };
    if block_id != split_id {
        return None;
    }
    let right = BlockOp::Move {
        block_id: new_id.clone(),
        parent_id: parent_id.clone(),
        index: index + 1,
        from_parent_id: split_parent.clone(),
        from_index: Some(*split_index),
    };
    let split_after = BlockOp::Split {
        block_id: split_id.clone(),
        at: *at,
        new_id: new_id.clone(),
        new_type: new_type.clone(),
        parent_id: parent_id.clone(),
        index: index + 1,
    };
    let halves = vec![adjust_sibling_index(mv.clone(), split, false), right];
    Some((halves, split_after))
}

fn transform_inline_inside_replace(
    c: &BlockOp,
    kid_id: &str,
    repl: &BlockOp,
    c_first: bool,
) -> Option<(Vec<BlockOp>, Vec<BlockOp>)> {
    let mut next = repl.clone();
    let BlockOp::Replace {
        block,
        deleted_ids,
        old_text,
        ..
    } = &mut next
    else {
        return None;
    };
    let (parent_id, index) = find_slot(&block.kids, "", kid_id)?;
    let siblings = if parent_id.is_empty() {
        &mut *block.kids
    } else {
        &mut *find_block_mut(&mut block.kids, &parent_id)?.kids
    };
    let kid = siblings[index].clone();
    let mut rewritten_kids = rewritten_kids(old_text);
    let kid_repl = BlockOp::Replace {
        block_id: kid.id.clone(),
        deleted_ids: deleted_ids.clone(),
        old_text: Some(OldText {
            text: Some(old_kid_text(&rewritten_kids, &kid)),
            rewritten_kids: BTreeMap::new(),
        }),
        block: kid,
    };
    let (c_after, kid_after) = transform_inline_vs_replace(c.clone(), kid_repl, c_first);
    for op in kid_after {
        let BlockOp::Replace {
            block_id,
            block: rewritten,
            deleted_ids: removed,
            old_text: Some(OldText {
                text: Some(old), ..
            }),
        } = op
        else {
            continue;
        };
        if block_id == kid_id {
            siblings[index] = rewritten;
            *deleted_ids = removed;
        } else {
            siblings.insert(index + 1, rewritten);
        }
        rewritten_kids.insert(block_id, old);
    }
    *old_text = with_rewritten_kids(old_text, rewritten_kids);
    Some((c_after, vec![next]))
}

fn transform_inline_vs_replace(
    inline_op: BlockOp,
    repl: BlockOp,
    inline_first: bool,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    let BlockOp::Replace {
        ref block_id,
        ref block,
        ref deleted_ids,
        ref old_text,
    } = repl
    else {
        unreachable!()
    };
    let Some(OldText {
        text: Some(old_text),
        rewritten_kids,
    }) = old_text
    else {
        return drop_inline_against_replace(&inline_op, repl);
    };
    match &inline_op {
        BlockOp::Splice { at, del, .. } => {
            let end = at.saturating_add(*del);
            if !old_text.is_char_boundary(*at) || !old_text.is_char_boundary(end) {
                return (Vec::new(), vec![repl]);
            }
        }
        BlockOp::Format { start, end, .. } => {
            if *end < *start
                || *end > old_text.len()
                || !old_text.is_char_boundary(*start)
                || !old_text.is_char_boundary(*end)
            {
                return (Vec::new(), vec![repl]);
            }
        }
        BlockOp::Split { at, .. } => {
            if *at > old_text.len() || !old_text.is_char_boundary(*at) {
                return drop_inline_against_replace(&inline_op, repl);
            }
        }
        _ => return (Vec::new(), vec![repl]),
    }

    let new_text = runs_plain_text(&block.c);
    let diff_ops = diff_replace_text_ops(block_id, old_text, &new_text);
    let (mut rebased_inline, _) = transform_op_seq(vec![inline_op.clone()], diff_ops, inline_first);
    if !supports_inline_text_block_type(&block.t) {
        rebased_inline.clear();
        if let mut split @ BlockOp::Split { .. } = inline_op.clone() {
            if let BlockOp::Split { at, .. } = &mut split {
                *at = new_text.len();
            }
            rebased_inline.push(split);
        }
    }
    let replaced = |text: String| {
        Some(OldText {
            text: Some(text),
            rewritten_kids: rewritten_kids.clone(),
        })
    };

    match inline_op {
        BlockOp::Splice { at, del, ins, .. } => {
            let mut next_block = block.clone();
            for sp in &rebased_inline {
                if let BlockOp::Splice {
                    at: s_at,
                    del: s_del,
                    ins: s_ins,
                    ..
                } = sp
                {
                    let Ok(next_runs) = apply_splice_to_runs(&next_block.c, *s_at, *s_del, s_ins)
                    else {
                        return (Vec::new(), vec![repl]);
                    };
                    next_block.c = next_runs;
                }
            }
            let mut next_old = String::with_capacity(old_text.len() - del + ins.len());
            next_old.push_str(&old_text[..at]);
            next_old.push_str(&ins);
            next_old.push_str(&old_text[at + del..]);
            (
                rebased_inline,
                vec![BlockOp::Replace {
                    block_id: block_id.clone(),
                    block: next_block,
                    deleted_ids: deleted_ids.clone(),
                    old_text: replaced(next_old),
                }],
            )
        }
        BlockOp::Format { .. } => {
            let mut next_block = block.clone();
            for fm in &rebased_inline {
                if let BlockOp::Format {
                    start,
                    end,
                    mark,
                    add,
                    ..
                } = fm
                {
                    let Ok(next_runs) =
                        apply_format_to_runs(&next_block.c, *start, *end, mark, *add)
                    else {
                        return (Vec::new(), vec![repl]);
                    };
                    next_block.c = next_runs;
                }
            }
            (
                rebased_inline,
                vec![BlockOp::Replace {
                    block_id: block_id.clone(),
                    block: next_block,
                    deleted_ids: deleted_ids.clone(),
                    old_text: replaced(old_text.clone()),
                }],
            )
        }
        BlockOp::Split {
            at,
            new_id: ref orig_new_id,
            ..
        } => {
            let split_stub = BlockOp::Split {
                block_id: block_id.clone(),
                at,
                new_id: orig_new_id.clone(),
                new_type: String::new(),
                parent_id: String::new(),
                index: 0,
            };
            let [
                BlockOp::Split {
                    at: new_at,
                    new_id,
                    new_type,
                    ..
                },
            ] = rebased_inline.as_slice()
            else {
                return drop_inline_against_replace(&split_stub, repl);
            };
            let Ok((left_runs, right_runs)) = split_runs_at(&block.c, *new_at) else {
                return drop_inline_against_replace(&split_stub, repl);
            };
            let mut left_block = block.clone();
            left_block.c = left_runs;
            let resolved_type = if !new_type.is_empty() {
                new_type.clone()
            } else if left_block.t == "li" || left_block.t == "todo" {
                left_block.t.clone()
            } else {
                "p".to_owned()
            };
            let mut right_attrs = Map::new();
            if resolved_type == "todo" {
                right_attrs.insert("checked".to_owned(), json!(false));
            }
            let right_block = Block {
                id: new_id.clone(),
                t: resolved_type,
                attrs: right_attrs,
                c: right_runs,
                kids: Nested::new(),
                extra: Map::new(),
            };
            let old_left = old_text[..at].to_owned();
            let old_right = old_text[at..].to_owned();
            let left_repl = BlockOp::Replace {
                block_id: block_id.clone(),
                block: left_block,
                deleted_ids: deleted_ids.clone(),
                old_text: replaced(old_left),
            };
            let right_repl = BlockOp::Replace {
                block_id: new_id.clone(),
                block: right_block,
                deleted_ids: Vec::new(),
                old_text: Some(OldText {
                    text: Some(old_right),
                    rewritten_kids: BTreeMap::new(),
                }),
            };
            (rebased_inline, vec![right_repl, left_repl])
        }
        _ => (Vec::new(), vec![repl]),
    }
}

fn op_targets_any(op: &BlockOp, root_id: &str, deleted: &[String]) -> bool {
    op_targets_block(op, root_id) || op_targets_list(op, deleted)
}

fn op_targets_list(op: &BlockOp, ids: &[String]) -> bool {
    ids.iter().any(|id| op_targets_block(op, id))
}

fn op_targets_block(op: &BlockOp, block_id: &str) -> bool {
    if block_id.is_empty() {
        return false;
    }
    match op {
        BlockOp::Insert { parent_id, .. } => parent_id == block_id,
        BlockOp::SetAttr { block_id: id, .. }
        | BlockOp::Replace { block_id: id, .. }
        | BlockOp::Splice { block_id: id, .. }
        | BlockOp::Format { block_id: id, .. } => id == block_id,
        BlockOp::Delete {
            block_id: id,
            parent_id,
            ..
        }
        | BlockOp::Move {
            block_id: id,
            parent_id,
            ..
        }
        | BlockOp::Split {
            block_id: id,
            parent_id,
            ..
        } => id == block_id || parent_id == block_id,
        BlockOp::Join(join) => [&join.target_id, &join.source_id, &join.parent_id]
            .iter()
            .any(|id| *id == block_id),
    }
}

fn splices_to_ops(block_id: &str, parts: Vec<TextSplice>) -> Vec<BlockOp> {
    parts
        .into_iter()
        .filter(|p| p.del > 0 || !p.ins.is_empty())
        .map(|p| BlockOp::Splice {
            block_id: block_id.to_owned(),
            at: p.at,
            del: p.del,
            ins: p.ins,
        })
        .collect()
}

fn transform_splice_vs_split(
    sp: BlockOp,
    split: BlockOp,
    splice_first: bool,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    let (
        BlockOp::Splice {
            block_id: sp_bid,
            at: sp_at,
            del: sp_del,
            ins: sp_ins,
        },
        BlockOp::Split {
            block_id: s_bid,
            at: mut s_at,
            new_id: s_new,
            new_type: s_nt,
            parent_id: s_p,
            index: s_idx,
        },
    ) = (sp, split)
    else {
        unreachable!()
    };

    if sp_bid != s_bid {
        return (
            vec![BlockOp::Splice {
                block_id: sp_bid,
                at: sp_at,
                del: sp_del,
                ins: sp_ins,
            }],
            vec![BlockOp::Split {
                block_id: s_bid,
                at: s_at,
                new_id: s_new,
                new_type: s_nt,
                parent_id: s_p,
                index: s_idx,
            }],
        );
    }

    if sp_del == 0 {
        if sp_at < s_at || (sp_at == s_at && splice_first) {
            s_at += sp_ins.len();
            return (
                vec![BlockOp::Splice {
                    block_id: sp_bid,
                    at: sp_at,
                    del: 0,
                    ins: sp_ins,
                }],
                vec![BlockOp::Split {
                    block_id: s_bid,
                    at: s_at,
                    new_id: s_new,
                    new_type: s_nt,
                    parent_id: s_p,
                    index: s_idx,
                }],
            );
        }
        return (
            vec![BlockOp::Splice {
                block_id: s_new.clone(),
                at: sp_at - s_at,
                del: 0,
                ins: sp_ins,
            }],
            vec![BlockOp::Split {
                block_id: s_bid,
                at: s_at,
                new_id: s_new,
                new_type: s_nt,
                parent_id: s_p,
                index: s_idx,
            }],
        );
    }

    if sp_at + sp_del <= s_at {
        s_at -= sp_del;
        return (
            vec![BlockOp::Splice {
                block_id: sp_bid,
                at: sp_at,
                del: sp_del,
                ins: sp_ins,
            }],
            vec![BlockOp::Split {
                block_id: s_bid,
                at: s_at,
                new_id: s_new,
                new_type: s_nt,
                parent_id: s_p,
                index: s_idx,
            }],
        );
    }

    if sp_at >= s_at {
        return (
            vec![BlockOp::Splice {
                block_id: s_new.clone(),
                at: sp_at - s_at,
                del: sp_del,
                ins: sp_ins,
            }],
            vec![BlockOp::Split {
                block_id: s_bid,
                at: s_at,
                new_id: s_new,
                new_type: s_nt,
                parent_id: s_p,
                index: s_idx,
            }],
        );
    }

    let left_del = s_at - sp_at;
    let right_del = sp_at + sp_del - s_at;
    let mut sp_after = Vec::new();
    if left_del > 0 {
        sp_after.push(BlockOp::Splice {
            block_id: sp_bid,
            at: sp_at,
            del: left_del,
            ins: String::new(),
        });
    }
    if right_del > 0 {
        sp_after.push(BlockOp::Splice {
            block_id: s_new.clone(),
            at: 0,
            del: right_del,
            ins: String::new(),
        });
    }
    (
        sp_after,
        vec![BlockOp::Split {
            block_id: s_bid,
            at: sp_at,
            new_id: s_new,
            new_type: s_nt,
            parent_id: s_p,
            index: s_idx,
        }],
    )
}

fn transform_format_vs_splice(f: BlockOp, s: &BlockOp) -> Vec<BlockOp> {
    let (
        BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        },
        BlockOp::Splice {
            block_id: s_bid,
            at: s_at,
            del: s_del,
            ins: s_ins,
        },
    ) = (f, s)
    else {
        unreachable!()
    };
    if block_id != *s_bid {
        return vec![BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        }];
    }
    let next_start = transform_offset_through_splice(start, *s_at, *s_del, s_ins, false);
    let next_end = transform_offset_through_splice(end, *s_at, *s_del, s_ins, false);
    if next_end <= next_start {
        return Vec::new();
    }
    vec![BlockOp::Format {
        block_id,
        start: next_start,
        end: next_end,
        mark,
        add,
    }]
}

fn transform_format_vs_split(f: BlockOp, split: &BlockOp) -> Vec<BlockOp> {
    let (
        BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        },
        BlockOp::Split {
            block_id: s_bid,
            at: s_at,
            new_id: s_new,
            ..
        },
    ) = (f, split)
    else {
        unreachable!()
    };
    if block_id != *s_bid || end <= *s_at {
        return vec![BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        }];
    }
    if start >= *s_at {
        return vec![BlockOp::Format {
            block_id: s_new.clone(),
            start: start - *s_at,
            end: end - *s_at,
            mark,
            add,
        }];
    }
    vec![
        BlockOp::Format {
            block_id,
            start,
            end: *s_at,
            mark: mark.clone(),
            add,
        },
        BlockOp::Format {
            block_id: s_new.clone(),
            start: 0,
            end: end - *s_at,
            mark,
            add,
        },
    ]
}

fn distinct_mark_tags(runs: &[Run]) -> Vec<String> {
    let mut tags = Vec::new();
    for r in runs {
        for m in &r.marks {
            if !m.tag.is_empty() && !tags.iter().any(|t| t == &m.tag) {
                tags.push(m.tag.clone());
            }
        }
    }
    tags.sort();
    tags
}

fn union_distinct_strings(a: &[String], b: &[String]) -> Vec<String> {
    let mut out = a.to_vec();
    for s in b {
        if !s.is_empty() && !out.iter().any(|x| x == s) {
            out.push(s.clone());
        }
    }
    out.sort();
    out
}

fn transform_op_vs_join(c: BlockOp, j: JoinOp) -> (Vec<BlockOp>, Vec<BlockOp>) {
    match c {
        BlockOp::Join(c) => (join_after_join(c.clone(), &j), join_after_join(j, &c)),
        BlockOp::Replace {
            block_id,
            block,
            deleted_ids,
            old_text,
        } if block_id == j.target_id => {
            transform_replace_vs_join_target(block, deleted_ids, old_text, j)
        }
        BlockOp::Replace {
            block_id, block, ..
        } if block_id == j.source_id => transform_replace_vs_join_source(block, j),
        BlockOp::Split { ref block_id, .. } if *block_id == j.target_id => {
            transform_split_vs_join_target(c, j)
        }
        c => {
            let join = join_after_op(j.clone(), &c);
            (transform_op_against_join(c, &j), vec![BlockOp::Join(join)])
        }
    }
}

fn removes(op: &BlockOp, id: &str) -> bool {
    match op {
        BlockOp::Delete {
            block_id,
            deleted_ids,
            split_off,
            ..
        } => id_in_deleted(id, block_id, deleted_ids) || split_off.iter().any(|new| new == id),
        BlockOp::Replace { deleted_ids, .. } => deleted_ids.iter().any(|removed| removed == id),
        _ => false,
    }
}

fn removes_one_side_of_join(removal: &BlockOp, j: &JoinOp) -> bool {
    let target = removes(removal, &j.target_id);
    let source = removes(removal, &j.source_id);
    source != target && (source || matches!(removal, BlockOp::Delete { .. }))
}

fn delete_after_dropping(mut delete: BlockOp, dropped: &BlockOp) -> BlockOp {
    if let (BlockOp::Delete { split_off, .. }, BlockOp::Split { new_id, .. }) =
        (&mut delete, dropped)
    {
        split_off.push(new_id.clone());
    }
    delete
}

fn removal_after_join(removal: BlockOp, j: &JoinOp) -> Vec<BlockOp> {
    if !removes(&removal, &j.source_id) {
        let mut out = separate_join_source(j);
        out.push(removal);
        return out;
    }
    let mut out = splice_joined_text(j, "");
    out.extend(delete_joined_kids(j));
    if !matches!(&removal, BlockOp::Delete { block_id, .. } if *block_id == j.source_id) {
        out.push(removal);
    }
    out
}

fn separate_join_source(j: &JoinOp) -> Vec<BlockOp> {
    let mut out = vec![BlockOp::Split {
        block_id: j.target_id.clone(),
        at: j.target_len,
        new_id: j.source_id.clone(),
        new_type: j.source.t.clone(),
        parent_id: String::new(),
        index: 0,
    }];
    out.extend(moves_under(&j.source.kids, &j.source_id));
    if !j.source.attrs.is_empty() || !j.source.extra.is_empty() {
        out.push(BlockOp::Replace {
            block_id: j.source_id.clone(),
            block: j.source.clone(),
            deleted_ids: Vec::new(),
            old_text: Some(OldText {
                text: Some(runs_plain_text(&j.source.c)),
                rewritten_kids: BTreeMap::new(),
            }),
        });
    }
    out.push(BlockOp::Move {
        block_id: j.source_id.clone(),
        parent_id: j.parent_id.clone(),
        index: j.index,
        from_parent_id: String::new(),
        from_index: None,
    });
    out
}

fn moves_under(kids: &[Block], parent_id: &str) -> impl Iterator<Item = BlockOp> {
    kids.iter().enumerate().map(|(index, kid)| BlockOp::Move {
        block_id: kid.id.clone(),
        parent_id: parent_id.to_owned(),
        index,
        from_parent_id: String::new(),
        from_index: None,
    })
}

fn join_holds(target_type: &str, source: &Block) -> bool {
    supports_inline_text_block_type(target_type)
        && supports_inline_text_block_type(&source.t)
        && source
            .kids
            .iter()
            .all(|kid| validate_child_placement(target_type, &kid.t).is_ok())
}

fn merge_join_source(mut target: Block, source: &Block) -> Block {
    target.c.extend(source.c.iter().cloned());
    target.c = coalesce_runs(target.c);
    target.kids.extend(source.kids.iter().cloned());
    target
}

fn join_after_join(mut c: JoinOp, j: &JoinOp) -> Vec<BlockOp> {
    if c.source_id == j.source_id {
        return Vec::new();
    }
    if c.target_id == j.source_id {
        c.target_id = j.target_id.clone();
        c.target_type = j.target_type.clone();
        c.target_len += j.target_len;
        c.target_kids_len += j.target_kids_len;
        c.target_mark_tags = union_distinct_strings(&c.target_mark_tags, &j.target_mark_tags);
    }
    c.source = if c.source_id == j.target_id {
        merge_join_source(c.source, &j.source)
    } else {
        source_after_op(c.source, &BlockOp::Join(j.clone()))
    };
    insertion_against_join(&mut c.parent_id, &mut c.index, j);
    vec![BlockOp::Join(c)]
}

fn transform_replace_vs_join_target(
    block: Block,
    mut deleted_ids: Vec<String>,
    old_text: Option<OldText>,
    mut j: JoinOp,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    let block_id = j.target_id.clone();
    let old_text = old_text.map(|old| OldText {
        text: old.text.map(|text| text + &runs_plain_text(&j.source.c)),
        ..old
    });
    if !join_holds(&block.t, &j.source) {
        if holds_nothing(&j.source) {
            let replace = BlockOp::Replace {
                block_id,
                block,
                deleted_ids,
                old_text,
            };
            let delete = BlockOp::Delete {
                block_id: j.source_id.clone(),
                parent_id: j.parent_id,
                index: j.index,
                deleted_ids: vec![j.source_id],
                split_off: Vec::new(),
            };
            return (vec![replace], vec![delete]);
        }
        deleted_ids.extend(collect_ordered_ids(&j.source.kids));
        let source = j.source.clone();
        return (
            vec![
                BlockOp::Replace {
                    block_id,
                    block,
                    deleted_ids,
                    old_text,
                },
                insert_join_source(&j, source),
            ],
            Vec::new(),
        );
    }
    j.target_type = block.t.clone();
    j.target_len = runs_plain_text(&block.c).len();
    j.target_mark_tags = distinct_mark_tags(&block.c);
    j.target_kids_len = block.kids.len();
    (
        vec![BlockOp::Replace {
            block_id,
            block: merge_join_source(block, &j.source),
            deleted_ids,
            old_text,
        }],
        vec![BlockOp::Join(j)],
    )
}

fn transform_replace_vs_join_source(
    mut source: Block,
    mut j: JoinOp,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    source.id = j.source_id.clone();
    if !join_holds(&j.target_type, &source) {
        let mut out = splice_joined_text(&j, "");
        out.extend(delete_joined_kids(&j));
        out.push(insert_join_source(&j, source));
        return (out, Vec::new());
    }
    let mut out = rewrite_joined_runs(&j, &source.c);
    if j.source.kids != source.kids {
        out.extend(delete_joined_kids(&j));
        for (i, kid) in source.kids.iter().enumerate() {
            out.push(BlockOp::Insert {
                parent_id: j.target_id.clone(),
                index: j.target_kids_len + i,
                block: kid.clone(),
            });
        }
    }
    j.source = source;
    (out, vec![BlockOp::Join(j)])
}

fn holds_nothing(b: &Block) -> bool {
    supports_inline_text_block_type(&b.t) && runs_plain_text(&b.c).is_empty() && b.kids.is_empty()
}

fn insert_join_source(j: &JoinOp, source: Block) -> BlockOp {
    BlockOp::Insert {
        parent_id: j.parent_id.clone(),
        index: j.index,
        block: source,
    }
}

fn splice_joined_text(j: &JoinOp, new_text: &str) -> Vec<BlockOp> {
    let mut out = diff_replace_text_ops(&j.target_id, &runs_plain_text(&j.source.c), new_text);
    for op in &mut out {
        if let BlockOp::Splice { at, .. } = op {
            *at += j.target_len;
        }
    }
    out
}

fn delete_joined_kids(j: &JoinOp) -> Vec<BlockOp> {
    j.source
        .kids
        .iter()
        .map(|kid| BlockOp::Delete {
            block_id: kid.id.clone(),
            parent_id: j.target_id.clone(),
            index: j.target_kids_len,
            deleted_ids: collect_ordered_ids(std::slice::from_ref(kid)),
            split_off: Vec::new(),
        })
        .collect()
}

fn rewrite_joined_runs(j: &JoinOp, runs: &[Run]) -> Vec<BlockOp> {
    if j.source.c == runs {
        return Vec::new();
    }
    let new_text = runs_plain_text(runs);
    let mut out = splice_joined_text(j, &new_text);
    if new_text.is_empty() {
        return out;
    }
    for tag in union_distinct_strings(&distinct_mark_tags(&j.source.c), &j.target_mark_tags) {
        out.push(BlockOp::Format {
            block_id: j.target_id.clone(),
            start: j.target_len,
            end: j.target_len + new_text.len(),
            mark: Mark {
                tag,
                args: Vec::new(),
            },
            add: false,
        });
    }
    let mut at = j.target_len;
    for run in runs {
        for mark in &run.marks {
            out.push(BlockOp::Format {
                block_id: j.target_id.clone(),
                start: at,
                end: at + run.text.len(),
                mark: mark.clone(),
                add: true,
            });
        }
        at += run.text.len();
    }
    out
}

fn transform_split_vs_join_target(split: BlockOp, mut j: JoinOp) -> (Vec<BlockOp>, Vec<BlockOp>) {
    let BlockOp::Split {
        at,
        new_id,
        new_type,
        ..
    } = &split
    else {
        unreachable!()
    };
    j.index = shifted_index(&j.parent_id, j.index, &split, false);
    j.target_id = new_id.clone();
    j.target_type = new_type.clone();
    j.target_len = j.target_len.saturating_sub(*at);
    j.target_kids_len = 0;
    let out = std::iter::once(split.clone())
        .chain(moves_under(&j.source.kids, &j.target_id))
        .collect();
    (out, vec![BlockOp::Join(j)])
}

fn join_after_op(mut j: JoinOp, c: &BlockOp) -> JoinOp {
    j.index = shifted_index(&j.parent_id, j.index, c, false);
    match c {
        BlockOp::Splice {
            block_id, del, ins, ..
        } if *block_id == j.target_id => {
            j.target_len = (j.target_len + ins.len()).saturating_sub(*del);
        }
        BlockOp::Format {
            block_id,
            mark,
            add: true,
            ..
        } if *block_id == j.target_id => {
            j.target_mark_tags =
                union_distinct_strings(&j.target_mark_tags, std::slice::from_ref(&mark.tag));
        }
        BlockOp::Insert { parent_id, .. } if *parent_id == j.target_id => j.target_kids_len += 1,
        BlockOp::Delete { parent_id, .. } if *parent_id == j.target_id => {
            j.target_kids_len = j.target_kids_len.saturating_sub(1);
        }
        BlockOp::Move {
            block_id,
            parent_id,
            index,
            from_parent_id,
            ..
        } => {
            if *from_parent_id == j.target_id {
                j.target_kids_len = j.target_kids_len.saturating_sub(1);
            }
            if *parent_id == j.target_id {
                j.target_kids_len += 1;
            }
            if *block_id == j.source_id {
                j.parent_id = parent_id.clone();
                j.index = *index;
                return j;
            }
        }
        _ => {}
    }
    j.source = source_after_op(j.source, c);
    j
}

fn source_after_op(source: Block, c: &BlockOp) -> Block {
    let subtree = std::slice::from_ref(&source);
    let touches = |id: &str| !id.is_empty() && find_block(subtree, id).is_some();
    let (block_id, parent_id) = match c {
        BlockOp::Insert { parent_id, .. } => ("", parent_id.as_str()),
        BlockOp::Move {
            block_id,
            parent_id,
            ..
        } => (block_id.as_str(), parent_id.as_str()),
        BlockOp::Delete { block_id, .. }
        | BlockOp::SetAttr { block_id, .. }
        | BlockOp::Replace { block_id, .. }
        | BlockOp::Splice { block_id, .. }
        | BlockOp::Format { block_id, .. }
        | BlockOp::Split { block_id, .. } => (block_id.as_str(), ""),
        BlockOp::Join(join) => (join.target_id.as_str(), ""),
    };
    if !touches(block_id) && !touches(parent_id) {
        return source;
    }
    let mut doc = Doc {
        v: SCHEMA_VERSION,
        page: None,
        blocks: vec![source.clone()],
        extra: Map::new(),
    };
    if matches!(c, BlockOp::Move { .. }) && !touches(parent_id) {
        remove_block(&mut doc.blocks, block_id);
    } else if let Ok((next, _)) = apply_ops(&doc, std::slice::from_ref(c)) {
        doc = next;
    }
    find_block(&doc.blocks, &source.id)
        .cloned()
        .unwrap_or(source)
}

fn transform_op_against_join(mut c: BlockOp, j: &JoinOp) -> Vec<BlockOp> {
    match &mut c {
        BlockOp::Splice { block_id, at, .. } | BlockOp::Split { block_id, at, .. }
            if *block_id == j.source_id =>
        {
            block_id.clone_from(&j.target_id);
            *at += j.target_len;
        }
        BlockOp::Format {
            block_id,
            start,
            end,
            ..
        } if *block_id == j.source_id => {
            block_id.clone_from(&j.target_id);
            *start += j.target_len;
            *end += j.target_len;
        }
        BlockOp::Delete { block_id, .. }
        | BlockOp::SetAttr { block_id, .. }
        | BlockOp::Move { block_id, .. }
            if *block_id == j.source_id =>
        {
            return Vec::new();
        }
        BlockOp::Insert {
            parent_id, index, ..
        }
        | BlockOp::Move {
            parent_id, index, ..
        } => insertion_against_join(parent_id, index, j),
        _ => {}
    }
    vec![c]
}

fn insertion_against_join(parent_id: &mut String, index: &mut usize, j: &JoinOp) {
    if *parent_id == j.source_id {
        parent_id.clone_from(&j.target_id);
        *index += j.target_kids_len;
    } else if *parent_id == j.parent_id && j.index < *index {
        *index -= 1;
    }
}

fn adjust_sibling_index(c: BlockOp, s: &BlockOp, c_first: bool) -> BlockOp {
    match c {
        BlockOp::Insert {
            parent_id,
            mut index,
            block,
        } => {
            index = shifted_index(&parent_id, index, s, c_first);
            BlockOp::Insert {
                parent_id,
                index,
                block,
            }
        }
        BlockOp::Move {
            block_id,
            parent_id,
            mut index,
            from_parent_id,
            from_index,
        } => {
            index = shifted_index(&parent_id, index, s, c_first);
            BlockOp::Move {
                block_id,
                parent_id,
                index,
                from_parent_id,
                from_index,
            }
        }
        other => other,
    }
}

fn shifted_index(parent_id: &str, index: usize, s: &BlockOp, c_first: bool) -> usize {
    match s {
        BlockOp::Insert {
            parent_id: s_p,
            index: s_idx,
            ..
        } if s_p == parent_id && (*s_idx < index || (*s_idx == index && !c_first)) => index + 1,
        BlockOp::Split {
            parent_id: s_p,
            index: s_idx,
            ..
        } if s_p == parent_id && *s_idx <= index => index + 1,
        BlockOp::Delete {
            parent_id: s_p,
            index: s_idx,
            ..
        } if s_p == parent_id && *s_idx < index => index - 1,
        _ => index,
    }
}

#[derive(Clone, Debug)]
struct TextSplice {
    at: usize,
    del: usize,
    ins: String,
}

fn transform_splice_pair(
    a: TextSplice,
    b: TextSplice,
    a_first: bool,
) -> (Vec<TextSplice>, Vec<TextSplice>) {
    if a.del > 0 && b.del > 0 {
        (after_delete(&a, &b), after_delete(&b, &a))
    } else if a.del > 0 {
        (
            around_insert(&a, &b),
            vec![TextSplice {
                at: through_delete(b.at, &a),
                del: 0,
                ins: b.ins,
            }],
        )
    } else if b.del > 0 {
        let b_after = around_insert(&b, &a);
        (
            vec![TextSplice {
                at: through_delete(a.at, &b),
                del: 0,
                ins: a.ins,
            }],
            b_after,
        )
    } else if a.at < b.at || (a.at == b.at && a_first) {
        let b_next = TextSplice {
            at: b.at + a.ins.len(),
            del: 0,
            ins: b.ins,
        };
        (vec![a], vec![b_next])
    } else {
        let a_next = TextSplice {
            at: a.at + b.ins.len(),
            del: 0,
            ins: a.ins,
        };
        (vec![a_next], vec![b])
    }
}

fn through_delete(at: usize, d: &TextSplice) -> usize {
    if at <= d.at {
        at
    } else if at < d.at + d.del {
        d.at
    } else {
        at - d.del
    }
}

fn after_delete(a: &TextSplice, d: &TextSplice) -> Vec<TextSplice> {
    let start = through_delete(a.at, d);
    let end = through_delete(a.at + a.del, d);
    if end == start {
        Vec::new()
    } else {
        vec![TextSplice {
            at: start,
            del: end - start,
            ins: String::new(),
        }]
    }
}

fn around_insert(d: &TextSplice, ins: &TextSplice) -> Vec<TextSplice> {
    let n = ins.ins.len();
    if ins.at <= d.at {
        vec![TextSplice {
            at: d.at + n,
            del: d.del,
            ins: String::new(),
        }]
    } else if ins.at >= d.at + d.del {
        vec![d.clone()]
    } else {
        vec![
            TextSplice {
                at: d.at,
                del: ins.at - d.at,
                ins: String::new(),
            },
            TextSplice {
                at: d.at + n,
                del: d.at + d.del - ins.at,
                ins: String::new(),
            },
        ]
    }
}

fn transform_offset_through_splice(
    mut pos: usize,
    at: usize,
    del: usize,
    ins: &str,
    stick_right: bool,
) -> usize {
    if del > 0 {
        pos = through_delete(
            pos,
            &TextSplice {
                at,
                del,
                ins: String::new(),
            },
        );
    }
    if !ins.is_empty() && (at < pos || (at == pos && !stick_right)) {
        pos += ins.len();
    }
    pos
}

fn runs_plain_text(runs: &[Run]) -> String {
    let mut out = String::new();
    for r in runs {
        out.push_str(&r.text);
    }
    out
}

fn check_span(name: &str, text: &str, start: usize, end: usize) -> Result<(), OpError> {
    if start > end || end > text.len() {
        return Err(OpError::invalid(format_args!(
            "{name} [{start},{end}) out of range for len {}",
            text.len()
        )));
    }
    if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
        return Err(OpError::invalid(format_args!(
            "{name} [{start},{end}) splits UTF-8 rune"
        )));
    }
    Ok(())
}

fn apply_splice_to_runs(
    runs: &[Run],
    at: usize,
    del: usize,
    ins: &str,
) -> Result<Vec<Run>, OpError> {
    let plain = runs_plain_text(runs);
    let end = at.saturating_add(del);
    check_span("splice", &plain, at, end)?;
    if del == 0 && ins.is_empty() {
        return Ok(runs.to_vec());
    }
    let inherit = if !ins.is_empty() && at > 0 {
        marks_at_byte(runs, at - 1)
    } else {
        Vec::new()
    };

    let mut out = Vec::new();
    let mut offset = 0;
    let mut inserted = false;
    for r in runs {
        let r_start = offset;
        let r_end = offset + r.text.len();
        offset = r_end;

        if r_end <= at {
            out.push(r.clone());
            continue;
        }
        if r_start >= at + del {
            if !inserted && !ins.is_empty() {
                out.push(Run {
                    text: ins.to_owned(),
                    marks: inherit.clone(),
                });
                inserted = true;
            }
            out.push(r.clone());
            continue;
        }
        if r_start < at {
            out.push(Run {
                text: r.text[..at - r_start].to_owned(),
                marks: r.marks.clone(),
            });
        }
        if !inserted && !ins.is_empty() {
            out.push(Run {
                text: ins.to_owned(),
                marks: inherit.clone(),
            });
            inserted = true;
        }
        if r_end > at + del {
            out.push(Run {
                text: r.text[at + del - r_start..].to_owned(),
                marks: r.marks.clone(),
            });
        }
    }
    if !inserted && !ins.is_empty() {
        out.push(Run {
            text: ins.to_owned(),
            marks: inherit,
        });
    }
    Ok(coalesce_runs(out))
}

fn marks_at_byte(runs: &[Run], pos: usize) -> Vec<Mark> {
    let mut offset = 0;
    for r in runs {
        if pos >= offset && pos < offset + r.text.len() {
            return r.marks.clone();
        }
        offset += r.text.len();
    }
    Vec::new()
}

fn apply_format_to_runs(
    runs: &[Run],
    start: usize,
    end: usize,
    mark: &Mark,
    add: bool,
) -> Result<Vec<Run>, OpError> {
    check_span("format", &runs_plain_text(runs), start, end)?;
    if start == end {
        return Ok(runs.to_vec());
    }
    let mut out = Vec::new();
    let mut offset = 0;
    for r in runs {
        let r_start = offset;
        let r_end = offset + r.text.len();
        offset = r_end;

        if r_end <= start || r_start >= end {
            out.push(r.clone());
            continue;
        }
        if r_start < start {
            out.push(Run {
                text: r.text[..start - r_start].to_owned(),
                marks: r.marks.clone(),
            });
        }
        let mid_start = r_start.max(start);
        let mid_end = r_end.min(end);
        out.push(Run {
            text: r.text[mid_start - r_start..mid_end - r_start].to_owned(),
            marks: mutate_marks(&r.marks, mark, add),
        });
        if r_end > end {
            out.push(Run {
                text: r.text[end - r_start..].to_owned(),
                marks: r.marks.clone(),
            });
        }
    }
    Ok(coalesce_runs(out))
}

fn mutate_marks(existing: &[Mark], mark: &Mark, add: bool) -> Vec<Mark> {
    let mut out = Vec::with_capacity(existing.len() + 1);
    let mut replaced = false;
    for m in existing {
        if m.tag == mark.tag {
            if add {
                out.push(mark.clone());
                replaced = true;
            }
            continue;
        }
        out.push(m.clone());
    }
    if add && !replaced {
        out.push(mark.clone());
    }
    out
}

fn split_runs_at(runs: &[Run], at: usize) -> Result<(Vec<Run>, Vec<Run>), OpError> {
    let plain = runs_plain_text(runs);
    if at > plain.len() {
        return Err(OpError::invalid(format_args!(
            "split offset {at} out of range for len {}",
            plain.len()
        )));
    }
    if !plain.is_char_boundary(at) {
        return Err(OpError::invalid(format_args!(
            "split offset {at} splits UTF-8 rune"
        )));
    }
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut offset = 0;
    for r in runs {
        let r_start = offset;
        let r_end = offset + r.text.len();
        offset = r_end;
        if r_end <= at {
            left.push(r.clone());
        } else if r_start >= at {
            right.push(r.clone());
        } else {
            left.push(Run {
                text: r.text[..at - r_start].to_owned(),
                marks: r.marks.clone(),
            });
            right.push(Run {
                text: r.text[at - r_start..].to_owned(),
                marks: r.marks.clone(),
            });
        }
    }
    Ok((coalesce_runs(left), coalesce_runs(right)))
}

fn validate_child_placement(parent: &str, child: &str) -> Result<(), OpError> {
    let cell_part = matches!(child, "tr" | "td" | "col");
    let refusal = match parent {
        "" if cell_part => format!("{child:?} cannot be placed at document root"),
        "table" if child != "tr" => format!("table can only contain tr children, got {child:?}"),
        "tr" if child != "td" => format!("tr can only contain td children, got {child:?}"),
        "columns" if child != "col" => {
            format!("columns can only contain col children, got {child:?}")
        }
        "td" | "divider" | "code" | "mermaid" | "image" | "raw_md" => {
            format!("{parent:?} cannot contain child blocks")
        }
        "" | "table" | "tr" | "columns" => return Ok(()),
        _ if cell_part => format!("{child:?} cannot be placed inside {parent:?}"),
        _ => return Ok(()),
    };
    Err(OpError::invalid(refusal))
}

fn validate_subtree(blk: &Block) -> Result<(), OpError> {
    deep(|| {
        for kid in &blk.kids {
            validate_child_placement(&blk.t, &kid.t)?;
            validate_subtree(kid)?;
        }
        Ok(())
    })
}

pub fn collect_ids(blocks: &[Block]) -> HashSet<String> {
    let mut ids = HashSet::new();
    fn walk(list: &[Block], out: &mut HashSet<String>) {
        deep(|| {
            for b in list {
                if !b.id.is_empty() {
                    out.insert(b.id.clone());
                }
                walk(&b.kids, out);
            }
        })
    }
    walk(blocks, &mut ids);
    ids
}

pub fn collect_ordered_ids(blocks: &[Block]) -> Vec<String> {
    let mut ids = Vec::new();
    fn walk(list: &[Block], out: &mut Vec<String>) {
        deep(|| {
            for b in list {
                if !b.id.is_empty() {
                    out.push(b.id.clone());
                }
                walk(&b.kids, out);
            }
        })
    }
    walk(blocks, &mut ids);
    ids
}

pub fn find_block<'a>(blocks: &'a [Block], id: &str) -> Option<&'a Block> {
    deep(|| {
        for b in blocks {
            if b.id == id {
                return Some(b);
            }
            if let Some(found) = find_block(&b.kids, id) {
                return Some(found);
            }
        }
        None
    })
}

fn find_block_mut<'a>(blocks: &'a mut [Block], id: &str) -> Option<&'a mut Block> {
    deep(|| {
        for b in blocks {
            if b.id == id {
                return Some(b);
            }
            if let Some(found) = find_block_mut(&mut b.kids, id) {
                return Some(found);
            }
        }
        None
    })
}

pub fn find_slot(blocks: &[Block], parent_id: &str, id: &str) -> Option<(String, usize)> {
    deep(|| {
        for (idx, b) in blocks.iter().enumerate() {
            if b.id == id {
                return Some((parent_id.to_owned(), idx));
            }
            if let Some(found) = find_slot(&b.kids, &b.id, id) {
                return Some(found);
            }
        }
        None
    })
}

fn find_parent_type(blocks: &[Block], parent_type: &str, id: &str) -> Option<String> {
    deep(|| {
        for b in blocks {
            if b.id == id {
                return Some(parent_type.to_owned());
            }
            if let Some(found) = find_parent_type(&b.kids, &b.t, id) {
                return Some(found);
            }
        }
        None
    })
}

fn parent_type_of(blocks: &[Block], parent_id: &str) -> Result<String, OpError> {
    if parent_id.is_empty() {
        return Ok(String::new());
    }
    find_block(blocks, parent_id)
        .map(|b| b.t.clone())
        .ok_or_else(|| OpError::invalid(format_args!("parent block {parent_id:?} not found")))
}

fn target_children_mut<'a>(
    doc: &'a mut Doc,
    parent_id: &str,
) -> Result<&'a mut Vec<Block>, OpError> {
    if parent_id.is_empty() {
        return Ok(&mut doc.blocks);
    }
    find_block_mut(&mut doc.blocks, parent_id)
        .map(|b| &mut *b.kids)
        .ok_or_else(|| OpError::invalid(format_args!("parent block {parent_id:?} not found")))
}

fn remove_block(blocks: &mut Vec<Block>, id: &str) -> Option<Block> {
    deep(|| {
        for idx in 0..blocks.len() {
            if blocks[idx].id == id {
                return Some(blocks.remove(idx));
            }
            if let Some(removed) = remove_block(&mut blocks[idx].kids, id) {
                return Some(removed);
            }
        }
        None
    })
}
