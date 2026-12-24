use std::collections::HashSet;

use crate::json::{Map, Value};
use crate::nested::{Nested, deep};

pub const SCHEMA_VERSION: i64 = 1;

#[derive(Clone, Debug, PartialEq)]
pub struct Doc {
    pub v: i64,
    pub page: Option<Page>,
    pub blocks: Vec<Block>,
    pub extra: Map,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Page {
    pub width: Option<String>,
    pub extra: Map,
}

impl Page {
    pub(super) fn is_empty(&self) -> bool {
        self.width.is_none() && self.extra.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub id: String,
    pub t: String,
    pub attrs: Map,
    pub c: Vec<Run>,
    pub kids: Nested<Vec<Block>>,
    pub extra: Map,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub tag: String,
    pub args: Vec<Value>,
}

impl Block {
    pub fn new(id: impl Into<String>, t: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            t: t.into(),
            attrs: Map::new(),
            c: Vec::new(),
            kids: Nested::new(),
            extra: Map::new(),
        }
    }

    pub fn with_text(id: impl Into<String>, t: impl Into<String>, text: impl Into<String>) -> Self {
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
            attrs: Map::new(),
            c,
            kids: Nested::new(),
            extra: Map::new(),
        }
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for run in &self.c {
            out.push_str(&run.text);
        }
        out
    }
}

impl Doc {
    pub fn block(&self, id: &str) -> Option<&Block> {
        find_block_ref(&self.blocks, id)
    }

    pub fn block_location(&self, id: &str) -> Option<(String, usize)> {
        find_block_loc(&self.blocks, "", id)
    }

    pub fn all_ids(&self) -> HashSet<String> {
        let mut ids = HashSet::new();
        collect_ids(&self.blocks, &mut ids);
        ids
    }

    pub fn next_id(&self, prefix: &str) -> String {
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

    pub fn word_count(&self) -> usize {
        count_words(&self.blocks)
    }

    pub fn has_sync_conflict(&self) -> bool {
        blocks_have_sync_conflict(&self.blocks)
    }

    pub fn title(&self) -> Option<String> {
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
    deep(|| {
        for blk in blocks {
            if blk.id == id {
                return Some(blk);
            }
            if let Some(found) = find_block_ref(&blk.kids, id) {
                return Some(found);
            }
        }
        None
    })
}

fn find_block_loc(blocks: &[Block], parent: &str, id: &str) -> Option<(String, usize)> {
    deep(|| {
        for (idx, blk) in blocks.iter().enumerate() {
            if blk.id == id {
                return Some((parent.to_owned(), idx));
            }
            if let Some(found) = find_block_loc(&blk.kids, &blk.id, id) {
                return Some(found);
            }
        }
        None
    })
}

fn collect_ids(blocks: &[Block], out: &mut HashSet<String>) {
    deep(|| {
        for blk in blocks {
            out.insert(blk.id.clone());
            collect_ids(&blk.kids, out);
        }
    })
}

fn count_words(blocks: &[Block]) -> usize {
    deep(|| {
        let mut total = 0usize;
        for blk in blocks {
            for run in &blk.c {
                total += run.text.split_whitespace().count();
            }
            total += count_words(&blk.kids);
        }
        total
    })
}

fn blocks_have_sync_conflict(blocks: &[Block]) -> bool {
    deep(|| {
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
    })
}
