//! The live document's text and attribution, the same as the daemon's internal/livedoc: the app
//! applies the daemon's ops in rev order with these and must reach the daemon's exact spans. An
//! editor's [`Client`] keeps that confirmed copy beside the typing the daemon has not confirmed.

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
    #[serde(default)]
    pub(crate) client: String,
    #[serde(default)]
    pub(crate) splices: Vec<Splice>,
}

/// `a` rewritten to apply after `b`, and `b` to apply after `a`, when both were made against
/// the same text; at one place `a`'s insert goes first when `a_first`.
pub(crate) fn transform_both(
    a: &[Splice],
    b: &[Splice],
    a_first: bool,
) -> (Vec<Splice>, Vec<Splice>) {
    if a.is_empty() || b.is_empty() {
        return (a.to_vec(), b.to_vec());
    }
    transform_lists(deletes_and_inserts(a), deletes_and_inserts(b), a_first)
}

/// Where byte `at` of a text is once `splices` applied to it, in order: inside removed text it
/// goes to where the text was, and text inserted right at it lands after it.
pub(crate) fn map_offset(mut at: usize, splices: &[Splice]) -> usize {
    for s in splices {
        at = through_delete(at, s);
        if at > s.at {
            at += s.ins.len();
        }
    }
    at
}

/// `text` with `splices` applied in order, or nothing when one does not fit.
fn applied(text: &str, splices: &[Splice]) -> Option<String> {
    let mut out = text.to_owned();
    for s in splices {
        let end = s.at.checked_add(s.del)?;
        if end > out.len() || !out.is_char_boundary(s.at) || !out.is_char_boundary(end) {
            return None;
        }
        out.replace_range(s.at..end, &s.ins);
    }
    Some(out)
}

/// How many steps of the edit graph [`diff_lines`] explores before it replaces the rest
/// whole, the budget the daemon's reconcile measured: 1M steps found the same splices as 10M on
/// the largest Notebook file (internal/textdiff, s-de2mfq n-bcpwj3).
const DIFF_STEPS: usize = 1 << 20;

/// The splices that turn `a` into `b` a whole line at a time, keeping the longest run of
/// lines they share in place (Myers' greedy algorithm).
pub(crate) fn diff_lines(a: &str, b: &str) -> Vec<Splice> {
    let (la, lb): (Vec<&str>, Vec<&str>) = (
        a.split_inclusive('\n').collect(),
        b.split_inclusive('\n').collect(),
    );
    let head = la.iter().zip(&lb).take_while(|(x, y)| x == y).count();
    let tail = la[head..]
        .iter()
        .rev()
        .zip(lb[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&la[head..la.len() - tail], &lb[head..lb.len() - tail]);
    let mut kept: Vec<(usize, usize)> = shared_lines(ma, mb)
        .into_iter()
        .map(|(i, j)| (i + head, j + head))
        .collect();
    kept.push((la.len() - tail, lb.len() - tail));
    let mut splices = Vec::new();
    let (mut i, mut j, mut at) = (
        head,
        head,
        lb[..head].iter().map(|l| l.len()).sum::<usize>(),
    );
    for (ki, kj) in kept {
        let del: usize = la[i..ki].iter().map(|l| l.len()).sum();
        let ins: String = lb[j..kj].concat();
        if del > 0 || !ins.is_empty() {
            splices.push(Splice {
                at,
                del,
                ins: ins.clone(),
            });
        }
        at += ins.len() + lb.get(kj).map_or(0, |l| l.len());
        (i, j) = (ki + 1, kj + 1);
    }
    splices
}

/// The pairs of line indices `a` and `b` keep in common, in order: Myers' shortest edit
/// script, or none past [`DIFF_STEPS`], which replaces the lines whole.
fn shared_lines(a: &[&str], b: &[&str]) -> Vec<(usize, usize)> {
    let (n, m) = (a.len() as isize, b.len() as isize);
    let off = n + m;
    let at = |k: isize| (off + k) as usize;
    let mut v = vec![0isize; 2 * off as usize + 2];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut steps = 0usize;
    let mut depth = None;
    'search: for d in 0..=off {
        trace.push(v[at(-d)..=at(d)].to_vec());
        for k in (-d..=d).step_by(2) {
            steps += 1;
            if steps > DIFF_STEPS {
                return Vec::new();
            }
            let down = k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]);
            let mut x = if down { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                depth = Some(d);
                break 'search;
            }
        }
    }
    let Some(depth) = depth else {
        return Vec::new();
    };
    let mut pairs = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (0..=depth).rev() {
        let before = &trace[d as usize];
        let got = |k: isize| before[(k + d) as usize];
        let k = x - y;
        let down = k == -d || (k != d && got(k - 1) < got(k + 1));
        let pk = if down { k + 1 } else { k - 1 };
        let px = if d == 0 { 0 } else { got(pk) };
        let py = px - pk;
        while x > px && y > py.max(0) {
            x -= 1;
            y -= 1;
            pairs.push((x as usize, y as usize));
        }
        (x, y) = (px, py);
    }
    pairs.reverse();
    pairs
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
    #[serde(default)]
    pub(crate) at: String,
    #[serde(default)]
    pub(crate) reviewed: bool,
}

impl Edit {
    fn user() -> Edit {
        Edit {
            id: String::new(),
            author: Author {
                kind: AuthorKind::User,
                session_id: String::new(),
                harness: String::new(),
                name: String::new(),
                model_call: String::new(),
            },
            activity: String::new(),
            at: String::new(),
            reviewed: false,
        }
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SuggestionState {
    Pending,
    Ready,
    Failed,
    Stale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum SuggestionMode {
    Replace,
    InsertAfter,
}

/// Proposed text for `start..end`, which held `asked` when it was asked for; `edit` names the
/// edit it becomes on accept, written by `author`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Suggestion {
    pub(crate) id: String,
    pub(crate) edit: String,
    pub(crate) author: Author,
    #[serde(default)]
    pub(crate) action: String,
    #[serde(default)]
    pub(crate) ask: String,
    pub(crate) start: usize,
    pub(crate) end: usize,
    #[serde(default)]
    pub(crate) asked: String,
    pub(crate) state: SuggestionState,
    #[serde(default)]
    pub(crate) alternatives: Vec<String>,
    #[serde(default)]
    pub(crate) error: String,
    pub(crate) mode: SuggestionMode,
}

impl Suggestion {
    fn through(mut self, s: &Splice) -> Suggestion {
        if s.del > 0 {
            if s.at < self.end && s.at + s.del > self.start {
                self.go_stale();
            }
            self.start = through_delete(self.start, s);
            self.end = through_delete(self.end, s);
        }
        let n = s.ins.len();
        if n > 0 {
            if s.at > self.start && s.at < self.end {
                self.go_stale();
            }
            if self.start >= s.at {
                self.start += n;
            }
            if self.end > s.at {
                self.end += n;
            }
            self.end = self.end.max(self.start);
        }
        self
    }

    fn go_stale(&mut self) {
        if matches!(
            self.state,
            SuggestionState::Pending | SuggestionState::Ready
        ) {
            self.state = SuggestionState::Stale;
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Document {
    #[serde(flatten)]
    pub(crate) fragment: Fragment,
    #[serde(default)]
    pub(crate) edits: BTreeMap<String, Edit>,
    #[serde(default)]
    pub(crate) suggestions: Vec<Suggestion>,
}

impl Document {
    #[cfg(test)]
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
            self.suggestions.retain(|s| s.edit != by.id);
        }
        if removes || !by.by_user() {
            self.drop_unreferenced_edits();
        }
        self.move_suggestions(&op.splices);
        Ok(())
    }

    /// Adds `s`, or replaces the suggestion with its id. Its range must fit the text.
    pub(crate) fn suggest(&mut self, s: Suggestion) -> Result<(), String> {
        if s.id.is_empty() || s.edit.is_empty() {
            return Err("a suggestion needs an id and an edit".to_owned());
        }
        let text = &self.fragment.text;
        if s.start > s.end
            || s.end > text.len()
            || !text.is_char_boundary(s.start)
            || !text.is_char_boundary(s.end)
        {
            return Err(format!(
                "suggestion {}: range {}..{} does not fit a text of {} bytes",
                s.id,
                s.start,
                s.end,
                text.len()
            ));
        }
        match self.suggestions.iter_mut().find(|o| o.id == s.id) {
            Some(known) => *known = s,
            None => self.suggestions.push(s),
        }
        Ok(())
    }

    /// Drops the suggestion `id`, if there is one.
    pub(crate) fn dismiss(&mut self, id: &str) {
        self.suggestions.retain(|s| s.id != id);
    }

    fn move_suggestions(&mut self, splices: &[Splice]) {
        for s in splices {
            for suggestion in &mut self.suggestions {
                *suggestion = suggestion.clone().through(s);
            }
        }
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
        self.move_suggestions(&splices);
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

/// One sequenced change of `live_doc_ops`, which every client applies in rev order.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Entry {
    pub(crate) rev: usize,
    pub(crate) kind: EntryKind,
    #[serde(default)]
    pub(crate) op: Option<Op>,
    #[serde(default)]
    pub(crate) edit: Option<Edit>,
    #[serde(default)]
    pub(crate) edit_id: String,
    #[serde(default)]
    pub(crate) suggestion: Option<Suggestion>,
    #[serde(default)]
    pub(crate) suggestion_id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EntryKind {
    Splices,
    Revert,
    Review,
    Author,
    Suggest,
    Dismiss,
}

/// The document as the daemon holds it at `rev`, sent to the client that opened it.
#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Snapshot {
    pub(crate) doc: String,
    pub(crate) client: String,
    pub(crate) rev: usize,
    #[serde(default)]
    pub(crate) document: Document,
}

/// An editor's side of a live document: the daemon's text and attribution as far as it has
/// confirmed them, the one op in flight, and the typing not sent yet. The editor's text is
/// always the confirmed text with the op in flight and then the typing applied.
#[derive(Clone, Debug)]
pub(crate) struct Client {
    pub(crate) doc: String,
    pub(crate) id: String,
    pub(crate) rev: usize,
    pub(crate) confirmed: Document,
    flight: Option<Op>,
    typing: Vec<Splice>,
    sent: u64,
}

impl Client {
    pub(crate) fn opened(snapshot: Snapshot) -> Client {
        Client {
            doc: snapshot.doc,
            id: snapshot.client,
            rev: snapshot.rev,
            confirmed: snapshot.document,
            flight: None,
            typing: Vec::new(),
            sent: 0,
        }
    }

    /// Takes the user's splices, made after everything before them.
    pub(crate) fn typed(&mut self, splices: Vec<Splice>) {
        self.typing.extend(splices);
    }

    /// The op to send now: the typing, once no op is in flight, made against `rev`.
    pub(crate) fn next_op(&mut self) -> Option<Op> {
        if self.flight.is_some() || self.typing.is_empty() {
            return None;
        }
        self.sent += 1;
        let op = Op {
            id: format!("{}-{}", self.id, self.sent),
            base: self.rev,
            client: self.id.clone(),
            splices: std::mem::take(&mut self.typing),
        };
        self.flight = Some(op.clone());
        Some(op)
    }

    /// The editor's text: the confirmed text with the op in flight and then the typing applied.
    pub(crate) fn text(&self) -> String {
        let confirmed = &self.confirmed.fragment.text;
        let mine: Vec<Splice> = self
            .flight
            .iter()
            .flat_map(|f| f.splices.iter())
            .chain(&self.typing)
            .cloned()
            .collect();
        applied(confirmed, &mine).unwrap_or_else(|| confirmed.clone())
    }

    /// Whether the daemon holds all the user typed.
    pub(crate) fn settled(&self) -> bool {
        self.flight.is_none() && self.typing.is_empty()
    }

    /// Applies the next entry to the confirmed copy and answers the splices that bring the
    /// editor's text along, or why the copy no longer follows the daemon's, which a reopen
    /// mends. An entry already applied changes nothing.
    pub(crate) fn receive(&mut self, entry: &Entry) -> Result<Vec<Splice>, String> {
        if entry.rev <= self.rev {
            return Ok(Vec::new());
        }
        if entry.rev != self.rev + 1 {
            return Err(format!("entry {} came after rev {}", entry.rev, self.rev));
        }
        let ours = entry.kind == EntryKind::Splices
            && entry.op.as_ref().is_some_and(|op| {
                op.client == self.id && self.flight.as_ref().is_some_and(|f| f.id == op.id)
            });
        let op = entry.op.as_ref();
        let needs_op = || op.ok_or_else(|| format!("entry {} carries no op", entry.rev));
        match entry.kind {
            EntryKind::Splices => {
                let by = entry.edit.clone().unwrap_or_else(Edit::user);
                self.confirmed.apply(needs_op()?, &by)?;
            }
            EntryKind::Revert => {
                self.confirmed.revert(&entry.edit_id)?;
            }
            EntryKind::Review => self.confirmed.review(&entry.edit_id)?,
            EntryKind::Author => {
                if let Some(edit) = &entry.edit
                    && let Some(known) = self.confirmed.edits.get_mut(&edit.id)
                {
                    known.author = edit.author.clone();
                }
            }
            EntryKind::Suggest => {
                let suggestion = entry
                    .suggestion
                    .clone()
                    .ok_or_else(|| format!("entry {} carries no suggestion", entry.rev))?;
                self.confirmed.suggest(suggestion)?;
            }
            EntryKind::Dismiss => self.confirmed.dismiss(&entry.suggestion_id),
        }
        self.rev = entry.rev;
        if ours {
            self.flight = None;
            return Ok(Vec::new());
        }
        let Some(op) = op.filter(|_| matches!(entry.kind, EntryKind::Splices | EntryKind::Revert))
        else {
            return Ok(Vec::new());
        };
        let first = self.id < op.client;
        let mut theirs = op.splices.clone();
        if let Some(flight) = &mut self.flight {
            let (mine, rest) = transform_both(&flight.splices, &theirs, first);
            flight.splices = mine;
            theirs = rest;
        }
        let (typing, theirs) = transform_both(&self.typing, &theirs, first);
        self.typing = typing;
        Ok(theirs)
    }

    /// Takes `snapshot`, the document opened again after a reconnect or a refusal, and answers
    /// the splices that bring the editor's text to it while keeping what the user typed: the op
    /// in flight is sent again unless the snapshot already holds it alone, and when another
    /// writer changed the document meanwhile the user's changes move over that difference.
    pub(crate) fn reopened(&mut self, snapshot: Snapshot) -> Vec<Splice> {
        let confirmed = std::mem::take(&mut self.confirmed.fragment.text);
        let flight = self.flight.take().map(|f| f.splices).unwrap_or_default();
        let mine: Vec<Splice> = flight.iter().chain(&self.typing).cloned().collect();
        let now = &snapshot.document.fragment.text;
        let (typing, theirs) = if *now == confirmed {
            (mine, Vec::new())
        } else if applied(&confirmed, &flight).as_ref() == Some(now) {
            (std::mem::take(&mut self.typing), Vec::new())
        } else {
            transform_both(&mine, &diff_lines(&confirmed, now), true)
        };
        let sent = self.sent;
        *self = Client::opened(snapshot);
        self.sent = sent;
        self.typing = typing;
        theirs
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
        suggest: Option<Suggestion>,
        #[serde(default)]
        dismiss: String,
        #[serde(default)]
        fails: bool,
        #[serde(default)]
        splices: Vec<Splice>,
        after: Document,
    }

    /// Applying the line diff of any two texts to the first gives the second, and lines the two
    /// share around a change stay where they are.
    #[test]
    fn the_line_diff_turns_one_text_into_the_other_and_keeps_the_lines_they_share() {
        for (a, b, want) in [
            ("", "", vec![]),
            ("a\nb\n", "a\nb\n", vec![]),
            ("a\nb\nc\n", "a\nX\nc\n", vec![(2, 2, "X\n")]),
            ("a\nc\n", "a\nb\nc\n", vec![(2, 0, "b\n")]),
            (
                "one\ntwo\nthree",
                "zero\none\nthree",
                vec![(0, 0, "zero\n"), (9, 4, "")],
            ),
        ] {
            let got = diff_lines(a, b);
            let got: Vec<(usize, usize, &str)> =
                got.iter().map(|s| (s.at, s.del, s.ins.as_str())).collect();
            assert_eq!(got, want, "{a:?} -> {b:?}");
        }
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let words = ["alpha\n", "beta\n", "gamma\n", "é\n", "\n", "delta"];
        for _ in 0..2000 {
            let mut text = |len: u64| -> String {
                (0..next(len))
                    .map(|_| words[next(words.len() as u64) as usize])
                    .collect()
            };
            let (a, b) = (text(12), text(12));
            assert_eq!(
                applied(&a, &diff_lines(&a, &b)).as_deref(),
                Some(b.as_str()),
                "{a:?} -> {b:?}"
            );
        }
    }

    #[test]
    fn transform_and_apply_reach_the_daemons_result_for_every_vector_in_the_shared_corpus() {
        let vectors: Vectors = serde_json::from_str(VECTORS).expect("the corpus parses");
        for (i, tc) in vectors.transforms.iter().enumerate() {
            let (a, b) = transform_both(&tc.a.splices, &tc.b.splices, tc.a.client < tc.b.client);
            assert_eq!(a, tc.a_after_b.splices, "transform {i}: a after b");
            assert_eq!(b, tc.b_after_a.splices, "transform {i}: b after a");
        }
        for (i, sc) in vectors.documents.iter().enumerate() {
            let mut doc = Document::new(&sc.start);
            for (j, step) in sc.steps.iter().enumerate() {
                let result = if !step.revert.is_empty() {
                    doc.revert(&step.revert)
                } else if !step.review.is_empty() {
                    doc.review(&step.review).map(|()| Vec::new())
                } else if let Some(s) = &step.suggest {
                    doc.suggest(s.clone()).map(|()| Vec::new())
                } else if !step.dismiss.is_empty() {
                    doc.dismiss(&step.dismiss);
                    Ok(Vec::new())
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
