#![cfg_attr(not(test), allow(dead_code))]

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use super::{Block, Doc, Mark, Run, SCHEMA_VERSION, decode_block, decode_mark};

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum BlockOp {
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
        old_text: Option<String>,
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
pub(crate) struct JoinOp {
    pub(crate) target_id: String,
    pub(crate) source_id: String,
    parent_id: String,
    index: usize,
    target_type: String,
    pub(crate) target_len: usize,
    target_mark_tags: Vec<String>,
    target_kids_len: usize,
    source: Block,
}

impl JoinOp {
    pub(crate) fn new(target_id: impl Into<String>, source_id: impl Into<String>) -> Self {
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

pub(crate) fn decode_op(val: &Value) -> Result<BlockOp, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "op must be a JSON object".to_owned())?;
    let kind = obj
        .get("op")
        .and_then(Value::as_str)
        .ok_or_else(|| "op requires \"op\" string".to_owned())?;
    let str_field = |k: &str| {
        obj.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let usize_field = |k: &str| obj.get(k).and_then(Value::as_u64).unwrap_or(0) as usize;
    let str_vec = |k: &str| {
        obj.get(k)
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };

    match kind {
        "insert" => {
            let block = obj
                .get("block")
                .ok_or_else(|| "insert requires block".to_owned())
                .and_then(decode_block)?;
            Ok(BlockOp::Insert {
                parent_id: str_field("parent_id"),
                index: usize_field("index"),
                block,
            })
        }
        "delete" => Ok(BlockOp::Delete {
            block_id: str_field("block_id"),
            parent_id: str_field("parent_id"),
            index: usize_field("index"),
            deleted_ids: str_vec("deleted_ids"),
        }),
        "move" => Ok(BlockOp::Move {
            block_id: str_field("block_id"),
            parent_id: str_field("parent_id"),
            index: usize_field("index"),
            from_parent_id: str_field("from_parent_id"),
            from_index: obj
                .get("from_index")
                .and_then(Value::as_u64)
                .map(|n| n as usize),
        }),
        "set_attr" => {
            let value = obj.get("value").filter(|v| !v.is_null()).cloned();
            Ok(BlockOp::SetAttr {
                block_id: str_field("block_id"),
                key: str_field("key"),
                value,
            })
        }
        "replace" => {
            let block = obj
                .get("block")
                .ok_or_else(|| "replace requires block".to_owned())
                .and_then(decode_block)?;
            let block_id = match obj.get("block_id").and_then(Value::as_str) {
                Some(id) if !id.is_empty() => id.to_owned(),
                _ => block.id.clone(),
            };
            Ok(BlockOp::Replace {
                block_id,
                block,
                deleted_ids: str_vec("deleted_ids"),
                old_text: obj
                    .get("old_text")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned),
            })
        }
        "splice" => Ok(BlockOp::Splice {
            block_id: str_field("block_id"),
            at: usize_field("at"),
            del: usize_field("del"),
            ins: str_field("ins"),
        }),
        "format" => {
            let mark = obj
                .get("mark")
                .ok_or_else(|| "format requires mark".to_owned())
                .and_then(decode_mark)?;
            let add = match obj.get("mode").and_then(Value::as_str).unwrap_or("add") {
                "add" => true,
                "remove" => false,
                other => return Err(format!("format mode must be add or remove, got {other}")),
            };
            Ok(BlockOp::Format {
                block_id: str_field("block_id"),
                start: usize_field("start"),
                end: usize_field("end"),
                mark,
                add,
            })
        }
        "split" => Ok(BlockOp::Split {
            block_id: str_field("block_id"),
            at: usize_field("at"),
            new_id: str_field("new_id"),
            new_type: str_field("new_type"),
            parent_id: str_field("parent_id"),
            index: usize_field("index"),
        }),
        "join" => {
            let mut join = JoinOp::new(str_field("target_id"), str_field("source_id"));
            join.parent_id = str_field("parent_id");
            join.index = usize_field("index");
            join.target_type = str_field("target_type");
            join.target_len = usize_field("target_len");
            join.target_mark_tags = str_vec("target_mark_tags");
            join.target_kids_len = usize_field("target_kids_len");
            if let Some(source) = obj.get("source").filter(|v| !v.is_null()) {
                join.source = decode_block(source)?;
            }
            Ok(BlockOp::Join(join))
        }
        other => Err(format!("unknown op {other}")),
    }
}

pub(crate) fn decode_ops_json(raw: &str) -> Result<Vec<BlockOp>, String> {
    let vals: Vec<Value> = serde_json::from_str(raw).map_err(|e| format!("ops json: {e}"))?;
    vals.iter().map(decode_op).collect()
}

pub(crate) fn encode_ops_json(ops: &[BlockOp]) -> String {
    let vals: Vec<Value> = ops.iter().map(encode_op).collect();
    serde_json::to_string(&vals).unwrap_or_else(|_| "[]".to_owned())
}

pub(crate) fn encode_op(op: &BlockOp) -> Value {
    match op {
        BlockOp::Insert {
            parent_id,
            index,
            block,
        } => json!({
            "op": "insert",
            "parent_id": parent_id,
            "index": index,
            "block": encode_block_value(block),
        }),
        BlockOp::Delete {
            block_id,
            parent_id,
            index,
            deleted_ids,
        } => {
            let mut m = serde_json::Map::new();
            m.insert("op".into(), json!("delete"));
            m.insert("block_id".into(), json!(block_id));
            if !parent_id.is_empty() {
                m.insert("parent_id".into(), json!(parent_id));
            }
            if *index > 0 {
                m.insert("index".into(), json!(index));
            }
            if !deleted_ids.is_empty() {
                m.insert("deleted_ids".into(), json!(deleted_ids));
            }
            Value::Object(m)
        }
        BlockOp::Move {
            block_id,
            parent_id,
            index,
            from_parent_id,
            from_index,
        } => {
            let mut m = serde_json::Map::new();
            m.insert("op".into(), json!("move"));
            m.insert("block_id".into(), json!(block_id));
            m.insert("parent_id".into(), json!(parent_id));
            m.insert("index".into(), json!(index));
            if !from_parent_id.is_empty() {
                m.insert("from_parent_id".into(), json!(from_parent_id));
            }
            if let Some(fi) = from_index {
                m.insert("from_index".into(), json!(fi));
            }
            Value::Object(m)
        }
        BlockOp::SetAttr {
            block_id,
            key,
            value,
        } => {
            let mut m = serde_json::Map::new();
            m.insert("op".into(), json!("set_attr"));
            m.insert("block_id".into(), json!(block_id));
            m.insert("key".into(), json!(key));
            if let Some(v) = value {
                m.insert("value".into(), v.clone());
            }
            Value::Object(m)
        }
        BlockOp::Replace {
            block_id,
            block,
            deleted_ids,
            old_text,
        } => {
            let mut m = serde_json::Map::new();
            m.insert("op".into(), json!("replace"));
            m.insert("block_id".into(), json!(block_id));
            m.insert("block".into(), encode_block_value(block));
            if !deleted_ids.is_empty() {
                m.insert("deleted_ids".into(), json!(deleted_ids));
            }
            if let Some(old) = old_text {
                m.insert("old_text".into(), json!(old));
            }
            Value::Object(m)
        }
        BlockOp::Splice {
            block_id,
            at,
            del,
            ins,
        } => json!({
            "op": "splice",
            "block_id": block_id,
            "at": at,
            "del": del,
            "ins": ins,
        }),
        BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        } => json!({
            "op": "format",
            "block_id": block_id,
            "start": start,
            "end": end,
            "mark": encode_mark_value(mark),
            "mode": if *add { "add" } else { "remove" },
        }),
        BlockOp::Split {
            block_id,
            at,
            new_id,
            new_type,
            parent_id,
            index,
        } => {
            let mut m = serde_json::Map::new();
            m.insert("op".into(), json!("split"));
            m.insert("block_id".into(), json!(block_id));
            m.insert("at".into(), json!(at));
            m.insert("new_id".into(), json!(new_id));
            if !new_type.is_empty() {
                m.insert("new_type".into(), json!(new_type));
            }
            if !parent_id.is_empty() {
                m.insert("parent_id".into(), json!(parent_id));
            }
            if *index > 0 {
                m.insert("index".into(), json!(index));
            }
            Value::Object(m)
        }
        BlockOp::Join(join) => {
            let mut m = serde_json::Map::new();
            m.insert("op".into(), json!("join"));
            m.insert("target_id".into(), json!(join.target_id));
            m.insert("source_id".into(), json!(join.source_id));
            if !join.parent_id.is_empty() {
                m.insert("parent_id".into(), json!(join.parent_id));
            }
            if join.index > 0 {
                m.insert("index".into(), json!(join.index));
            }
            if !join.target_type.is_empty() {
                m.insert("target_type".into(), json!(join.target_type));
            }
            if join.target_len > 0 {
                m.insert("target_len".into(), json!(join.target_len));
            }
            if !join.target_mark_tags.is_empty() {
                m.insert("target_mark_tags".into(), json!(join.target_mark_tags));
            }
            if join.target_kids_len > 0 {
                m.insert("target_kids_len".into(), json!(join.target_kids_len));
            }
            m.insert("source".into(), encode_block_value(&join.source));
            Value::Object(m)
        }
    }
}

fn encode_mark_value(mark: &Mark) -> Value {
    let mut arr = Vec::with_capacity(1 + mark.args.len());
    arr.push(Value::String(mark.tag.clone()));
    arr.extend(mark.args.iter().cloned());
    Value::Array(arr)
}

fn encode_block_value(blk: &Block) -> Value {
    let mut m = serde_json::Map::new();
    m.insert("id".into(), Value::String(blk.id.clone()));
    m.insert("t".into(), Value::String(blk.t.clone()));
    if !blk.attrs.is_empty() {
        let mut am = serde_json::Map::new();
        for (k, v) in &blk.attrs {
            am.insert(k.clone(), v.clone());
        }
        m.insert("attrs".into(), Value::Object(am));
    }
    if !blk.c.is_empty() {
        let runs: Vec<Value> = blk
            .c
            .iter()
            .map(|r| {
                if r.marks.is_empty() {
                    Value::String(r.text.clone())
                } else {
                    Value::Array(vec![
                        Value::String(r.text.clone()),
                        Value::Array(r.marks.iter().map(encode_mark_value).collect()),
                    ])
                }
            })
            .collect();
        m.insert("c".into(), Value::Array(runs));
    }
    if !blk.kids.is_empty() {
        m.insert(
            "kids".into(),
            Value::Array(blk.kids.iter().map(encode_block_value).collect()),
        );
    }
    for (k, v) in &blk.extra {
        m.insert(k.clone(), v.clone());
    }
    Value::Object(m)
}

pub(crate) fn apply_ops(doc: &Doc, ops: &[BlockOp]) -> Result<(Doc, Vec<BlockOp>), String> {
    let mut cur = doc.clone();
    if cur.v == 0 {
        cur.v = SCHEMA_VERSION;
    }
    let mut committed = Vec::with_capacity(ops.len());
    for op in ops {
        let rec = apply_op(&mut cur, op.clone())?;
        committed.push(rec);
    }
    Ok((cur, committed))
}

fn apply_op(doc: &mut Doc, op: BlockOp) -> Result<BlockOp, String> {
    match op {
        BlockOp::Insert {
            parent_id,
            index,
            block,
        } => {
            if block.id.is_empty() || block.t.is_empty() {
                return Err("insert requires block with id and type".to_owned());
            }
            let existing = collect_ids(&doc.blocks);
            for id in collect_ids(std::slice::from_ref(&block)) {
                if existing.contains(&id) {
                    return Err(format!("duplicate block id {id}"));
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
                return Err("delete requires block_id".to_owned());
            }
            let (parent_id, index) = find_slot(&doc.blocks, "", &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
            let removed = remove_block(&mut doc.blocks, &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
            let deleted_ids = collect_ordered_ids(std::slice::from_ref(&removed));
            Ok(BlockOp::Delete {
                block_id,
                parent_id,
                index,
                deleted_ids,
            })
        }
        BlockOp::Move {
            block_id,
            parent_id,
            index,
            ..
        } => {
            if block_id.is_empty() {
                return Err("move requires block_id".to_owned());
            }
            let blk = find_block(&doc.blocks, &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
            if !parent_id.is_empty()
                && (parent_id == block_id || find_block(&blk.kids, &parent_id).is_some())
            {
                return Err(format!(
                    "move would create a cycle: {block_id} into {parent_id}"
                ));
            }
            let blk_t = blk.t.clone();
            let parent_type = parent_type_of(&doc.blocks, &parent_id)?;
            validate_child_placement(&parent_type, &blk_t)?;
            let (from_parent_id, from_index) = find_slot(&doc.blocks, "", &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
            let moved = remove_block(&mut doc.blocks, &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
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
                return Err("set_attr requires key".to_owned());
            }
            if block_id.is_empty() && key == "page.width" {
                match value {
                    Some(Value::String(ref w)) if !w.is_empty() => {
                        let page = doc.page.get_or_insert_with(super::Page::default);
                        page.width = Some(w.clone());
                    }
                    None | Some(Value::Null) => {
                        if let Some(page) = doc.page.as_mut() {
                            page.width = None;
                            if page.extra.is_empty() {
                                doc.page = None;
                            }
                        }
                    }
                    _ => return Err("page.width must be a string or null".to_owned()),
                }
                return Ok(BlockOp::SetAttr {
                    block_id,
                    key,
                    value,
                });
            }
            if block_id.is_empty() {
                return Err("set_attr requires block_id and key".to_owned());
            }
            let blk = find_block_mut(&mut doc.blocks, &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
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
                return Err("replace requires block_id and type".to_owned());
            }
            block.id = block_id.clone();
            validate_subtree(&block)?;
            let parent_type = find_parent_type(&doc.blocks, "", &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
            validate_child_placement(&parent_type, &block.t)?;
            let new_ordered_ids = collect_ordered_ids(std::slice::from_ref(&block));
            let mut new_ids = HashSet::with_capacity(new_ordered_ids.len());
            for id in &new_ordered_ids {
                if !new_ids.insert(id.clone()) {
                    return Err(format!("duplicate block id {id}"));
                }
            }
            let mut other_ids = collect_ids(&doc.blocks);
            let old_ids = {
                let blk = find_block(&doc.blocks, &block_id)
                    .ok_or_else(|| format!("block {block_id} not found"))?;
                collect_ordered_ids(std::slice::from_ref(blk))
            };
            for id in &old_ids {
                other_ids.remove(id);
            }
            for id in &new_ids {
                if other_ids.contains(id) {
                    return Err(format!("duplicate block id {id}"));
                }
            }
            let blk = find_block_mut(&mut doc.blocks, &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
            let old_text = runs_plain_text(&blk.c);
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
            let blk = find_block_mut(&mut doc.blocks, &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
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
            let blk = find_block_mut(&mut doc.blocks, &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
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
                return Err("split requires block_id and new_id".to_owned());
            }
            if find_block(&doc.blocks, &new_id).is_some() {
                return Err(format!("duplicate block id {new_id}"));
            }
            let (parent_id, idx) = find_slot(&doc.blocks, "", &block_id)
                .ok_or_else(|| format!("block {block_id} not found"))?;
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
            let mut attrs = BTreeMap::new();
            if resolved_type == "todo" {
                attrs.insert("checked".to_owned(), json!(false));
            }
            let sibling = Block {
                id: new_id.clone(),
                t: resolved_type.clone(),
                attrs,
                c: right,
                kids: Vec::new(),
                extra: BTreeMap::new(),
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
                return Err("join requires distinct target_id and source_id".to_owned());
            }
            let target = find_block(&doc.blocks, &target_id)
                .ok_or_else(|| format!("block {target_id} not found"))?;
            let source = find_block(&doc.blocks, &source_id)
                .ok_or_else(|| format!("block {source_id} not found"))?;
            if find_block(&target.kids, &source_id).is_some()
                || find_block(&source.kids, &target_id).is_some()
            {
                return Err("cannot join ancestor and descendant".to_owned());
            }
            for kid in &source.kids {
                validate_child_placement(&target.t, &kid.t)?;
            }
            let target_type = target.t.clone();
            let target_len = runs_plain_text(&target.c).len();
            let target_mark_tags = distinct_mark_tags(&target.c);
            let target_kids_len = target.kids.len();
            let (parent_id, index) = find_slot(&doc.blocks, "", &source_id)
                .ok_or_else(|| format!("block {source_id} not found"))?;
            let removed = remove_block(&mut doc.blocks, &source_id)
                .ok_or_else(|| format!("block {source_id} not found"))?;
            let source = removed.clone();
            let target_mut = find_block_mut(&mut doc.blocks, &target_id)
                .ok_or_else(|| format!("block {target_id} not found"))?;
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

pub(crate) fn transform_ops(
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
    if let (
        BlockOp::Move {
            block_id: mv_id,
            parent_id: mv_parent,
            from_parent_id,
            from_index,
            ..
        },
        BlockOp::Delete {
            block_id: del_id,
            parent_id: del_parent,
            index: del_idx,
            deleted_ids,
        },
    ) = (&a, &b)
        && !id_in_deleted(mv_id, del_id, deleted_ids)
        && id_in_deleted(mv_parent, del_id, deleted_ids)
    {
        let (evac_parent, evac_idx) = match from_index {
            Some(fi) => (from_parent_id.clone(), *fi),
            None => (del_parent.clone(), *del_idx),
        };
        let evacuate = BlockOp::Move {
            block_id: mv_id.clone(),
            parent_id: evac_parent,
            index: evac_idx,
            from_parent_id: String::new(),
            from_index: None,
        };
        return (Vec::new(), vec![evacuate, b]);
    }
    if let (
        BlockOp::Delete {
            block_id: del_id,
            parent_id: del_parent,
            index: del_idx,
            deleted_ids,
        },
        BlockOp::Move {
            block_id: mv_id,
            parent_id: mv_parent,
            from_parent_id,
            from_index,
            ..
        },
    ) = (&a, &b)
        && !id_in_deleted(mv_id, del_id, deleted_ids)
        && id_in_deleted(mv_parent, del_id, deleted_ids)
    {
        let (evac_parent, evac_idx) = match from_index {
            Some(fi) => (from_parent_id.clone(), *fi),
            None => (del_parent.clone(), *del_idx),
        };
        let evacuate = BlockOp::Move {
            block_id: mv_id.clone(),
            parent_id: evac_parent,
            index: evac_idx,
            from_parent_id: String::new(),
            from_index: None,
        };
        return (vec![evacuate, a], Vec::new());
    }
    if let BlockOp::Delete {
        block_id,
        deleted_ids,
        ..
    } = &b
        && op_targets_any(&a, block_id, deleted_ids)
    {
        return (Vec::new(), vec![b]);
    }
    if let BlockOp::Delete {
        block_id,
        deleted_ids,
        ..
    } = &a
        && op_targets_any(&b, block_id, deleted_ids)
    {
        return (vec![a], Vec::new());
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
                (vec![a], Vec::new())
            } else {
                (Vec::new(), vec![b])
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
        "p" | "h1" | "h2" | "h3" | "li" | "todo" | "toggle" | "code" | "mermaid" | "td" | "raw_md"
    )
}

fn diff_replace_text_ops(block_id: &str, old_text: &str, new_text: &str) -> Vec<BlockOp> {
    if old_text == new_text {
        return Vec::new();
    }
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
    expand_atomic_ops(&[BlockOp::Splice {
        block_id: block_id.to_owned(),
        at: start,
        del: old_end - start,
        ins: new_text[start..new_end].to_owned(),
    }])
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
    let Some(old_text) = old_text.as_deref() else {
        return drop_inline_against_replace(&inline_op, repl);
    };
    if !supports_inline_text_block_type(&block.t) {
        return drop_inline_against_replace(&inline_op, repl);
    }
    match &inline_op {
        BlockOp::Splice { at, del, .. } => {
            if at.saturating_add(*del) > old_text.len()
                || !old_text.is_char_boundary(*at)
                || !old_text.is_char_boundary(*at + *del)
            {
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
    let (rebased_inline, _) = transform_op_seq(vec![inline_op.clone()], diff_ops, inline_first);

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
                    old_text: Some(next_old),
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
                    old_text: Some(old_text.to_owned()),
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
            let mut right_attrs = BTreeMap::new();
            if resolved_type == "todo" {
                right_attrs.insert("checked".to_owned(), json!(false));
            }
            let right_block = Block {
                id: new_id.clone(),
                t: resolved_type,
                attrs: right_attrs,
                c: right_runs,
                kids: Vec::new(),
                extra: BTreeMap::new(),
            };
            let old_left = old_text[..at].to_owned();
            let old_right = old_text[at..].to_owned();
            let left_repl = BlockOp::Replace {
                block_id: block_id.clone(),
                block: left_block,
                deleted_ids: deleted_ids.clone(),
                old_text: Some(old_left),
            };
            let right_repl = BlockOp::Replace {
                block_id: new_id.clone(),
                block: right_block,
                deleted_ids: Vec::new(),
                old_text: Some(old_right),
            };
            (rebased_inline, vec![left_repl, right_repl])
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
        BlockOp::Delete { block_id: b, .. }
        | BlockOp::SetAttr { block_id: b, .. }
        | BlockOp::Replace { block_id: b, .. }
        | BlockOp::Splice { block_id: b, .. }
        | BlockOp::Format { block_id: b, .. }
        | BlockOp::Split { block_id: b, .. } => b == block_id,
        BlockOp::Move {
            block_id: b,
            parent_id: p,
            ..
        } => b == block_id || p == block_id,
        BlockOp::Join(join) => join.target_id == block_id || join.source_id == block_id,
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
    old_text: Option<String>,
    mut j: JoinOp,
) -> (Vec<BlockOp>, Vec<BlockOp>) {
    let block_id = j.target_id.clone();
    let old_text = old_text.map(|old| old + &runs_plain_text(&j.source.c));
    if !join_holds(&block.t, &j.source) {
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
    let moves = j
        .source
        .kids
        .iter()
        .enumerate()
        .map(|(index, kid)| BlockOp::Move {
            block_id: kid.id.clone(),
            parent_id: j.target_id.clone(),
            index,
            from_parent_id: String::new(),
            from_index: None,
        });
    let out = std::iter::once(split.clone()).chain(moves).collect();
    (out, vec![BlockOp::Join(j)])
}

fn join_after_op(mut j: JoinOp, c: &BlockOp) -> JoinOp {
    j.index = shifted_index(&j.parent_id, j.index, c, false);
    match c {
        BlockOp::Splice {
            block_id, del, ins, ..
        } if *block_id == j.target_id => {
            j.target_len = j.target_len.saturating_sub(*del) + ins.len();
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
        extra: BTreeMap::new(),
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

fn apply_splice_to_runs(
    runs: &[Run],
    at: usize,
    del: usize,
    ins: &str,
) -> Result<Vec<Run>, String> {
    let plain = runs_plain_text(runs);
    if at + del > plain.len() || !plain.is_char_boundary(at) || !plain.is_char_boundary(at + del) {
        return Err(format!("splice [{at}, {}) out of bounds", at + del));
    }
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
) -> Result<Vec<Run>, String> {
    let plain = runs_plain_text(runs);
    if start > end
        || end > plain.len()
        || !plain.is_char_boundary(start)
        || !plain.is_char_boundary(end)
    {
        return Err(format!("format [{start}, {end}) out of bounds"));
    }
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

fn split_runs_at(runs: &[Run], at: usize) -> Result<(Vec<Run>, Vec<Run>), String> {
    let plain = runs_plain_text(runs);
    if at > plain.len() || !plain.is_char_boundary(at) {
        return Err(format!("split offset {at} out of bounds"));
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

fn coalesce_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::with_capacity(runs.len());
    for r in runs {
        if r.text.is_empty() {
            continue;
        }
        if let Some(last) = out.last_mut()
            && last.marks == r.marks
        {
            last.text.push_str(&r.text);
            continue;
        }
        out.push(r);
    }
    out
}

fn validate_child_placement(parent_type: &str, child_type: &str) -> Result<(), String> {
    match parent_type {
        "" => {
            if matches!(child_type, "tr" | "td" | "col") {
                return Err(format!("{child_type} cannot be placed at document root"));
            }
        }
        "table" => {
            if child_type != "tr" {
                return Err(format!(
                    "table can only contain tr children, got {child_type}"
                ));
            }
        }
        "tr" => {
            if child_type != "td" {
                return Err(format!("tr can only contain td children, got {child_type}"));
            }
        }
        "columns" => {
            if child_type != "col" {
                return Err(format!(
                    "columns can only contain col children, got {child_type}"
                ));
            }
        }
        "td" | "divider" | "code" | "mermaid" | "image" | "raw_md" => {
            return Err(format!("{parent_type} cannot contain child blocks"));
        }
        _ => {
            if matches!(child_type, "tr" | "td" | "col") {
                return Err(format!(
                    "{child_type} cannot be placed inside {parent_type}"
                ));
            }
        }
    }
    Ok(())
}

fn validate_subtree(blk: &Block) -> Result<(), String> {
    for kid in &blk.kids {
        validate_child_placement(&blk.t, &kid.t)?;
        validate_subtree(kid)?;
    }
    Ok(())
}

fn collect_ids(blocks: &[Block]) -> HashSet<String> {
    let mut ids = HashSet::new();
    fn walk(list: &[Block], out: &mut HashSet<String>) {
        for b in list {
            if !b.id.is_empty() {
                out.insert(b.id.clone());
            }
            walk(&b.kids, out);
        }
    }
    walk(blocks, &mut ids);
    ids
}

fn collect_ordered_ids(blocks: &[Block]) -> Vec<String> {
    let mut ids = Vec::new();
    fn walk(list: &[Block], out: &mut Vec<String>) {
        for b in list {
            if !b.id.is_empty() {
                out.push(b.id.clone());
            }
            walk(&b.kids, out);
        }
    }
    walk(blocks, &mut ids);
    ids
}

fn find_block<'a>(blocks: &'a [Block], id: &str) -> Option<&'a Block> {
    for b in blocks {
        if b.id == id {
            return Some(b);
        }
        if let Some(found) = find_block(&b.kids, id) {
            return Some(found);
        }
    }
    None
}

fn find_block_mut<'a>(blocks: &'a mut [Block], id: &str) -> Option<&'a mut Block> {
    for b in blocks {
        if b.id == id {
            return Some(b);
        }
        if let Some(found) = find_block_mut(&mut b.kids, id) {
            return Some(found);
        }
    }
    None
}

fn find_slot(blocks: &[Block], parent_id: &str, id: &str) -> Option<(String, usize)> {
    for (idx, b) in blocks.iter().enumerate() {
        if b.id == id {
            return Some((parent_id.to_owned(), idx));
        }
        if let Some(found) = find_slot(&b.kids, &b.id, id) {
            return Some(found);
        }
    }
    None
}

fn find_parent_type(blocks: &[Block], parent_type: &str, id: &str) -> Option<String> {
    for b in blocks {
        if b.id == id {
            return Some(parent_type.to_owned());
        }
        if let Some(found) = find_parent_type(&b.kids, &b.t, id) {
            return Some(found);
        }
    }
    None
}

fn parent_type_of(blocks: &[Block], parent_id: &str) -> Result<String, String> {
    if parent_id.is_empty() {
        return Ok(String::new());
    }
    find_block(blocks, parent_id)
        .map(|b| b.t.clone())
        .ok_or_else(|| format!("parent block {parent_id} not found"))
}

fn target_children_mut<'a>(
    doc: &'a mut Doc,
    parent_id: &str,
) -> Result<&'a mut Vec<Block>, String> {
    if parent_id.is_empty() {
        return Ok(&mut doc.blocks);
    }
    find_block_mut(&mut doc.blocks, parent_id)
        .map(|b| &mut b.kids)
        .ok_or_else(|| format!("parent block {parent_id} not found"))
}

fn remove_block(blocks: &mut Vec<Block>, id: &str) -> Option<Block> {
    if let Some(idx) = blocks.iter().position(|b| b.id == id) {
        return Some(blocks.remove(idx));
    }
    for b in blocks {
        if let Some(removed) = remove_block(&mut b.kids, id) {
            return Some(removed);
        }
    }
    None
}

pub(crate) fn diff_doc_for_rebase(base: &Doc, snapshot: &Doc) -> Vec<BlockOp> {
    let mut ops = Vec::new();
    let mut base_blocks = Vec::new();
    collect_blocks(&base.blocks, &mut base_blocks);
    for blk in base_blocks {
        match snapshot.block(&blk.id) {
            Some(next) => {
                let old_text = blk.plain_text();
                let new_text = next.plain_text();
                if old_text != new_text {
                    let words = crate::notebook::live::word_changes(&old_text, &new_text);
                    for sp in attn_livedoc::in_turn(words) {
                        ops.push(BlockOp::Splice {
                            block_id: blk.id.clone(),
                            at: sp.at,
                            del: sp.del,
                            ins: sp.ins,
                        });
                    }
                }
            }
            None => {
                ops.push(BlockOp::Delete {
                    block_id: blk.id.clone(),
                    parent_id: String::new(),
                    index: 0,
                    deleted_ids: vec![blk.id.clone()],
                });
            }
        }
    }
    ops
}

fn collect_blocks<'a>(blocks: &'a [Block], out: &mut Vec<&'a Block>) {
    for b in blocks {
        out.push(b);
        collect_blocks(&b.kids, out);
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use attn_markdown::attndoc::parse_strict;

    use crate::attndoc::marshal_canonical;

    fn read_golden(name: &str) -> String {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../internal/attndoc/testdata/golden")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    #[test]
    fn shared_golden_block_ot_vectors() {
        let raw: Value =
            serde_json::from_str(&read_golden("block_ot_vectors.json")).expect("parse vectors");
        for tc in raw["converge"].as_array().expect("converge array") {
            let name = tc["name"].as_str().unwrap();
            let base = parse_strict(tc["initial"].as_str().unwrap())
                .unwrap_or_else(|e| panic!("{name}: initial: {e}"));
            let client_ops: Vec<BlockOp> = tc["client_ops"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| decode_op(v).unwrap())
                .collect();
            let server_ops: Vec<BlockOp> = tc["server_ops"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| decode_op(v).unwrap())
                .collect();
            let client_first = tc["client_first"].as_bool().unwrap();
            let want = tc["want"].as_str().unwrap();

            let (after_server, committed_server) =
                apply_ops(&base, &server_ops).unwrap_or_else(|e| panic!("{name}: server: {e}"));
            let (after_client, committed_client) =
                apply_ops(&base, &client_ops).unwrap_or_else(|e| panic!("{name}: client_arm: {e}"));
            let committed_server = decode_ops_json(&encode_ops_json(&committed_server))
                .unwrap_or_else(|e| panic!("{name}: wire round-trip server: {e}"));
            let committed_client = decode_ops_json(&encode_ops_json(&committed_client))
                .unwrap_or_else(|e| panic!("{name}: wire round-trip client: {e}"));
            let transformed_client =
                transform_ops(&committed_client, &committed_server, client_first);
            let (server_first_doc, _) = apply_ops(&after_server, &transformed_client)
                .unwrap_or_else(|e| panic!("{name}: client: {e}"));
            assert_eq!(
                marshal_canonical(&server_first_doc),
                want,
                "{name} (server-first)"
            );

            let transformed_server =
                transform_ops(&committed_server, &committed_client, !client_first);
            let (client_first_doc, _) = apply_ops(&after_client, &transformed_server)
                .unwrap_or_else(|e| panic!("{name}: server_arm: {e}"));
            assert_eq!(
                marshal_canonical(&client_first_doc),
                want,
                "{name} (client-first TP1)"
            );
        }

        for tc in raw["rejected"].as_array().expect("rejected array") {
            let name = tc["name"].as_str().unwrap();
            let base = parse_strict(tc["initial"].as_str().unwrap()).unwrap();
            let ops: Vec<BlockOp> = tc["ops"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| decode_op(v).unwrap())
                .collect();
            let err = apply_ops(&base, &ops).expect_err(name);
            let want = tc["error_contains"].as_str().unwrap().to_lowercase();
            assert!(
                err.to_lowercase().contains(&want),
                "{name}: got {err:?}, want {want:?}"
            );
        }
    }

    #[test]
    fn remote_replace_on_same_block_preserves_multi_op_local_typing() {
        use super::super::session::{BlockOtSession, OnOpsOutcome};
        use attn_protocol::DocBlockOpsMessage;

        let base = parse_strict(
            "{\"v\":1,\"blocks\":[\n  {\"id\":\"b1\",\"t\":\"p\",\"c\":[\"Hello world\"]}\n]}\n",
        )
        .unwrap();
        let mut session = BlockOtSession::detached(base.clone());
        let mut view =
            session.adopt_snapshot("bd-1".into(), "c-1".into(), 0, base.clone(), None, None);

        let local_batch_1 = vec![BlockOp::Splice {
            block_id: "b1".into(),
            at: 11,
            del: 0,
            ins: " A".into(),
        }];
        let local_batch_2 = vec![BlockOp::Splice {
            block_id: "b1".into(),
            at: 13,
            del: 0,
            ins: "B!".into(),
        }];
        view = apply_ops(&view, &local_batch_1).unwrap().0;
        session.push_ops(local_batch_1);
        let in_flight = session.next_message().expect("first op in flight");

        view = apply_ops(&view, &local_batch_2).unwrap().0;
        session.push_ops(local_batch_2);

        let remote_replace = vec![BlockOp::Replace {
            block_id: "b1".into(),
            block: Block {
                id: "b1".into(),
                t: "h2".into(),
                attrs: BTreeMap::new(),
                c: vec![Run {
                    text: "Say: Hello world".into(),
                    marks: Vec::new(),
                }],
                kids: Vec::new(),
                extra: BTreeMap::new(),
            },
            deleted_ids: Vec::new(),
            old_text: None,
        }];
        let (server_after_replace, committed_replace) = apply_ops(&base, &remote_replace).unwrap();
        let remote_msg = DocBlockOpsMessage {
            doc: "bd-1".into(),
            client: "c-1".into(),
            rev: 1,
            op_id: "remote-replace-1".into(),
            ops_json: encode_ops_json(&committed_replace),
            ..DocBlockOpsMessage::new()
        };

        match session.on_ops(&remote_msg) {
            OnOpsOutcome::Remote { apply_to_view, .. } => {
                view = apply_ops(&view, &apply_to_view).unwrap().0;
            }
            _ => panic!("expected Remote outcome for concurrent replace"),
        }
        assert_eq!(view.blocks[0].t, "h2");
        assert_eq!(view.blocks[0].plain_text(), "Say: Hello world AB!");

        let in_flight_ops = decode_ops_json(&in_flight.ops_json).unwrap();
        let rebased_on_server = transform_ops(&in_flight_ops, &committed_replace, false);
        let (server_after_1, committed_1) =
            apply_ops(&server_after_replace, &rebased_on_server).unwrap();
        match session.on_ops(&DocBlockOpsMessage {
            doc: "bd-1".into(),
            client: "c-1".into(),
            rev: 2,
            op_id: in_flight.op_id,
            ops_json: encode_ops_json(&committed_1),
            ..DocBlockOpsMessage::new()
        }) {
            OnOpsOutcome::Acked { settled } => assert!(!settled),
            _ => panic!("expected Acked for first batch"),
        }

        let second_msg = session.next_message().expect("second batch ready");
        assert_eq!(second_msg.base_rev, 2);
        let second_ops = decode_ops_json(&second_msg.ops_json).unwrap();
        let (server_after_2, committed_2) = apply_ops(&server_after_1, &second_ops).unwrap();
        match session.on_ops(&DocBlockOpsMessage {
            doc: "bd-1".into(),
            client: "c-1".into(),
            rev: 3,
            op_id: second_msg.op_id,
            ops_json: encode_ops_json(&committed_2),
            ..DocBlockOpsMessage::new()
        }) {
            OnOpsOutcome::Acked { settled } => assert!(settled),
            _ => panic!("expected Acked for second batch"),
        }

        assert_eq!(marshal_canonical(&view), marshal_canonical(&server_after_2));
        assert_eq!(
            marshal_canonical(session.confirmed()),
            marshal_canonical(&server_after_2)
        );
        assert_eq!(
            server_after_2.blocks[0].plain_text(),
            "Say: Hello world AB!"
        );
    }
}
