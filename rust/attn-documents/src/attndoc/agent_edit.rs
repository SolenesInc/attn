use attn_markdown::nested::deep;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use attn_rt::golang::text::to_lower;
use attn_rt::golang::{quote, tolerant_text};
use sha2::{Digest, Sha256};

use super::export::{
    export_block, export_prose_runs, export_run_groups, export_single_line_runs, export_todo,
    format_table_cell, frontmatter_of,
};
use super::json::Value;
use super::{
    Block, BlockOp, Doc, Fields, JoinOp, Mark, OpError, Run, SCHEMA_VERSION, apply_op, apply_ops,
    block_text, clamped_index, coalesce_runs, collect_ids, collect_ordered_ids, export_markdown,
    find_block, find_slot, hex, import_blocks, import_markdown, is_rich_block, split_frontmatter,
    text_offset,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    Op(OpError),
    PassageNotFound,
    PassageNotUnique,
    RichBlockDeleteRefused(String),
    SectionNotFound(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EditError::Op(err) => err.fmt(f),
            EditError::PassageNotFound => f.write_str("attndoc: passage not found"),
            EditError::PassageNotUnique => f.write_str("attndoc: passage appears more than once"),
            EditError::RichBlockDeleteRefused(block) => write!(
                f,
                "attndoc: refusing to delete rich block without allow_delete: {block}"
            ),
            EditError::SectionNotFound(section) => {
                write!(f, "attndoc: section not found: {}", quote(section))
            }
        }
    }
}

impl std::error::Error for EditError {}

impl From<OpError> for EditError {
    fn from(err: OpError) -> Self {
        EditError::Op(err)
    }
}

fn invalid(detail: impl fmt::Display) -> EditError {
    EditError::Op(OpError::invalid(detail))
}

fn refused(block: &Block) -> EditError {
    EditError::RichBlockDeleteRefused(format!("block {} ({})", block.id, block.t))
}

#[derive(Clone, Debug, Default)]
pub struct ProjectOpts {
    pub blocks: bool,
    pub section: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Projection {
    pub markdown: String,
    pub block_ids: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Guard {
    pub allow_delete: bool,
}

pub fn project_markdown(doc: &Doc, opts: &ProjectOpts) -> Result<Projection, EditError> {
    let section = opts.section.trim();
    let blocks = if section.is_empty() {
        &doc.blocks[..]
    } else {
        slice_section(&doc.blocks, section)
            .ok_or_else(|| EditError::SectionNotFound(section.to_owned()))?
    };
    let markdown = if opts.blocks {
        let parts: Vec<String> = blocks
            .iter()
            .map(|block| project_annotated(block, 0))
            .filter(|part| !part.is_empty())
            .collect();
        if parts.is_empty() {
            String::new()
        } else {
            parts.join("\n\n") + "\n"
        }
    } else {
        export_markdown(&Doc {
            v: SCHEMA_VERSION,
            page: None,
            blocks: blocks.to_vec(),
            extra: Default::default(),
        })
    };
    Ok(Projection {
        markdown,
        block_ids: collect_ordered_ids(blocks),
    })
}

fn project_annotated(block: &Block, indent: usize) -> String {
    deep(|| {
        let pad = "  ".repeat(indent);
        let kids = || {
            block
                .kids
                .iter()
                .map(|kid| project_annotated(kid, indent + 1))
                .filter(|kid| !kid.is_empty())
        };
        if is_rich_block(&block.t) {
            let empty = block.kids.is_empty() && block.c.is_empty();
            let tag = block_tag(block, empty);
            if empty {
                return pad + &tag;
            }
            let text = export_prose_runs(&block.c, 0);
            let text = (!text.is_empty()).then(|| format!("{pad}  {text}"));
            let inner: Vec<String> = text.into_iter().chain(kids()).collect();
            return format!("{pad}{tag}\n{}\n{pad}</attn-block>", inner.join("\n"));
        }
        let label = format!("{pad}[{}] ({})", block.id, block.t);
        if !block.kids.is_empty() && matches!(block.t.as_str(), "ul" | "ol" | "quote") {
            let lines: Vec<String> = std::iter::once(label).chain(kids()).collect();
            return lines.join("\n");
        }
        let rendered = export_block(block, 0);
        if rendered.is_empty() {
            return label;
        }
        format!(
            "{pad}[{}] {}",
            block.id,
            rendered.replace('\n', &format!("\n{pad}  "))
        )
    })
}

fn block_tag(block: &Block, self_closing: bool) -> String {
    let mut tag = format!(
        "<attn-block id={} type={}",
        quote(&block.id),
        quote(&block.t)
    );
    for (key, value) in &block.attrs {
        tag.push_str(&format!(" {key}={}", quote(&value.to_string())));
    }
    tag.push_str(if self_closing { "/>" } else { ">" });
    tag
}

fn slice_section<'a>(blocks: &'a [Block], target: &str) -> Option<&'a [Block]> {
    if let Some(at) = blocks.iter().position(|block| block.id == target) {
        return Some(match heading_level(&blocks[at]) {
            Some(level) => heading_range(blocks, at, level),
            None => &blocks[at..=at],
        });
    }
    if let Some(block) = find_block(blocks, target) {
        return Some(std::slice::from_ref(block));
    }
    let wanted = to_lower(target);
    let titles: Vec<(usize, i64, String)> = blocks
        .iter()
        .enumerate()
        .filter_map(|(at, block)| {
            let level = heading_level(block)?;
            Some((at, level, to_lower(block.plain_text().trim())))
        })
        .collect();
    let (at, level, _) = titles
        .iter()
        .find(|(_, _, title)| *title == wanted)
        .or_else(|| titles.iter().find(|(_, _, title)| title.contains(&wanted)))?;
    Some(heading_range(blocks, *at, *level))
}

fn heading_range(blocks: &[Block], start: usize, level: i64) -> &[Block] {
    let end = blocks[start + 1..]
        .iter()
        .position(|block| heading_level(block).is_some_and(|other| other <= level))
        .map_or(blocks.len(), |after| start + 1 + after);
    &blocks[start..end]
}

fn heading_level(block: &Block) -> Option<i64> {
    match block.t.as_str() {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(
            block
                .attrs
                .get("level")
                .and_then(Value::as_i64)
                .filter(|level| (4..=6).contains(level))
                .unwrap_or(3),
        ),
        _ => None,
    }
}

struct InlineMatch<'a> {
    block: &'a Block,
    at: usize,
    markdown: String,
}

fn find_passage<'a>(
    blocks: &'a [Block],
    old: &str,
    text_of: &impl Fn(&Block) -> String,
    out: &mut Vec<InlineMatch<'a>>,
) -> usize {
    deep(|| {
        let mut count = 0;
        for block in blocks {
            if !block.c.is_empty() {
                let text = text_of(block);
                if let Some(at) = text.find(old) {
                    count += text.matches(old).count();
                    out.push(InlineMatch {
                        block,
                        at,
                        markdown: text,
                    });
                }
            }
            count += find_passage(&block.kids, old, text_of, out);
        }
        count
    })
}

pub fn plan_str_replace(
    doc: &Doc,
    old: &str,
    new: &str,
    guard: Guard,
) -> Result<Vec<BlockOp>, EditError> {
    if old.is_empty() {
        return Err(invalid("old text is empty"));
    }
    let (mut plain, mut inline) = (Vec::new(), Vec::new());
    let plain_count = find_passage(&doc.blocks, old, &Block::plain_text, &mut plain);
    let inline_count = find_passage(&doc.blocks, old, &export_inline, &mut inline);
    let starts_block = |found: &InlineMatch| {
        if is_verbatim(&found.block.t) || found.block.t == "td" || !new.contains('\n') {
            return false;
        }
        let before = found.markdown[..found.at].replace('\n', " ");
        let after = found.markdown[found.at + old.len()..].replace('\n', " ");
        !is_one_paragraph(&format!("{before}{new}{after}"))
    };

    if let (1, Some(found)) = (plain_count, plain.first())
        && starts_block(found)
    {
        return plan_blocks_in_passage(doc, found, old, new, guard);
    }

    if let (1, Some(found)) = (plain_count, plain.first())
        && (is_verbatim(&found.block.t) || !contains_inline_markdown(new))
    {
        let whole = found.at == 0 && old.len() == found.markdown.len();
        if !guard.allow_delete && is_rich_block(&found.block.t) && new.is_empty() && whole {
            return Err(refused(found.block));
        }
        return Ok(splice_keeping_marks(
            &found.block.id,
            found.at,
            old.len(),
            new,
        ));
    }

    if let (1, Some(found)) = (inline_count, inline.first())
        && !starts_block(found)
    {
        let new = &if found.block.t == "td" {
            new.replace('\n', "<br>")
        } else {
            new.to_owned()
        };
        let mut updated = found.markdown.clone();
        updated.replace_range(found.at..found.at + old.len(), new);
        if !guard.allow_delete && is_rich_block(&found.block.t) && updated.trim().is_empty() {
            return Err(refused(found.block));
        }
        let runs = if is_verbatim(&found.block.t) {
            plain_run(updated)
        } else {
            replace_markdown_span(found.block, found.at, found.at + old.len(), new)
        };
        return Ok(vec![replace_op(Block {
            c: runs,
            ..found.block.clone()
        })]);
    }

    if plain_count > 1 || inline_count > 1 {
        return Err(EditError::PassageNotUnique);
    }

    let segments = top_level_segments(&doc.blocks);
    let body = join_segments(&segments);
    match body.matches(old).count() {
        0 => Err(EditError::PassageNotFound),
        1 => plan_body_diff(doc, &segments, &body, &body.replacen(old, new, 1), guard),
        _ => Err(EditError::PassageNotUnique),
    }
}

const PASSAGE_MARK: &str = "\0";

fn plan_blocks_in_passage(
    doc: &Doc,
    found: &InlineMatch,
    old: &str,
    new: &str,
    guard: Guard,
) -> Result<Vec<BlockOp>, EditError> {
    let same: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let block = Block {
        c: mark_passage(&found.block.c, found.at + same, found.at + old.len()),
        ..found.block.clone()
    };
    let (marked, _) = apply_ops(doc, &[replace_op(block)])?;
    let marked = join_segments(&top_level_segments(&marked.blocks));
    let (before, after) = marked
        .split_once(PASSAGE_MARK)
        .ok_or(EditError::PassageNotFound)?;
    let segments = top_level_segments(&doc.blocks);
    let body = join_segments(&segments);
    let new_body = format!("{before}{}{after}", &new[same..]);
    plan_body_diff(doc, &segments, &body, &new_body, guard)
}

fn mark_passage(runs: &[Run], start: usize, end: usize) -> Vec<Run> {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    let mut pos = 0;
    let part = |run: &Run, text: &str| Run {
        text: text.to_owned(),
        marks: run.marks.clone(),
    };
    for run in runs {
        let len = run.text.len();
        if pos < start {
            before.push(part(run, &run.text[..len.min(start - pos)]));
        }
        if pos + len > end {
            after.push(part(run, &run.text[end.saturating_sub(pos)..]));
        }
        pos += len;
    }
    before.extend(plain_run(PASSAGE_MARK.to_owned()));
    before.extend(after);
    before
}

fn plain_run(text: String) -> Vec<Run> {
    if text.is_empty() {
        return Vec::new();
    }
    vec![Run {
        text,
        marks: Vec::new(),
    }]
}

fn replace_op(block: Block) -> BlockOp {
    BlockOp::Replace {
        block_id: block.id.clone(),
        block,
        deleted_ids: Vec::new(),
        old_text: None,
    }
}

fn insert_op(parent_id: &str, index: usize, block: Block) -> BlockOp {
    BlockOp::Insert {
        parent_id: parent_id.to_owned(),
        index,
        block,
    }
}

fn delete_op(block_id: &str) -> BlockOp {
    BlockOp::Delete {
        block_id: block_id.to_owned(),
        parent_id: String::new(),
        index: 0,
        deleted_ids: Vec::new(),
        split_off: Vec::new(),
    }
}

fn splice_keeping_marks(block_id: &str, at: usize, del: usize, ins: &str) -> Vec<BlockOp> {
    let splice = |at, del, ins: &str| BlockOp::Splice {
        block_id: block_id.to_owned(),
        at,
        del,
        ins: ins.to_owned(),
    };
    if ins.is_empty() {
        return vec![splice(at, del, "")];
    }
    vec![splice(at + del, 0, ins), splice(at, del, "")]
}

fn body_of_whole_doc<'a>(
    text: &'a str,
    frontmatter: &str,
    old_body: &str,
) -> Result<&'a str, EditError> {
    let Some((lead, rest)) = split_frontmatter(text).filter(|_| !frontmatter.is_empty()) else {
        return Ok(text);
    };
    let lead = lead.trim();
    if lead == frontmatter.replace("\r\n", "\n").trim() {
        return Ok(rest);
    }
    if old_body.starts_with(lead) {
        return Ok(text);
    }
    Err(invalid(
        "the --- section at the top differs from the document's front matter, which this edit cannot change; send the front matter as exported",
    ))
}

pub fn plan_whole_doc_diff(
    doc: &Doc,
    new_markdown: &str,
    guard: Guard,
) -> Result<Vec<BlockOp>, EditError> {
    let segments = top_level_segments(&doc.blocks);
    let old_body = join_segments(&segments);
    let new_markdown = new_markdown.replace("\r\n", "\n");
    let new_body = body_of_whole_doc(&new_markdown, frontmatter_of(doc), &old_body)?;
    plan_body_diff(doc, &segments, &old_body, new_body, guard)
}

struct Region {
    blocks: std::ops::Range<usize>,
    markdown: String,
}

/// Cuts the changed text at the rich blocks that it still holds whole, so that those keep what markdown cannot say.
fn split_regions(
    blocks: &[Block],
    segments: &[Segment],
    range: std::ops::Range<usize>,
    text: &str,
    out: &mut Vec<Region>,
) {
    deep(|| {
        if range.is_empty() {
            if !text.trim().is_empty() {
                let at = segments
                    .get(range.start)
                    .map_or(blocks.len(), |segment| segment.blocks.start);
                out.push(Region {
                    blocks: at..at,
                    markdown: text.to_owned(),
                });
            }
            return;
        }
        for i in range.clone() {
            let segment = &segments[i];
            if segment.text.is_empty() || !contains_rich(&blocks[segment.blocks.start]) {
                continue;
            }
            let Some((before, after)) = text.split_once(&segment.text) else {
                continue;
            };
            if after.contains(&segment.text)
                || !(before.is_empty() || before.ends_with("\n\n"))
                || !(after.is_empty() || after.starts_with("\n\n"))
            {
                continue;
            }
            let before = before.strip_suffix("\n\n").unwrap_or_default();
            let after = after.strip_prefix("\n\n").unwrap_or_default();
            split_regions(blocks, segments, range.start..i, before, out);
            split_regions(blocks, segments, i + 1..range.end, after, out);
            return;
        }
        out.push(Region {
            blocks: segments[range.start].blocks.start..segments[range.end - 1].blocks.end,
            markdown: text.to_owned(),
        });
    })
}

fn plan_body_diff(
    doc: &Doc,
    segments: &[Segment],
    old_body: &str,
    new_body: &str,
    guard: Guard,
) -> Result<Vec<BlockOp>, EditError> {
    let new_text = new_body.trim_end_matches('\n');
    if old_body == new_text {
        return Ok(Vec::new());
    }
    let mut changed = 0..segments.len();
    let mut left = new_text;
    while let Some(segment) = segments.get(changed.start) {
        if left == segment.text {
            left = "";
            changed.start += 1;
            break;
        }
        let Some(rest) = left
            .strip_prefix(segment.text.as_str())
            .and_then(|rest| rest.strip_prefix("\n\n"))
        else {
            break;
        };
        left = rest;
        changed.start += 1;
    }
    while changed.end > changed.start {
        let segment = &segments[changed.end - 1];
        if left == segment.text {
            left = "";
            changed.end -= 1;
            break;
        }
        let Some(rest) = left
            .strip_suffix(segment.text.as_str())
            .and_then(|rest| rest.strip_suffix("\n\n"))
        else {
            break;
        };
        left = rest;
        changed.end -= 1;
    }
    let mut regions = Vec::new();
    split_regions(&doc.blocks, segments, changed, left, &mut regions);

    let mut used = collect_ids(&doc.blocks);
    let mut ops = Vec::new();
    for (r, region) in regions.into_iter().enumerate().rev() {
        let old = &doc.blocks[region.blocks.clone()];
        let mut new = if region.markdown.trim().is_empty() {
            Vec::new()
        } else {
            import_blocks(&region.markdown)
        };
        if !guard.allow_delete
            && let Some(kind) = dropped_rich_type(old, &new)
        {
            return Err(EditError::RichBlockDeleteRefused(kind));
        }
        for (i, block) in new.iter_mut().enumerate() {
            match old.get(i).filter(|old| old.t == block.t) {
                Some(old) => keep_unchanged_parts(
                    old,
                    &read_back(old),
                    block,
                    &mut used,
                    &format!("diff_{r}_{i}"),
                ),
                None => ensure_fresh_ids(block, &mut used, &format!("diff_{r}_{i}")),
            }
        }
        let common = old.len().min(new.len());
        let added = new.split_off(common);
        for (old, mut block) in old.iter().zip(new) {
            block.id.clone_from(&old.id);
            ops.push(replace_op(block));
        }
        for old in old[common..].iter().rev() {
            ops.push(delete_op(&old.id));
        }
        for (i, block) in added.into_iter().enumerate() {
            ops.push(insert_op("", region.blocks.start + common + i, block));
        }
    }
    Ok(ops)
}

fn keep_unchanged_parts(
    was: &Block,
    was_read: &Block,
    now: &mut Block,
    used: &mut HashSet<String>,
    seed: &str,
) {
    deep(|| {
        if same_markdown(&(was_read, now)) {
            now.clone_from(was);
            return;
        }
        now.id.clone_from(&was.id);
        let was_text = export_prose_runs(&was.c, 0);
        if was_text == export_prose_runs(&was_read.c, 0) && was_text == export_prose_runs(&now.c, 0)
        {
            now.c.clone_from(&was.c);
        }
        let aligned = was.t != "table"
            && was
                .kids
                .iter()
                .map(|kid| &kid.t)
                .eq(was_read.kids.iter().map(|kid| &kid.t));
        let (was_kids, read_kids) = if aligned {
            (&was.kids[..], &was_read.kids[..])
        } else {
            (&[][..], &[][..])
        };
        let last = read_kids
            .iter()
            .rev()
            .zip(now.kids.iter().rev())
            .take_while(same_markdown)
            .count();
        let (was_end, now_end) = (was_kids.len() - last, now.kids.len() - last);
        now.kids[now_end..].clone_from_slice(&was_kids[was_end..]);
        for i in 0..now_end {
            let kid = &mut now.kids[i];
            let kid_seed = format!("{seed}_{i}");
            match was_kids[..was_end].get(i).filter(|was| was.t == kid.t) {
                Some(was) => keep_unchanged_parts(was, &read_kids[i], kid, used, &kid_seed),
                None => ensure_fresh_ids(kid, used, &kid_seed),
            }
        }
    })
}

fn read_back(block: &Block) -> Block {
    match <[Block; 1]>::try_from(import_blocks(&export_block(block, 0))) {
        Ok([read]) if read.t == block.t => read,
        _ => Block::new("", block.t.clone()),
    }
}

fn same_markdown((a, b): &(&Block, &Block)) -> bool {
    a.t == b.t && export_block(a, 0) == export_block(b, 0)
}

/// One op of a patch that an agent wrote. Its offsets may be negative, which the edit refuses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatchOp {
    pub op: String,
    pub id: String,
    pub after: String,
    pub parent: String,
    pub index: i64,
    pub markdown: String,
    pub block: Option<Block>,
    pub key: String,
    pub value: Option<Value>,
    pub at: i64,
    pub del: i64,
    pub ins: String,
    pub start: i64,
    pub end: i64,
    pub mark: Option<Mark>,
    pub mode: String,
    pub new_id: String,
    pub new_type: String,
    pub target_id: String,
    pub source_id: String,
}

const PATCH_FIELDS: [&str; 20] = [
    "op",
    "id",
    "after",
    "parent",
    "index",
    "markdown",
    "block",
    "key",
    "value",
    "at",
    "del",
    "ins",
    "start",
    "end",
    "mark",
    "mode",
    "new_id",
    "new_type",
    "target_id",
    "source_id",
];

impl PatchOp {
    /// Refuses a field that no patch has, as every caller of Go's PatchOp asks its decoder to.
    pub fn decode(value: &Value) -> Result<PatchOp, EditError> {
        let fields = Fields::of(value)?;
        if let Some(name) = fields
            .names()
            .find(|name| !PATCH_FIELDS.contains(&name.as_str()))
        {
            return Err(invalid(format_args!("unknown field {}", quote(name))));
        }
        Ok(PatchOp {
            op: fields.text("op")?,
            id: fields.text("id")?,
            after: fields.text("after")?,
            parent: fields.text("parent")?,
            index: fields.number("index")?,
            markdown: fields.text("markdown")?,
            block: fields.block("block")?,
            key: fields.text("key")?,
            value: fields.get("value").cloned(),
            at: fields.number("at")?,
            del: fields.number("del")?,
            ins: fields.text("ins")?,
            start: fields.number("start")?,
            end: fields.number("end")?,
            mark: fields.mark("mark")?,
            mode: fields.text("mode")?,
            new_id: fields.text("new_id")?,
            new_type: fields.text("new_type")?,
            target_id: fields.text("target_id")?,
            source_id: fields.text("source_id")?,
        })
    }
}

struct Patching {
    doc: Doc,
    used: HashSet<String>,
    planned: Vec<BlockOp>,
    guard: Guard,
}

pub fn plan_patch(doc: &Doc, patches: &[PatchOp], guard: Guard) -> Result<Vec<BlockOp>, EditError> {
    if patches.is_empty() {
        return Err(invalid("patch requires at least one op"));
    }
    let mut patching = Patching {
        doc: doc.clone(),
        used: collect_ids(&doc.blocks),
        planned: Vec::new(),
        guard,
    };
    for (i, patch) in patches.iter().enumerate() {
        patching.add(i, patch)?;
    }
    Ok(patching.planned)
}

impl Patching {
    fn apply(&mut self, i: usize, op: Result<BlockOp, OpError>) -> Result<(), EditError> {
        let committed = op
            .and_then(|op| apply_op(&mut self.doc, op))
            .map_err(|err| err.within(format_args!("patch[{i}]")))?;
        self.planned.push(committed);
        Ok(())
    }

    fn existing(&self, i: usize, id: &str) -> Result<&Block, EditError> {
        find_block(&self.doc.blocks, id)
            .ok_or_else(|| invalid(format_args!("patch[{i}] block {} not found", quote(id))))
    }

    fn add(&mut self, i: usize, patch: &PatchOp) -> Result<(), EditError> {
        match patch.op.as_str() {
            "replace" => self.replace(i, patch),
            "insert_after" | "insert" => self.insert(i, patch),
            "delete" => {
                if patch.id.is_empty() {
                    return Err(invalid(format_args!("patch[{i}] delete requires id")));
                }
                let existing = self.existing(i, &patch.id)?;
                if !self.guard.allow_delete && contains_rich(existing) {
                    return Err(refused(existing));
                }
                self.apply(i, Ok(delete_op(&patch.id)))
            }
            "move" => self.apply(
                i,
                Ok(BlockOp::Move {
                    block_id: patch.id.clone(),
                    parent_id: patch.parent.clone(),
                    index: clamped_index(patch.index),
                    from_parent_id: String::new(),
                    from_index: None,
                }),
            ),
            "set_attr" => self.apply(
                i,
                Ok(BlockOp::SetAttr {
                    block_id: patch.id.clone(),
                    key: patch.key.clone(),
                    value: patch.value.clone(),
                }),
            ),
            "splice" => self.apply(i, splice_of(patch)),
            "format" => self.apply(i, format_of(patch)),
            "split" => {
                let new_id = if patch.new_id.is_empty() {
                    fresh_id(&self.used, &format!("split_{i}"))
                } else {
                    patch.new_id.clone()
                };
                self.used.insert(new_id.clone());
                let split = text_offset("split offset", patch.at).map(|at| BlockOp::Split {
                    block_id: patch.id.clone(),
                    at,
                    new_id,
                    new_type: patch.new_type.clone(),
                    parent_id: String::new(),
                    index: 0,
                });
                self.apply(i, split)
            }
            "join" => {
                if let Some(source) = find_block(&self.doc.blocks, &patch.source_id)
                    && !self.guard.allow_delete
                    && contains_rich(source)
                {
                    return Err(refused(source));
                }
                let join = JoinOp::new(patch.target_id.clone(), patch.source_id.clone());
                self.apply(i, Ok(BlockOp::Join(join)))
            }
            other => Err(invalid(format_args!(
                "patch[{i}] unknown op {}",
                quote(other)
            ))),
        }
    }

    fn replace(&mut self, i: usize, patch: &PatchOp) -> Result<(), EditError> {
        if patch.id.is_empty() {
            return Err(invalid(format_args!("patch[{i}] replace requires id")));
        }
        let existing = self.existing(i, &patch.id)?;
        let mut block = match &patch.block {
            Some(block) => block.clone(),
            None => {
                let imported = import_blocks(&patch.markdown);
                let count = imported.len();
                let [block] = <[Block; 1]>::try_from(imported).map_err(|_| {
                    invalid(format_args!(
                        "patch[{i}] replace markdown must produce 1 block, got {count}"
                    ))
                })?;
                block
            }
        };
        block.id.clone_from(&patch.id);
        let old = std::slice::from_ref(existing);
        let new = std::slice::from_ref(&block);
        if !self.guard.allow_delete && dropped_rich_type(old, new).is_some() {
            return Err(refused(existing));
        }
        for id in collect_ids(old) {
            self.used.remove(&id);
        }
        self.used.insert(patch.id.clone());
        for (k, kid) in block.kids.iter_mut().enumerate() {
            ensure_fresh_ids(kid, &mut self.used, &format!("patch_{i}_{k}"));
        }
        self.apply(i, Ok(replace_op(block)))
    }

    fn insert(&mut self, i: usize, patch: &PatchOp) -> Result<(), EditError> {
        let (parent_id, index) = if patch.op == "insert_after" && !patch.after.is_empty() {
            let (parent_id, at) =
                find_slot(&self.doc.blocks, "", &patch.after).ok_or_else(|| {
                    invalid(format_args!(
                        "patch[{i}] after block {} not found",
                        quote(&patch.after)
                    ))
                })?;
            (parent_id, at as i64 + 1)
        } else {
            (patch.parent.clone(), patch.index)
        };
        let blocks = match &patch.block {
            Some(block) => vec![block.clone()],
            None if patch.markdown.is_empty() => Vec::new(),
            None => import_blocks(&patch.markdown),
        };
        if blocks.is_empty() {
            return Err(invalid(format_args!(
                "patch[{i}] {} requires block or markdown",
                patch.op
            )));
        }
        for (j, mut block) in blocks.into_iter().enumerate() {
            if block.id.is_empty() || self.used.contains(&block.id) {
                ensure_fresh_ids(&mut block, &mut self.used, &format!("patch_{i}_{j}"));
            } else {
                self.used.extend(collect_ids(std::slice::from_ref(&block)));
            }
            let index = clamped_index(index.saturating_add(j as i64));
            self.apply(i, Ok(insert_op(&parent_id, index, block)))?;
        }
        Ok(())
    }
}

fn splice_of(patch: &PatchOp) -> Result<BlockOp, OpError> {
    Ok(BlockOp::Splice {
        block_id: patch.id.clone(),
        at: text_offset("splice at", patch.at)?,
        del: text_offset("splice del", patch.del)?,
        ins: patch.ins.clone(),
    })
}

fn format_of(patch: &PatchOp) -> Result<BlockOp, OpError> {
    let mark = patch
        .mark
        .clone()
        .filter(|_| !patch.id.is_empty())
        .ok_or_else(|| OpError::invalid("format requires block_id and mark"))?;
    Ok(BlockOp::Format {
        block_id: patch.id.clone(),
        add: match patch.mode.as_str() {
            "" | "add" => true,
            "remove" => false,
            _ => return Err(OpError::invalid("format mode must be add or remove")),
        },
        start: text_offset("format start", patch.start)?,
        end: text_offset("format end", patch.end)?,
        mark,
    })
}

pub fn block_canonical_values(doc: &Doc) -> BTreeMap<String, String> {
    let mut values = BTreeMap::new();
    super::each_block(&doc.blocks, &mut |block| {
        values.insert(block.id.clone(), block_text(block));
    });
    values
}

fn export_inline(block: &Block) -> String {
    match block.t.as_str() {
        "code" | "mermaid" | "raw_md" => block.plain_text(),
        "td" => format_table_cell(&block.c),
        "h1" | "h2" | "h3" | "toggle" => export_single_line_runs(&block.c),
        _ => export_prose_runs(&block.c, 0),
    }
}

fn is_verbatim(kind: &str) -> bool {
    matches!(kind, "code" | "mermaid" | "raw_md")
}

fn contains_inline_markdown(text: &str) -> bool {
    text.contains(['*', '_', '`', '~', '[', ']', '<', '>', '\\'])
}

fn replace_markdown_span(block: &Block, start: usize, end: usize, new: &str) -> Vec<Run> {
    let (line_break, escape_pipe) = match block.t.as_str() {
        "td" => ("<br>", true),
        "h1" | "h2" | "h3" | "toggle" => ("<br>", false),
        _ => ("\\\n", false),
    };
    let groups: Vec<_> = export_run_groups(&block.c, line_break, escape_pipe)
        .into_iter()
        .filter(|group| group.end() > start && group.start < end)
        .collect();
    let (Some(first), Some(last)) = (groups.first(), groups.last()) else {
        return block.c.clone();
    };
    let mut markdown: String = groups.iter().map(|group| group.markdown.as_str()).collect();
    let keep_breaks = |text: &str| text.replace("\\\n", "<br>");
    markdown = [
        &keep_breaks(&markdown[..start - first.start]),
        new,
        &keep_breaks(&markdown[end - first.start..]),
    ]
    .concat();
    let mut runs = block.c[..first.runs.start].to_vec();
    runs.extend(parse_inline_runs(&markdown));
    runs.extend_from_slice(&block.c[last.runs.end..]);
    coalesce_runs(runs)
}

const SENTINEL: &str = "ATTNDOCINLINE";

fn is_one_paragraph(text: &str) -> bool {
    if text.contains("\n\n") {
        return false;
    }
    let text = text
        .split('\n')
        .map(|line| line.trim_start_matches([' ', '\t']))
        .collect::<Vec<_>>()
        .join("\n");
    let alone = import_blocks(&format!("{SENTINEL}{text}"));
    let in_numbered_list = import_blocks(&format!("1. {SENTINEL}{text}"));
    matches!(&alone[..], [block] if block.t == "p")
        && matches!(&in_numbered_list[..], [list] if matches!(&list.kids[..], [item] if item.kids.is_empty()))
}

fn parse_inline_runs(markdown: &str) -> Vec<Run> {
    if markdown.is_empty() {
        return Vec::new();
    }
    let blocks = import_markdown(&format!("{SENTINEL}{markdown}")).blocks;
    if blocks.is_empty() {
        return plain_run(markdown.to_owned());
    }
    let mut runs = Vec::new();
    for (i, block) in blocks.into_iter().enumerate() {
        if i > 0 {
            runs.extend(plain_run("\n".to_owned()));
        }
        runs.extend(block.c);
    }
    let mut left = SENTINEL.len();
    for run in &mut runs {
        let cut = left.min(run.text.len());
        run.text = tolerant_text(&run.text.as_bytes()[cut..]).into_owned();
        left -= cut;
    }
    runs.extend(plain_run(
        " ".repeat(markdown.len() - markdown.trim_end_matches(' ').len()),
    ));
    coalesce_runs(runs)
}

fn contains_rich(block: &Block) -> bool {
    deep(|| is_rich_block(&block.t) || block.kids.iter().any(contains_rich))
}

fn dropped_rich_type(before: &[Block], after: &[Block]) -> Option<String> {
    let count = |blocks: &[Block]| {
        let mut counts: HashMap<String, usize> = HashMap::new();
        super::each_block(blocks, &mut |block| {
            if is_rich_block(&block.t) {
                *counts.entry(block.t.clone()).or_default() += 1;
            }
        });
        counts
    };
    let after = count(after);
    count(before)
        .into_iter()
        .filter(|(kind, count)| after.get(kind).copied().unwrap_or_default() < *count)
        .map(|(kind, _)| kind)
        .min()
}

fn ensure_fresh_ids(block: &mut Block, used: &mut HashSet<String>, seed: &str) {
    deep(|| {
        if block.id.is_empty() || used.contains(&block.id) {
            block.id = fresh_id(used, seed);
        }
        used.insert(block.id.clone());
        for (i, kid) in block.kids.iter_mut().enumerate() {
            ensure_fresh_ids(kid, used, &format!("{seed}_{i}"));
        }
    })
}

fn fresh_id(used: &HashSet<String>, seed: &str) -> String {
    (0u64..)
        .map(|n| format!("b_{}", hex(&Sha256::digest(format!("{seed}:{n}"))[..4])))
        .find(|id| !used.contains(id))
        .unwrap_or_default()
}

struct Segment {
    blocks: std::ops::Range<usize>,
    text: String,
}

fn top_level_segments(blocks: &[Block]) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut at = 0;
    for group in blocks.chunk_by(|a, b| a.t == "todo" && b.t == "todo") {
        let range = at..at + group.len();
        at = range.end;
        let text = if group[0].t == "todo" {
            let todos: Vec<String> = group.iter().map(|todo| export_todo(todo, 0)).collect();
            todos.join("\n")
        } else {
            export_block(&group[0], 0)
        };
        if group[0].t == "todo" || !text.is_empty() {
            segments.push(Segment {
                blocks: range,
                text,
            });
        }
    }
    segments
}

fn join_segments(segments: &[Segment]) -> String {
    let texts: Vec<&str> = segments
        .iter()
        .map(|segment| segment.text.as_str())
        .collect();
    texts.join("\n\n")
}

/// The ops that turn one document into the other, or none when no ops can: an op cannot change what neither side's
/// blocks hold.
pub fn plan_doc_diff(from: &Doc, to: &Doc) -> Vec<BlockOp> {
    let page = |doc: &Doc| {
        let page = doc.page.clone().unwrap_or_default();
        (page.width.unwrap_or_default(), page.extra)
    };
    let ((from_width, from_page), (to_width, to_page)) = (page(from), page(to));
    if from.extra != to.extra || from_page != to_page {
        return Vec::new();
    }
    let mut page_ops = Vec::new();
    if from_width != to_width {
        page_ops.push(BlockOp::SetAttr {
            block_id: String::new(),
            key: "page.width".to_owned(),
            value: (!to_width.is_empty()).then(|| Value::String(to_width)),
        });
    }

    let same = |(a, b): &(&Block, &Block)| a == b;
    let prefix = from.blocks.iter().zip(&to.blocks).take_while(same).count();
    let (old, new) = (&from.blocks[prefix..], &to.blocks[prefix..]);
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take_while(same)
        .count();
    let (old, new) = (&old[..old.len() - suffix], &new[..new.len() - suffix]);

    let reached = |ops: &[BlockOp]| {
        apply_ops(from, ops)
            .ok()
            .filter(|(applied, _)| super::canonical_text(applied) == super::canonical_text(to))
            .map(|(_, committed)| committed)
    };
    if old.is_empty() && new.is_empty() {
        return reached(&page_ops).unwrap_or_default();
    }

    let build = |in_place: bool| {
        let kept = |i: usize| {
            in_place
                && matches!((old.get(i), new.get(i)), (Some(old), Some(new)) if !old.id.is_empty() && old.id == new.id)
        };
        let mut ops = page_ops.clone();
        for i in (0..old.len()).rev().filter(|&i| !kept(i)) {
            ops.push(delete_op(&old[i].id));
        }
        for i in (0..old.len()).filter(|&i| kept(i) && old[i] != new[i]) {
            ops.push(
                plain_text_splice(&old[i], &new[i]).unwrap_or_else(|| replace_op(new[i].clone())),
            );
        }
        for i in (0..new.len()).filter(|&i| !kept(i)) {
            ops.push(insert_op("", prefix + i, new[i].clone()));
        }
        ops
    };
    reached(&build(true))
        .or_else(|| reached(&build(false)))
        .unwrap_or_default()
}

fn plain_text_splice(old: &Block, new: &Block) -> Option<BlockOp> {
    let plain =
        |block: &Block| block.kids.is_empty() && block.c.iter().all(|run| run.marks.is_empty());
    if old.t != new.t
        || !plain(old)
        || !plain(new)
        || old.attrs != new.attrs
        || old.extra != new.extra
    {
        return None;
    }
    let (old_text, new_text) = (old.plain_text(), new.plain_text());
    if old_text == new_text {
        return None;
    }
    let (at, del, ins) = super::changed_span(&old_text, &new_text);
    Some(BlockOp::Splice {
        block_id: old.id.clone(),
        at,
        del,
        ins: ins.to_owned(),
    })
}
