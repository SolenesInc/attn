#![cfg_attr(not(test), expect(dead_code))]
//! The live document's text and attribution, the same as the daemon's internal/livedoc: the app
//! applies the daemon's ops in rev order with these and must reach the daemon's exact spans.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Splice {
    pub(crate) at: usize,
    #[serde(default)]
    pub(crate) del: usize,
    #[serde(default)]
    pub(crate) ins: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Op {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) base: usize,
    pub(crate) client: String,
    #[serde(default)]
    pub(crate) splices: Vec<Splice>,
}

/// `a` rewritten to apply after `b`, when both were made against the same text. Two inserts at
/// one place go in client order, lower first.
pub(crate) fn transform(a: &Op, b: &Op) -> Op {
    if b.splices.is_empty() {
        return a.clone();
    }
    let (splices, _) = transform_lists(
        deletes_and_inserts(&a.splices),
        deletes_and_inserts(&b.splices),
        a.client < b.client,
    );
    Op {
        splices,
        ..a.clone()
    }
}

fn deletes_and_inserts(splices: &[Splice]) -> Vec<Splice> {
    let mut out = Vec::new();
    for s in splices {
        if s.del > 0 {
            out.push(Splice {
                at: s.at,
                del: s.del,
                ins: String::new(),
            });
        }
        if !s.ins.is_empty() {
            out.push(Splice {
                at: s.at,
                del: 0,
                ins: s.ins.clone(),
            });
        }
    }
    out
}

fn transform_lists(
    mut a: Vec<Splice>,
    b: Vec<Splice>,
    a_first: bool,
) -> (Vec<Splice>, Vec<Splice>) {
    let mut b_after_a = Vec::new();
    for splice in b {
        let mut pieces = vec![splice];
        let mut next = Vec::with_capacity(a.len());
        for s in a {
            let (after, rest) = transform_over_pieces(s, pieces, a_first);
            next.extend(after);
            pieces = rest;
        }
        a = next;
        b_after_a.extend(pieces);
    }
    (a, b_after_a)
}

fn transform_over_pieces(
    s: Splice,
    pieces: Vec<Splice>,
    a_first: bool,
) -> (Vec<Splice>, Vec<Splice>) {
    let mut s_after = vec![s];
    let mut pieces_after = Vec::new();
    for p in pieces {
        let mut ps = vec![p];
        let mut next = Vec::with_capacity(s_after.len());
        for x in s_after {
            let (after, rest) = if ps.len() == 1 {
                transform_pair(&x, &ps[0], a_first)
            } else {
                transform_lists(vec![x], ps, a_first)
            };
            next.extend(after);
            ps = rest;
        }
        s_after = next;
        pieces_after.extend(ps);
    }
    (s_after, pieces_after)
}

fn insert(at: usize, ins: &str) -> Splice {
    Splice {
        at,
        del: 0,
        ins: ins.to_owned(),
    }
}

fn delete(at: usize, del: usize) -> Splice {
    Splice {
        at,
        del,
        ins: String::new(),
    }
}

fn transform_pair(a: &Splice, b: &Splice, a_first: bool) -> (Vec<Splice>, Vec<Splice>) {
    if a.del > 0 && b.del > 0 {
        return (after_delete(a, b), after_delete(b, a));
    }
    if a.del > 0 {
        return (
            around_insert(a, b),
            vec![insert(through_delete(b.at, a), &b.ins)],
        );
    }
    if b.del > 0 {
        return (
            vec![insert(through_delete(a.at, b), &a.ins)],
            around_insert(b, a),
        );
    }
    if a.at < b.at || a.at == b.at && a_first {
        return (vec![a.clone()], vec![insert(b.at + a.ins.len(), &b.ins)]);
    }
    (vec![insert(a.at + b.ins.len(), &a.ins)], vec![b.clone()])
}

fn through_delete(at: usize, d: &Splice) -> usize {
    if at <= d.at {
        at
    } else if at < d.at + d.del {
        d.at
    } else {
        at - d.del
    }
}

fn after_delete(a: &Splice, d: &Splice) -> Vec<Splice> {
    let (start, end) = (through_delete(a.at, d), through_delete(a.at + a.del, d));
    if end == start {
        return Vec::new();
    }
    vec![delete(start, end - start)]
}

fn around_insert(d: &Splice, ins: &Splice) -> Vec<Splice> {
    let n = ins.ins.len();
    if ins.at <= d.at {
        vec![delete(d.at + n, d.del)]
    } else if ins.at >= d.at + d.del {
        vec![d.clone()]
    } else {
        vec![
            delete(d.at, ins.at - d.at),
            delete(d.at + n, d.at + d.del - ins.at),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum AuthorKind {
    User,
    Refine,
    Agent,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Author {
    pub(crate) kind: AuthorKind,
    #[serde(default)]
    pub(crate) session_id: String,
    #[serde(default)]
    pub(crate) harness: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) model_call: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Edit {
    pub(crate) id: String,
    pub(crate) author: Author,
    #[serde(default)]
    pub(crate) activity: String,
    pub(crate) at: String,
    #[serde(default)]
    pub(crate) reviewed: bool,
}

impl Edit {
    fn by_user(&self) -> bool {
        self.author.kind == AuthorKind::User
    }

    fn one_principal_with(&self, other: &Edit) -> bool {
        if self.id == other.id {
            return true;
        }
        let (a, b) = (&self.author, &other.author);
        a.kind == AuthorKind::Agent
            && b.kind == AuthorKind::Agent
            && !a.session_id.is_empty()
            && a.session_id == b.session_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Span {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) edit: String,
}

/// A zero-width mark where an edit removed text. Marks at one offset keep their order.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Tombstone {
    pub(crate) at: usize,
    pub(crate) edit: String,
    pub(crate) removed: Fragment,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Fragment {
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) spans: Vec<Span>,
    #[serde(default)]
    pub(crate) tombstones: Vec<Tombstone>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Document {
    #[serde(flatten)]
    pub(crate) fragment: Fragment,
    #[serde(default)]
    pub(crate) edits: BTreeMap<String, Edit>,
}

impl Document {
    pub(crate) fn new(text: &str) -> Document {
        Document {
            fragment: Fragment {
                text: text.to_owned(),
                ..Fragment::default()
            },
            ..Document::default()
        }
    }

    /// Applies the op's splices in order, each at offsets in the text the splice before it left.
    /// Changes nothing when any splice does not fit.
    pub(crate) fn apply(&mut self, op: &Op, by: &Edit) -> Result<(), String> {
        if !by.by_user() {
            if by.id.is_empty() {
                return Err("an edit needs an id".to_owned());
            }
            if self.edits.contains_key(&by.id) {
                return Err(format!("edit {} already exists", by.id));
            }
        }
        let own = |id: &str| {
            let edit = if id == by.id {
                Some(by)
            } else {
                self.edits.get(id)
            };
            edit.is_some_and(|e| !e.reviewed && e.one_principal_with(by))
        };
        let mut f = Cow::Borrowed(&self.fragment);
        let mut removes = false;
        for (i, s) in op.splices.iter().enumerate() {
            f.fits(s).map_err(|e| format!("splice {i}: {e}"))?;
            if s.del > 0 {
                f = Cow::Owned(f.deleted(s.at, s.at + s.del, by, &own));
                removes = true;
            }
            if !s.ins.is_empty() {
                f = Cow::Owned(f.inserted(s.at, &s.ins, by));
            }
        }
        self.fragment = f.into_owned();
        if !by.by_user() {
            self.edits.insert(by.id.clone(), by.clone());
        }
        if removes || !by.by_user() {
            self.drop_unreferenced_edits();
        }
        Ok(())
    }

    /// Takes an unreviewed edit out wherever it is, inside removed text too: its text goes and its
    /// removed text comes back with its authors. Answers the splices that changed the text, in
    /// order.
    pub(crate) fn revert(&mut self, id: &str) -> Result<Vec<Splice>, String> {
        match self.edits.get(id) {
            None => return Err(format!("no edit {id}")),
            Some(e) if e.reviewed => return Err(format!("edit {id} is reviewed")),
            Some(_) => {}
        }
        let (f, splices) = self.fragment.reverted(id);
        self.fragment = f;
        self.drop_unreferenced_edits();
        Ok(splices)
    }

    /// Marks an edit reviewed and forgets the text it removed; its spans stay.
    pub(crate) fn review(&mut self, id: &str) -> Result<(), String> {
        let Some(e) = self.edits.get_mut(id) else {
            return Err(format!("no edit {id}"));
        };
        e.reviewed = true;
        self.fragment = self.fragment.without_marks_of(id);
        self.drop_unreferenced_edits();
        Ok(())
    }

    fn drop_unreferenced_edits(&mut self) {
        let mut used = BTreeSet::new();
        self.fragment.references(&mut used);
        self.edits.retain(|id, _| used.contains(id.as_str()));
    }
}

impl Fragment {
    fn references<'a>(&'a self, used: &mut BTreeSet<&'a str>) {
        for sp in &self.spans {
            used.insert(&sp.edit);
        }
        for t in &self.tombstones {
            used.insert(&t.edit);
            t.removed.references(used);
        }
    }

    fn fits(&self, s: &Splice) -> Result<(), String> {
        let len = self.text.len();
        if s.at + s.del > len {
            return Err(format!(
                "{} bytes at {} do not fit in {len} bytes of text",
                s.del, s.at
            ));
        }
        if !self.text.is_char_boundary(s.at) || !self.text.is_char_boundary(s.at + s.del) {
            return Err(format!("{} bytes at {} split a character", s.del, s.at));
        }
        Ok(())
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.tombstones.is_empty()
    }

    fn deleted(&self, at: usize, end: usize, by: &Edit, own: &dyn Fn(&str) -> bool) -> Fragment {
        let mut mark = Vec::new();
        if !by.by_user() && !by.reviewed {
            let removed = self.cut(at, end).without_text_of(own);
            if !removed.is_empty() {
                mark.push(Tombstone {
                    at,
                    edit: by.id.clone(),
                    removed,
                });
            }
        }
        self.without(at, end, mark)
    }

    fn reverted(&self, id: &str) -> (Fragment, Vec<Splice>) {
        let mut f = self.clone();
        let mut splices = Vec::new();
        for i in (0..f.spans.len()).rev() {
            if f.spans[i].edit == id {
                let (start, end) = (f.spans[i].start, f.spans[i].end);
                f = f.collapsed(start, end);
                splices.push(delete(start, end - start));
            }
        }
        while let Some(i) = f.last_mark_of(id) {
            let t = f.tombstones[i].clone();
            f = f.restored(i);
            if !t.removed.text.is_empty() {
                splices.push(insert(t.at, &t.removed.text));
            }
        }
        f.tombstones = std::mem::take(&mut f.tombstones)
            .into_iter()
            .filter_map(|mut t| {
                t.removed = t.removed.reverted(id).0;
                (!t.removed.is_empty()).then_some(t)
            })
            .collect();
        (f, splices)
    }

    fn collapsed(&self, at: usize, end: usize) -> Fragment {
        let inside = self
            .tombstones
            .iter()
            .filter(|t| t.at > at && t.at < end)
            .map(|t| Tombstone { at, ..t.clone() })
            .collect();
        self.without(at, end, inside)
    }

    fn without(&self, at: usize, end: usize, in_place_of_inside: Vec<Tombstone>) -> Fragment {
        let n = end - at;
        let mut out = Fragment {
            text: [&self.text[..at], &self.text[end..]].concat(),
            ..Fragment::default()
        };
        for sp in &self.spans {
            if sp.end <= at {
                out.spans.push(sp.clone());
            } else if sp.start >= end {
                out.spans.push(Span {
                    start: sp.start - n,
                    end: sp.end - n,
                    edit: sp.edit.clone(),
                });
            } else {
                let kept = Span {
                    start: sp.start.min(at),
                    end: sp.end.max(end) - n,
                    edit: sp.edit.clone(),
                };
                if kept.end > kept.start {
                    out.spans.push(kept);
                }
            }
        }
        out.tombstones
            .extend(self.tombstones.iter().filter(|t| t.at <= at).cloned());
        out.tombstones.extend(in_place_of_inside);
        out.tombstones.extend(
            self.tombstones
                .iter()
                .filter(|t| t.at >= end)
                .map(|t| Tombstone {
                    at: t.at - n,
                    ..t.clone()
                }),
        );
        out.spans = joined(out.spans);
        out
    }

    fn cut(&self, at: usize, end: usize) -> Fragment {
        let mut out = Fragment {
            text: self.text[at..end].to_owned(),
            ..Fragment::default()
        };
        for sp in &self.spans {
            let (s, e) = (sp.start.max(at), sp.end.min(end));
            if e > s {
                out.spans.push(Span {
                    start: s - at,
                    end: e - at,
                    edit: sp.edit.clone(),
                });
            }
        }
        out.tombstones.extend(
            self.tombstones
                .iter()
                .filter(|t| t.at > at && t.at < end)
                .map(|t| Tombstone {
                    at: t.at - at,
                    ..t.clone()
                }),
        );
        out
    }

    fn without_text_of(mut self, drop: &dyn Fn(&str) -> bool) -> Fragment {
        for i in (0..self.spans.len()).rev() {
            if drop(&self.spans[i].edit) {
                let (start, end) = (self.spans[i].start, self.spans[i].end);
                self = self.collapsed(start, end);
            }
        }
        self
    }

    fn inserted(&self, at: usize, ins: &str, by: &Edit) -> Fragment {
        let mut added = Fragment {
            text: ins.to_owned(),
            ..Fragment::default()
        };
        if !by.by_user() {
            added.spans.push(Span {
                start: 0,
                end: ins.len(),
                edit: by.id.clone(),
            });
        }
        let before = self.tombstones.iter().take_while(|t| t.at <= at).count();
        self.with(at, &added, before)
    }

    fn last_mark_of(&self, id: &str) -> Option<usize> {
        self.tombstones.iter().rposition(|t| t.edit == id)
    }

    fn restored(&self, i: usize) -> Fragment {
        let mut rest = self.clone();
        let t = rest.tombstones.remove(i);
        rest.with(t.at, &t.removed, i)
    }

    fn with(&self, at: usize, added: &Fragment, marks_before: usize) -> Fragment {
        let n = added.text.len();
        let mut out = Fragment {
            text: [&self.text[..at], added.text.as_str(), &self.text[at..]].concat(),
            ..Fragment::default()
        };
        let mut after = Vec::new();
        for sp in &self.spans {
            if sp.end <= at {
                out.spans.push(sp.clone());
            } else if sp.start >= at {
                after.push(Span {
                    start: sp.start + n,
                    end: sp.end + n,
                    edit: sp.edit.clone(),
                });
            } else {
                out.spans.push(Span {
                    start: sp.start,
                    end: at,
                    edit: sp.edit.clone(),
                });
                after.push(Span {
                    start: at + n,
                    end: sp.end + n,
                    edit: sp.edit.clone(),
                });
            }
        }
        out.spans.extend(added.spans.iter().map(|sp| Span {
            start: sp.start + at,
            end: sp.end + at,
            edit: sp.edit.clone(),
        }));
        out.spans.extend(after);
        out.spans = joined(out.spans);
        out.tombstones
            .extend(self.tombstones[..marks_before].iter().cloned());
        out.tombstones
            .extend(added.tombstones.iter().map(|t| Tombstone {
                at: t.at + at,
                ..t.clone()
            }));
        out.tombstones
            .extend(self.tombstones[marks_before..].iter().map(|t| Tombstone {
                at: t.at + n,
                ..t.clone()
            }));
        out
    }

    fn without_marks_of(&self, id: &str) -> Fragment {
        let tombstones = self
            .tombstones
            .iter()
            .filter(|t| t.edit != id)
            .map(|t| Tombstone {
                removed: t.removed.without_marks_of(id),
                ..t.clone()
            })
            .filter(|t| !t.removed.is_empty())
            .collect();
        Fragment {
            tombstones,
            ..self.clone()
        }
    }
}

fn joined(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for sp in spans {
        if let Some(last) = out.last_mut()
            && last.end == sp.start
            && last.edit == sp.edit
        {
            last.end = sp.end;
            continue;
        }
        out.push(sp);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const VECTORS: &str =
        include_str!("../../../../../internal/livedoc/testdata/transform-vectors.json");

    #[derive(Deserialize)]
    struct Vectors {
        transforms: Vec<TransformCase>,
        documents: Vec<Scenario>,
    }

    #[derive(Deserialize)]
    struct TransformCase {
        a: Op,
        b: Op,
        a_after_b: Op,
        b_after_a: Op,
    }

    #[derive(Deserialize)]
    struct Scenario {
        start: String,
        steps: Vec<Step>,
    }

    #[derive(Deserialize)]
    struct Step {
        op: Option<Op>,
        by: Option<Edit>,
        #[serde(default)]
        revert: String,
        #[serde(default)]
        review: String,
        #[serde(default)]
        fails: bool,
        #[serde(default)]
        splices: Vec<Splice>,
        after: Document,
    }

    #[test]
    fn transform_and_apply_reach_the_daemons_result_for_every_vector_in_the_shared_corpus() {
        let vectors: Vectors = serde_json::from_str(VECTORS).expect("the corpus parses");
        for (i, tc) in vectors.transforms.iter().enumerate() {
            assert_eq!(
                transform(&tc.a, &tc.b),
                tc.a_after_b,
                "transform {i}: a after b"
            );
            assert_eq!(
                transform(&tc.b, &tc.a),
                tc.b_after_a,
                "transform {i}: b after a"
            );
        }
        for (i, sc) in vectors.documents.iter().enumerate() {
            let mut doc = Document::new(&sc.start);
            for (j, step) in sc.steps.iter().enumerate() {
                let result = if !step.revert.is_empty() {
                    doc.revert(&step.revert)
                } else if !step.review.is_empty() {
                    doc.review(&step.review).map(|()| Vec::new())
                } else {
                    let (op, by) = (
                        step.op.as_ref().expect("an op"),
                        step.by.as_ref().expect("an author"),
                    );
                    doc.apply(op, by).map(|()| Vec::new())
                };
                assert_eq!(
                    result.is_err(),
                    step.fails,
                    "document {i} step {j}: {result:?}"
                );
                assert_eq!(
                    result.unwrap_or_default(),
                    step.splices,
                    "document {i} step {j}: splices"
                );
                assert_eq!(doc, step.after, "document {i} step {j}");
            }
        }
    }
}
