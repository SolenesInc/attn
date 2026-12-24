use attn_markdown::nested::deep;
use std::collections::{HashMap, HashSet};

use super::json::Value;
use super::{Block, Doc, SCHEMA_VERSION, canonical_text, collect_ids, stamp_bytes};

pub const ATTR_SYNC_CONFLICT: &str = "sync_conflict";

pub fn merge_two_way_conflict(primary: &Doc, conflict: &Doc) -> (Doc, Vec<String>) {
    let mut extra = conflict.extra.clone();
    extra.extend(primary.extra.clone());
    let mut merge = Merge {
        used: collect_ids(&primary.blocks),
        conflicts: Vec::new(),
    };
    let blocks = merge.lists(&primary.blocks, &conflict.blocks);
    let doc = Doc {
        v: SCHEMA_VERSION,
        page: primary.page.clone().or_else(|| conflict.page.clone()),
        blocks,
        extra,
    };
    (doc, merge.conflicts)
}

struct Merge {
    used: HashSet<String>,
    conflicts: Vec<String>,
}

impl Merge {
    fn lists(&mut self, primary: &[Block], conflict: &[Block]) -> Vec<Block> {
        deep(|| {
            let in_primary: HashSet<&str> = primary.iter().map(|block| block.id.as_str()).collect();
            let at_in_conflict: HashMap<&str, usize> = conflict
                .iter()
                .enumerate()
                .map(|(at, block)| (block.id.as_str(), at))
                .collect();
            let mut emitted = vec![false; conflict.len()];
            let mut out = Vec::with_capacity(primary.len() + conflict.len());
            let mut cursor = 0;
            for block in primary {
                let Some(&at) = at_in_conflict.get(block.id.as_str()) else {
                    out.push(block.clone());
                    continue;
                };
                if at >= cursor {
                    for k in cursor..at {
                        self.emit_new(&conflict[k], &in_primary, &mut emitted[k], &mut out);
                    }
                    cursor = at + 1;
                }
                if !std::mem::replace(&mut emitted[at], true) {
                    self.shared(block, &conflict[at], &mut out);
                }
            }
            for (block, emitted) in conflict.iter().zip(&mut emitted) {
                self.emit_new(block, &in_primary, emitted, &mut out);
            }
            out
        })
    }

    fn emit_new(
        &mut self,
        block: &Block,
        in_primary: &HashSet<&str>,
        emitted: &mut bool,
        out: &mut Vec<Block>,
    ) {
        if *emitted || in_primary.contains(block.id.as_str()) {
            return;
        }
        *emitted = true;
        let mut block = block.clone();
        self.assign_fresh(&mut block, "_sync");
        out.push(block);
    }

    fn shared(&mut self, primary: &Block, conflict: &Block, out: &mut Vec<Block>) {
        let (plain_primary, plain_conflict) = (unflagged(primary), unflagged(conflict));
        if canonical(&plain_primary) == canonical(&plain_conflict) {
            out.push(primary.clone());
            return;
        }
        if holds_same_container(plain_primary, plain_conflict) {
            out.push(Block {
                kids: self.lists(&primary.kids, &conflict.kids).into(),
                ..primary.clone()
            });
            return;
        }
        out.push(primary.clone());
        let mut copy = conflict.clone();
        copy.id = self.unique_id(&conflict.id, "_conflict");
        self.used.insert(copy.id.clone());
        for kid in &mut copy.kids {
            self.assign_fresh(kid, "_conflict");
        }
        copy.attrs
            .insert(ATTR_SYNC_CONFLICT.to_owned(), Value::Bool(true));
        self.conflicts.push(copy.id.clone());
        out.push(copy);
    }

    fn assign_fresh(&mut self, block: &mut Block, suffix: &str) {
        deep(|| {
            if block.id.is_empty() {
                block.id = "b_block".to_owned();
            }
            if self.used.contains(&block.id) {
                block.id = self.unique_id(&block.id, suffix);
            }
            self.used.insert(block.id.clone());
            for kid in &mut block.kids {
                self.assign_fresh(kid, suffix);
            }
        })
    }

    fn unique_id(&self, base: &str, suffix: &str) -> String {
        let first = format!("{base}{suffix}");
        std::iter::once(first)
            .chain((2..).map(|n| format!("{base}{suffix}{n}")))
            .find(|id| !self.used.contains(id))
            .unwrap_or_default()
    }
}

fn unflagged(block: &Block) -> Block {
    deep(|| {
        let mut plain = block.clone();
        plain.attrs.remove(ATTR_SYNC_CONFLICT);
        plain.kids = block.kids.iter().map(unflagged).collect();
        plain
    })
}

fn holds_same_container(mut primary: Block, mut conflict: Block) -> bool {
    let container = matches!(
        primary.t.as_str(),
        "ul" | "ol" | "quote" | "callout" | "toggle" | "columns" | "col" | "table"
    );
    primary.kids.clear();
    conflict.kids.clear();
    container && canonical(&primary) == canonical(&conflict)
}

fn canonical(block: &Block) -> String {
    canonical_text(&Doc {
        v: SCHEMA_VERSION,
        page: None,
        blocks: vec![block.clone()],
        extra: Default::default(),
    })
}

pub fn block_canonical_hash(block: &Block) -> String {
    stamp_bytes(canonical(block).as_bytes())
}
