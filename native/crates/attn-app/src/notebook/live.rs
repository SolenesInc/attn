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
/// goes to where the text was, and text inserted right at it lands after it unless that text
/// replaces text that ended at it.
pub(crate) fn map_offset(mut at: usize, splices: &[Splice]) -> usize {
    let mut follows_removed = false;
    for s in splices {
        let ends_removed = s.del > 0 && at == s.at + s.del;
        at = through_delete(at, s);
        if at > s.at || at == s.at && (ends_removed || follows_removed) {
            at += s.ins.len();
        }
        follows_removed = ends_removed && s.ins.is_empty();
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

/// The splices that turn `a` into `b`, each at offsets in the text the splice before it left.
fn diff(a: &str, b: &str) -> Vec<Splice> {
    in_turn(changes(a, b))
}

/// `changes`, each at its offset in one text, as splices that apply one after another.
fn in_turn(changes: Vec<Splice>) -> Vec<Splice> {
    let mut shift = 0isize;
    changes
        .into_iter()
        .map(|mut s| {
            s.at = s.at.saturating_add_signed(shift);
            shift += s.ins.len() as isize - s.del as isize;
            s
        })
        .collect()
}

/// The stretches of `a` that `b` replaces, in order and apart, each at its offset in `a`: whole
/// lines first, then words inside the lines that differ, cut as the daemon's reconcile cuts an
/// outside write (internal/livedoc/diff.go).
pub(crate) fn changes(a: &str, b: &str) -> Vec<Splice> {
    let mut out = Vec::new();
    for lines in changed(a, b, &line_bounds(a), &line_bounds(b)) {
        let (old, new) = (&a[lines.a.clone()], &b[lines.b.clone()]);
        for words in changed(old, new, &word_bounds(old), &word_bounds(new)) {
            out.push(Splice {
                at: lines.a.start + words.a.start,
                del: words.a.len(),
                ins: new[words.b].to_owned(),
            });
        }
    }
    out
}

struct Hunk {
    a: std::ops::Range<usize>,
    b: std::ops::Range<usize>,
}

/// The byte ranges where `a` and `b` differ, in order, given each text cut into tokens: token i
/// of `a` is `a[ab[i]..ab[i + 1]]`. Unlike the daemon's reconcile, which joins two ranges close
/// together into one for attribution, each stays apart, so the user's edit between them survives.
fn changed(a: &str, b: &str, ab: &[usize], bb: &[usize]) -> Vec<Hunk> {
    let (a_changed, b_changed) = changed_tokens(&tokens(a, ab), &tokens(b, bb));
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    loop {
        let (i0, j0) = (i, j);
        while i < a_changed.len() && a_changed[i] {
            i += 1;
        }
        while j < b_changed.len() && b_changed[j] {
            j += 1;
        }
        if i > i0 || j > j0 {
            out.push(Hunk {
                a: ab[i0]..ab[i],
                b: bb[j0]..bb[j],
            });
        }
        if i >= a_changed.len() || j >= b_changed.len() {
            return out;
        }
        i += 1;
        j += 1;
    }
}

fn tokens<'a>(text: &'a str, bounds: &[usize]) -> Vec<&'a str> {
    bounds.windows(2).map(|w| &text[w[0]..w[1]]).collect()
}

fn line_bounds(text: &str) -> Vec<usize> {
    let mut bounds = vec![0];
    bounds.extend(text.match_indices('\n').map(|(i, _)| i + 1));
    if bounds.last() != Some(&text.len()) {
        bounds.push(text.len());
    }
    bounds
}

/// Cuts `text` into runs of letters and digits, runs of spaces, and single other characters.
fn word_bounds(text: &str) -> Vec<usize> {
    let class = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            1
        } else if c.is_whitespace() {
            2
        } else {
            0
        }
    };
    let mut bounds = vec![0];
    let mut prev = None;
    for (i, c) in text.char_indices() {
        let k = class(c);
        if i > 0 && (Some(k) != prev || k == 0) {
            bounds.push(i);
        }
        prev = Some(k);
    }
    if !text.is_empty() {
        bounds.push(text.len());
    }
    bounds
}

/// How many steps of the edit graph one diff of lines, or of words inside changed lines,
/// explores before it marks the rest of the passage replaced whole: the daemon's budget, where on
/// the largest Notebook file (651 KB, 1,478 lines) agent rewrites diff in 11-19 ms and 10M
/// steps gave the same splices (internal/livedoc/diff.go).
const DIFF_STEPS: usize = 1_000_000;

/// Which tokens of `a` and of `b` are not part of a longest common subsequence, by Myers' O(ND)
/// algorithm in linear space, step for step as the daemon's internal/textdiff.
fn changed_tokens(a: &[&str], b: &[&str]) -> (Vec<bool>, Vec<bool>) {
    let mut ids = std::collections::HashMap::new();
    let mut intern = |tokens: &[&str]| -> Vec<usize> {
        tokens
            .iter()
            .map(|t| {
                let next = ids.len();
                *ids.entry(t.to_string()).or_insert(next)
            })
            .collect()
    };
    let (a, b) = (intern(a), intern(b));
    let mut d = Differ {
        a_changed: vec![false; a.len()],
        b_changed: vec![false; b.len()],
        a,
        b,
        steps: 0,
    };
    d.compare(0, d.a.len(), 0, d.b.len());
    (d.a_changed, d.b_changed)
}

struct Differ {
    a: Vec<usize>,
    b: Vec<usize>,
    a_changed: Vec<bool>,
    b_changed: Vec<bool>,
    steps: usize,
}

impl Differ {
    fn compare(&mut self, mut a_lo: usize, mut a_hi: usize, mut b_lo: usize, mut b_hi: usize) {
        while a_lo < a_hi && b_lo < b_hi && self.a[a_lo] == self.b[b_lo] {
            a_lo += 1;
            b_lo += 1;
        }
        while a_lo < a_hi && b_lo < b_hi && self.a[a_hi - 1] == self.b[b_hi - 1] {
            a_hi -= 1;
            b_hi -= 1;
        }
        if a_lo == a_hi || b_lo == b_hi || self.steps > DIFF_STEPS {
            return self.replace(a_lo, a_hi, b_lo, b_hi);
        }
        match self.bisect(a_lo, a_hi, b_lo, b_hi) {
            Some((x, y)) if (x, y) != (a_lo, b_lo) && (x, y) != (a_hi, b_hi) => {
                self.compare(a_lo, x, b_lo, y);
                self.compare(x, a_hi, y, b_hi);
            }
            _ => self.replace(a_lo, a_hi, b_lo, b_hi),
        }
    }

    fn replace(&mut self, a_lo: usize, a_hi: usize, b_lo: usize, b_hi: usize) {
        self.a_changed[a_lo..a_hi].fill(true);
        self.b_changed[b_lo..b_hi].fill(true);
    }

    /// A point on an optimal edit path, found by running the search from both ends until the
    /// two meet.
    fn bisect(
        &mut self,
        a_lo: usize,
        a_hi: usize,
        b_lo: usize,
        b_hi: usize,
    ) -> Option<(usize, usize)> {
        let (n, m) = ((a_hi - a_lo) as isize, (b_hi - b_lo) as isize);
        let most = (n + m + 1) / 2;
        let offset = most;
        let size = 2 * most + 2;
        let mut forward = vec![-1isize; size as usize];
        let mut backward = vec![-1isize; size as usize];
        forward[(offset + 1) as usize] = 0;
        backward[(offset + 1) as usize] = 0;
        let delta = n - m;
        let odd = delta % 2 != 0;
        let (a, b) = (&self.a, &self.b);
        let at_a = |i: isize| a[(a_lo as isize + i) as usize];
        let at_b = |j: isize| b[(b_lo as isize + j) as usize];
        let (mut f_start, mut f_end, mut b_start, mut b_end) = (0, 0, 0, 0);
        let mut step = 0;
        while step < most && self.steps <= DIFF_STEPS {
            let mut k = -step + f_start;
            while k <= step - f_end {
                let at = (offset + k) as usize;
                let mut x = if k == -step || (k != step && forward[at - 1] < forward[at + 1]) {
                    forward[at + 1]
                } else {
                    forward[at - 1] + 1
                };
                let mut y = x - k;
                let snake = x;
                while x < n && y < m && at_a(x) == at_b(y) {
                    x += 1;
                    y += 1;
                }
                self.steps += (x - snake + 1) as usize;
                forward[at] = x;
                if x > n {
                    f_end += 2;
                } else if y > m {
                    f_start += 2;
                } else if odd {
                    let other = offset + delta - k;
                    if (0..size).contains(&other)
                        && backward[other as usize] != -1
                        && x >= n - backward[other as usize]
                    {
                        return Some(((a_lo as isize + x) as usize, (b_lo as isize + y) as usize));
                    }
                }
                k += 2;
            }
            let mut k = -step + b_start;
            while k <= step - b_end {
                let at = (offset + k) as usize;
                let mut x = if k == -step || (k != step && backward[at - 1] < backward[at + 1]) {
                    backward[at + 1]
                } else {
                    backward[at - 1] + 1
                };
                let mut y = x - k;
                let snake = x;
                while x < n && y < m && at_a(n - x - 1) == at_b(m - y - 1) {
                    x += 1;
                    y += 1;
                }
                self.steps += (x - snake + 1) as usize;
                backward[at] = x;
                if x > n {
                    b_end += 2;
                } else if y > m {
                    b_start += 2;
                } else if !odd {
                    let other = offset + delta - k;
                    if (0..size).contains(&other) && forward[other as usize] != -1 {
                        let fx = forward[other as usize];
                        let fy = offset + fx - other;
                        if fx >= n - x {
                            return Some((
                                (a_lo as isize + fx) as usize,
                                (b_lo as isize + fy) as usize,
                            ));
                        }
                    }
                }
                k += 2;
            }
            step += 1;
        }
        None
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
    #[serde(default)]
    pub(crate) note: String,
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

/// Where `range` of a text stands after editing `at..at + del` to `ins` bytes.
pub(crate) fn range_through_edit(
    range: std::ops::Range<usize>,
    at: usize,
    del: usize,
    ins: usize,
) -> std::ops::Range<usize> {
    let shift_del = |offset: usize| {
        if offset <= at {
            offset
        } else {
            offset.saturating_sub(del).max(at)
        }
    };
    let (mut start, mut end) = (range.start, range.end);
    if del > 0 {
        start = shift_del(start);
        end = shift_del(end);
    }
    if ins > 0 {
        if start >= at {
            start += ins;
        }
        if end > at {
            end += ins;
        }
    }
    start..end.max(start)
}

/// Where `range` of a text stands after splice `s`: text put in at its start goes before it,
/// and text put in inside it or removed from it moves its end.
pub(crate) fn range_through(range: std::ops::Range<usize>, s: &Splice) -> std::ops::Range<usize> {
    range_through_edit(range, s.at, s.del, s.ins.len())
}

impl Suggestion {
    pub(crate) fn through(self, s: &Splice) -> Suggestion {
        self.through_edit(s.at, s.del, s.ins.len())
    }

    pub(crate) fn through_edit(mut self, at: usize, del: usize, ins: usize) -> Suggestion {
        let removes_inside = del > 0 && at < self.end && at + del > self.start;
        let puts_inside = ins > 0 && at > self.start && at < self.end;
        if removes_inside || puts_inside {
            self.go_stale();
        }
        let moved = range_through_edit(self.start..self.end, at, del, ins);
        (self.start, self.end) = (moved.start, moved.end);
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

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct ThreadMessage {
    pub(crate) id: String,
    pub(crate) author: Author,
    pub(crate) text: String,
    #[serde(default)]
    pub(crate) created_at: String,
    #[serde(default)]
    pub(crate) pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(crate) struct Thread {
    pub(crate) id: String,
    #[serde(default)]
    pub(crate) start: usize,
    #[serde(default)]
    pub(crate) end: usize,
    #[serde(default)]
    pub(crate) quote: String,
    #[serde(default)]
    pub(crate) kind: String,
    #[serde(default)]
    pub(crate) resolved: bool,
    #[serde(default)]
    pub(crate) orphan: bool,
    #[serde(default)]
    pub(crate) messages: Vec<ThreadMessage>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub(crate) struct Collab {
    #[serde(default)]
    pub(crate) active: bool,
    #[serde(default)]
    pub(crate) profile_id: String,
    #[serde(default)]
    pub(crate) collaborators: Vec<Author>,
    #[serde(default)]
    pub(crate) policy: String,
}

fn unique_index(text: &str, needle: &str) -> Option<usize> {
    let step = needle.chars().next()?.len_utf8();
    let first = text.find(needle)?;
    if text[first + step..].contains(needle) {
        return None;
    }
    Some(first)
}

impl Thread {
    fn through_lazy<'a>(
        &mut self,
        text_len: usize,
        splices: &[Splice],
        text: impl FnOnce() -> &'a str,
    ) {
        if self.quote.is_empty() {
            self.start = 0;
            self.end = 0;
            self.orphan = false;
            return;
        }
        if !self.orphan {
            let mut damaged = false;
            for sp in splices {
                if sp.del > 0 && sp.at < self.end && sp.at + sp.del > self.start {
                    damaged = true;
                }
                if !sp.ins.is_empty() && sp.at > self.start && sp.at < self.end {
                    damaged = true;
                }
                let moved = range_through(self.start..self.end, sp);
                (self.start, self.end) = (moved.start, moved.end);
            }
            if !damaged && self.start < self.end && self.end <= text_len {
                return;
            }
        }
        if self.resolved {
            self.orphan = true;
            return;
        }
        match unique_index(text(), &self.quote) {
            Some(at) => {
                self.start = at;
                self.end = at + self.quote.len();
                self.orphan = false;
            }
            None => self.orphan = true,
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
    #[serde(default)]
    pub(crate) threads: Vec<Thread>,
    #[serde(default)]
    pub(crate) collab: Option<Collab>,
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
        self.move_threads(&op.splices);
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

    fn move_threads(&mut self, splices: &[Splice]) {
        if self.threads.is_empty() || splices.is_empty() {
            return;
        }
        let text = self.fragment.text.as_str();
        for thread in &mut self.threads {
            thread.through_lazy(text.len(), splices, || text);
        }
    }

    pub(crate) fn open_thread(&mut self, mut thread: Thread) -> Result<(), String> {
        if thread.id.is_empty() || thread.messages.is_empty() {
            return Err("thread requires an id and opening message".to_owned());
        }
        if thread.kind != "question" {
            thread.kind = "comment".to_owned();
        }
        let text = &self.fragment.text;
        if thread.start > thread.end
            || thread.end > text.len()
            || !text.is_char_boundary(thread.start)
            || !text.is_char_boundary(thread.end)
        {
            return Err(format!(
                "thread {}: range {}..{} out of bounds",
                thread.id, thread.start, thread.end
            ));
        }
        match self.threads.iter_mut().find(|o| o.id == thread.id) {
            Some(known) => *known = thread,
            None => self.threads.push(thread),
        }
        Ok(())
    }

    pub(crate) fn reply_thread(
        &mut self,
        thread_id: &str,
        message: ThreadMessage,
        resolve: bool,
    ) -> Result<(), String> {
        let Some(thread) = self.threads.iter_mut().find(|t| t.id == thread_id) else {
            return Err(format!("no thread {thread_id}"));
        };
        if message.id.is_empty() {
            return Err("a reply needs an id".to_owned());
        }
        if !thread.messages.iter().any(|m| m.id == message.id) {
            thread.messages.push(message);
        }
        if resolve {
            thread.resolved = true;
        }
        Ok(())
    }

    pub(crate) fn resolve_thread(&mut self, thread_id: &str, resolved: bool) -> Result<(), String> {
        let Some(thread) = self.threads.iter_mut().find(|t| t.id == thread_id) else {
            return Err(format!("no thread {thread_id}"));
        };
        thread.resolved = resolved;
        Ok(())
    }

    pub(crate) fn publish_thread_drafts(&mut self, thread_ids: &[String], message_ids: &[String]) {
        for thread in &mut self.threads {
            if !thread_ids.is_empty() && !thread_ids.iter().any(|id| id == &thread.id) {
                continue;
            }
            for msg in &mut thread.messages {
                if !msg.pending {
                    continue;
                }
                if !message_ids.is_empty() && !message_ids.iter().any(|id| id == &msg.id) {
                    continue;
                }
                msg.pending = false;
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
        self.move_threads(&splices);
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
    #[serde(default)]
    pub(crate) thread: Option<Thread>,
    #[serde(default)]
    pub(crate) thread_id: String,
    #[serde(default)]
    pub(crate) thread_ids: Vec<String>,
    #[serde(default)]
    pub(crate) message_ids: Vec<String>,
    #[serde(default)]
    pub(crate) message: Option<ThreadMessage>,
    #[serde(default)]
    pub(crate) resolved: bool,
    #[serde(default)]
    pub(crate) collab: Option<Collab>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EntryKind {
    Splices,
    Revert,
    Review,
    Author,
    Suggest,
    Dismiss,
    ThreadOpen,
    ThreadReply,
    ThreadResolve,
    ThreadsPublish,
    Collab,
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

    /// Attaches an already-open Solo buffer (`local`, edited from `base`) to `snapshot`, preserving
    /// any concurrent typing as pending ops and returning the remote splices to bring the editor in
    /// sync without discarding undo history.
    pub(crate) fn attached(base: &str, local: &str, snapshot: Snapshot) -> (Client, Vec<Splice>) {
        let mut client = Client {
            doc: String::new(),
            id: String::new(),
            rev: 0,
            confirmed: Document {
                fragment: Fragment {
                    text: base.to_owned(),
                    ..Fragment::default()
                },
                ..Document::default()
            },
            flight: None,
            typing: diff(base, local),
            sent: 0,
        };
        let theirs = client.reopened(snapshot);
        (client, theirs)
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
        let mine: Vec<Splice> = self.pending().cloned().collect();
        applied(confirmed, &mine).unwrap_or_else(|| confirmed.clone())
    }

    /// The user's changes the daemon has not confirmed, in order: the op in flight, then the
    /// typing not sent yet.
    pub(crate) fn pending(&self) -> impl Iterator<Item = &Splice> + Clone {
        self.flight
            .iter()
            .flat_map(|op| op.splices.iter())
            .chain(self.typing.iter())
    }

    /// The document's suggestions where they stand in the editor's text: carried over the
    /// user's changes the daemon has not confirmed.
    pub(crate) fn suggestions(&self) -> Vec<Suggestion> {
        self.confirmed
            .suggestions
            .iter()
            .map(|s| self.pending().fold(s.clone(), Suggestion::through))
            .collect()
    }

    /// The document's threads anchored in the editor's text across unconfirmed local edits.
    pub(crate) fn threads(&self) -> Vec<Thread> {
        if self.confirmed.threads.is_empty() {
            return Vec::new();
        }
        let pending: Vec<Splice> = self.pending().cloned().collect();
        if pending.is_empty() {
            return self.confirmed.threads.clone();
        }
        let mut text_len = self.confirmed.fragment.text.len() as isize;
        for sp in &pending {
            text_len += sp.ins.len() as isize - sp.del as isize;
        }
        let text_len = text_len.max(0) as usize;
        let lazy_text = std::cell::OnceCell::new();
        self.confirmed
            .threads
            .iter()
            .cloned()
            .map(|mut t| {
                t.through_lazy(text_len, &pending, || {
                    lazy_text.get_or_init(|| self.text()).as_str()
                });
                t
            })
            .collect()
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
            EntryKind::ThreadOpen => {
                let thread = entry
                    .thread
                    .clone()
                    .ok_or_else(|| format!("entry {} carries no thread", entry.rev))?;
                self.confirmed.open_thread(thread)?;
            }
            EntryKind::ThreadReply => {
                let message = entry
                    .message
                    .clone()
                    .ok_or_else(|| format!("entry {} carries no message", entry.rev))?;
                self.confirmed
                    .reply_thread(&entry.thread_id, message, entry.resolved)?;
            }
            EntryKind::ThreadResolve => {
                self.confirmed
                    .resolve_thread(&entry.thread_id, entry.resolved)?;
            }
            EntryKind::ThreadsPublish => {
                self.confirmed
                    .publish_thread_drafts(&entry.thread_ids, &entry.message_ids);
            }
            EntryKind::Collab => {
                self.confirmed.collab = entry.collab.clone();
            }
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
    /// the splices that bring the editor's text to it while keeping what the user typed (D23).
    /// The op in flight landed when the snapshot's changes from the confirmed text hold the op's
    /// changes exactly: then only the typing after it moves over the rest. Otherwise the op and
    /// the typing move over all of them and the op goes again.
    pub(crate) fn reopened(&mut self, snapshot: Snapshot) -> Vec<Splice> {
        let confirmed = std::mem::take(&mut self.confirmed.fragment.text);
        let flight = self.flight.take().map(|f| f.splices).unwrap_or_default();
        let now = &snapshot.document.fragment.text;
        let since = changes(&confirmed, now);
        let landed = applied(&confirmed, &flight).filter(|landed| {
            !flight.is_empty() && holds(&confirmed, &since, &changes(&confirmed, landed))
        });
        let (typing, theirs) = match landed {
            Some(landed) => transform_both(&self.typing, &diff(&landed, now), true),
            None => {
                let mine: Vec<Splice> = flight.iter().chain(&self.typing).cloned().collect();
                transform_both(&mine, &in_turn(since), true)
            }
        };
        let sent = self.sent;
        *self = Client::opened(snapshot);
        self.sent = sent;
        self.typing = typing;
        theirs
    }
}

/// Whether each of `some` changes `text` as one of `all` does, wherever the two diffs placed
/// it: inserting " new" after a space and "new " before it are the same change.
fn holds(text: &str, all: &[Splice], some: &[Splice]) -> bool {
    some.iter()
        .all(|s| all.iter().any(|a| same_change(text, s, a)))
}

fn same_change(text: &str, a: &Splice, b: &Splice) -> bool {
    let (start, end) = (a.at.min(b.at), (a.at + a.del).max(b.at + b.del));
    let made = |s: &Splice| [&text[start..s.at], &s.ins, &text[s.at + s.del..end]].concat();
    a.ins.len() as isize - a.del as isize == b.ins.len() as isize - b.del as isize
        && made(a) == made(b)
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

    /// Applying the diff of any two texts to the first gives the second, and edits to different
    /// words of one line come out apart, as the daemon's reconcile cuts them.
    #[test]
    fn the_diff_turns_one_text_into_the_other_word_by_word_inside_changed_lines() {
        for (a, b, want) in [
            ("", "", vec![]),
            ("a\nb\n", "a\nb\n", vec![]),
            ("a\nc\n", "a\nb\nc\n", vec![(2, 0, "b\n")]),
            ("red blue green", "red blue GREEN", vec![(9, 5, "GREEN")]),
            ("red blue green", "red green", vec![(4, 5, "")]),
            (
                "one two three four five",
                "ONE two three four FIVE",
                vec![(0, 3, "ONE"), (19, 4, "FIVE")],
            ),
            (
                "alpha b gamma",
                "ALPHA b GAMMA",
                vec![(0, 5, "ALPHA"), (8, 5, "GAMMA")],
            ),
            (
                "Title\nMiddle\nEnd\n",
                "Mine.\nTitle\nMiddle\nEnd\nTheirs.\n",
                vec![(0, 0, "Mine.\n"), (23, 0, "Theirs.\n")],
            ),
        ] {
            let got = diff(a, b);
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
        let words = ["alpha", " ", "beta", "\n", "é", ".", "  ", "gamma\n"];
        for _ in 0..4000 {
            let mut text = |len: u64| -> String {
                (0..next(len))
                    .map(|_| words[next(words.len() as u64) as usize])
                    .collect()
            };
            let (a, b) = (text(24), text(24));
            assert_eq!(
                applied(&a, &diff(&a, &b)).as_deref(),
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

    #[test]
    fn threads_reanchor_multibyte_utf8_and_publish_filters_messages() {
        let quote = "—café";
        let initial = format!("Lead {quote} tail.");
        let mut doc = Document::new(&initial);
        let msg = |id: &str, pending: bool| ThreadMessage {
            id: id.to_owned(),
            author: Edit::user().author,
            text: id.to_owned(),
            created_at: String::new(),
            pending,
        };
        doc.open_thread(Thread {
            id: "t1".to_owned(),
            start: 5,
            end: 5 + quote.len(),
            quote: quote.to_owned(),
            kind: "comment".to_owned(),
            resolved: false,
            orphan: false,
            messages: vec![msg("m1", true)],
        })
        .expect("open thread");
        doc.reply_thread("t1", msg("m2", true), false)
            .expect("reply");
        assert!(doc.reply_thread("t1", msg("", true), false).is_err());

        doc.apply(
            &Op {
                id: "op1".to_owned(),
                base: 0,
                client: "c1".to_owned(),
                splices: vec![Splice {
                    at: 5,
                    del: quote.len(),
                    ins: format!("moved {quote}"),
                }],
            },
            &Edit::user(),
        )
        .expect("apply multibyte reanchor");
        let th = &doc.threads[0];
        assert!(!th.orphan);
        assert_eq!(&doc.fragment.text[th.start..th.end], quote);

        doc.publish_thread_drafts(&["t1".to_owned()], &["m2".to_owned()]);
        assert!(doc.threads[0].messages[0].pending);
        assert!(!doc.threads[0].messages[1].pending);

        assert_eq!(unique_index("—café and —café", "—café"), None);
    }
}
