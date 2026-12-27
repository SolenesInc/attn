use attn_documents::attndoc::{BlockOp, Doc};
use attn_documents::livedoc::{AuthorKind, Edit};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::documents::block_docs::{
    AttributionSpan, BlockDocs, BlockState, BlockThread, Registry, Sidecar,
};

#[methods]
impl BlockState {
    fn commit(&mut self, doc: Doc, file_hash: String, stamp: String, rev: i64) {
        self.doc = doc;
        self.file_hash = file_hash;
        self.stamp = stamp;
        self.rev = rev;
        self.repaired_ids = 0;
    }
}

fn offset_through_splice(mut pos: i64, at: i64, del: i64, ins: i64) -> i64 {
    if del > 0 && pos > at {
        pos = at.max(pos - del);
    }
    if ins > 0 && at < pos {
        pos += ins;
    }
    pos
}

#[methods]
impl BlockThread {
    fn go_through_splice(&mut self, at: i64, del: i64, ins: i64) {
        if self.start == 0 && self.end == 0 {
            return;
        }
        if del > 0 {
            for offset in [&mut self.start, &mut self.end] {
                if *offset > at {
                    *offset = at.max(*offset - del);
                }
            }
        }
        if ins > 0 {
            if at <= self.start {
                self.start += ins;
            }
            if at < self.end {
                self.end += ins;
            }
        }
    }
}

#[methods]
impl Sidecar {
    fn go_through(&mut self, ops: &[BlockOp], edit: &Edit) {
        let is_attributed = edit.author.kind != AuthorKind::User && !edit.id.is_empty();
        if is_attributed {
            self.edits.insert(edit.id.clone(), edit.clone());
        }
        let span = |block_id: &str, start: i64, len: usize| AttributionSpan {
            block_id: block_id.to_owned(),
            start,
            end: start + len as i64,
            edit_id: edit.id.clone(),
        };
        for op in ops {
            match op {
                BlockOp::Splice {
                    block_id,
                    at,
                    del,
                    ins,
                } => {
                    let (at, del, len) = (*at as i64, *del as i64, ins.len() as i64);
                    for span in self.spans.iter_mut().filter(|it| it.block_id == *block_id) {
                        span.start = offset_through_splice(span.start, at, del, len);
                        span.end = offset_through_splice(span.end, at, del, len);
                    }
                    if is_attributed && !ins.is_empty() {
                        self.spans.push(span(block_id, at, ins.len()));
                    }
                    let threads = self.threads.iter_mut();
                    for thread in threads.filter(|it| it.block_id == *block_id) {
                        thread.go_through_splice(at, del, len);
                    }
                }
                BlockOp::Delete { block_id, .. } => {
                    let threads = self.threads.iter_mut();
                    for thread in threads.filter(|it| it.block_id == *block_id) {
                        thread.block_id = String::new();
                        (thread.start, thread.end) = (0, 0);
                    }
                }
                BlockOp::Replace {
                    block_id, block, ..
                } if is_attributed => {
                    self.spans.push(span(block_id, 0, block.plain_text().len()));
                }
                _ => {}
            }
        }
    }
}

#[methods]
impl BlockDocs {
    /// Names the machine anew in the documents that are open from it.
    pub fn rekey_host(&self, old: &str, new: &str) {
        let mut registry = self.0.lock();
        let Registry { by_key, by_id } = &mut *registry;
        for (id, open) in by_id.iter() {
            let mut backing = open.doc.backing.lock();
            let old_key = backing.key();
            let Some(next) = backing.rehosted(old, new) else {
                continue;
            };
            *backing = next;
            let profile = &open.doc.profile_id;
            by_key.remove(&(profile.clone(), old_key));
            by_key.insert((profile.clone(), backing.key()), id.clone());
        }
    }
}
