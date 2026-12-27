use attn_documents::attndoc::json::Value;
use attn_documents::attndoc::{Block, Mark, PatchOp, decode_block, decode_mark};
use attn_foundation::command::{CODE_INVALID_PATCH, refuse};

use crate::strict::{fields, list, number};
use attnd_base::garden::error;
use attnd_base::garden::strict::{Read, text};

fn block(value: &Value) -> Read<Option<Block>> {
    (!value.is_null()).then(|| decode_block(value)).transpose()
}

fn mark(value: &Value) -> Read<Option<Mark>> {
    (!value.is_null()).then(|| decode_mark(value)).transpose()
}

fn patch_op(value: &Value) -> Read<PatchOp> {
    let mut op = PatchOp::default();
    fields("an op", value, |key, value| {
        match key {
            "op" => op.op = text(key, value)?,
            "id" => op.id = text(key, value)?,
            "after" => op.after = text(key, value)?,
            "parent" => op.parent = text(key, value)?,
            "index" => op.index = number(key, value)?,
            "markdown" => op.markdown = text(key, value)?,
            "block" => op.block = block(value)?,
            "key" => op.key = text(key, value)?,
            "value" => op.value = Some(value.clone()),
            "at" => op.at = number(key, value)?,
            "del" => op.del = number(key, value)?,
            "ins" => op.ins = text(key, value)?,
            "start" => op.start = number(key, value)?,
            "end" => op.end = number(key, value)?,
            "mark" => op.mark = mark(value)?,
            "mode" => op.mode = text(key, value)?,
            "new_id" => op.new_id = text(key, value)?,
            "new_type" => op.new_type = text(key, value)?,
            "target_id" => op.target_id = text(key, value)?,
            "source_id" => op.source_id = text(key, value)?,
            _ => return Ok(false),
        }
        Ok(true)
    })?;
    Ok(op)
}

fn decode(raw: &str) -> Read<Vec<PatchOp>> {
    let (value, end) = Value::parse_first(raw)?;
    let ops = list("ops", &value, patch_op)?;
    match raw[end..].trim_start().chars().next() {
        None | Some(']' | '}') => Ok(ops),
        Some(_) => Err("unexpected data after the ops array".into()),
    }
}

/// The ops of `--ops`. A field that no op has is refused.
pub fn decode_patch_ops(raw: &str) -> error::Result<Vec<PatchOp>> {
    decode(raw)
        .map_err(|err| refuse(CODE_INVALID_PATCH, format!("invalid --ops JSON: {err}")).into())
}
