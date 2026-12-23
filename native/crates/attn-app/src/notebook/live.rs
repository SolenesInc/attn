use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

use crate::sync_queue::{PendingMutations, RefusalOutcome};
pub(crate) use attn_livedoc::{Op, Splice, transform_both, word_changes};
use attn_livedoc::{delete, in_turn, insert, through_delete};

const MAX_LIVE_DOC_REFUSALS: u32 = 2;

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

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Snapshot {
    pub(crate) doc: String,
    pub(crate) client: String,
    pub(crate) rev: usize,
    #[serde(default)]
    pub(crate) document: Document,
    #[serde(default)]
    pub(crate) pending_op_applied: Option<bool>,
    #[serde(default)]
    pub(crate) since_entries: Vec<Entry>,
}

#[derive(Clone, Debug)]
pub(crate) struct Client {
    pub(crate) doc: String,
    pub(crate) id: String,
    pub(crate) confirmed: Document,
    queue: PendingMutations<Vec<Splice>>,
}

impl Client {
    pub(crate) fn opened(snapshot: Snapshot) -> Client {
        Client {
            doc: snapshot.doc,
            id: snapshot.client,
            confirmed: snapshot.document,
            queue: PendingMutations::new(snapshot.rev as i64, MAX_LIVE_DOC_REFUSALS),
        }
    }

    pub(crate) fn attached(base: &str, local: &str, snapshot: Snapshot) -> (Client, Vec<Splice>) {
        let mut queue = PendingMutations::new(0, MAX_LIVE_DOC_REFUSALS);
        let splices = in_turn(word_changes(base, local));
        if !splices.is_empty() {
            queue.enqueue(splices);
        }
        let mut client = Client {
            doc: String::new(),
            id: String::new(),
            confirmed: Document {
                fragment: Fragment {
                    text: base.to_owned(),
                    ..Fragment::default()
                },
                ..Document::default()
            },
            queue,
        };
        let theirs = client.reopened(snapshot);
        (client, theirs)
    }

    pub(crate) fn rev(&self) -> usize {
        self.queue.confirmed_rev().max(0) as usize
    }

    pub(crate) fn confirmed_rev(&self) -> i64 {
        self.queue.confirmed_rev()
    }

    pub(crate) fn pending_op_id(&self) -> Option<&str> {
        self.queue.in_flight_id()
    }

    pub(crate) fn typed(&mut self, splices: Vec<Splice>) {
        if !splices.is_empty() {
            self.queue.enqueue(splices);
        }
    }

    pub(crate) fn next_op(&mut self) -> Option<Op> {
        let flight = self
            .queue
            .begin_send_batch(|batches| batches.into_iter().flatten().collect())?;
        Some(Op {
            id: flight.id.clone(),
            base: flight.base_rev.max(0) as usize,
            client: self.id.clone(),
            splices: flight.op.clone(),
        })
    }

    pub(crate) fn on_disconnected(&mut self) {
        self.queue.on_disconnected();
    }

    pub(crate) fn on_refused(
        &mut self,
        op_id: Option<&str>,
        error: String,
    ) -> Option<RefusalOutcome> {
        self.queue.on_refused(op_id, error)
    }

    pub(crate) fn text(&self) -> String {
        let confirmed = &self.confirmed.fragment.text;
        let mine: Vec<Splice> = self.pending().cloned().collect();
        applied(confirmed, &mine).unwrap_or_else(|| confirmed.clone())
    }

    pub(crate) fn pending(&self) -> impl Iterator<Item = &Splice> + Clone {
        self.queue
            .in_flight()
            .into_iter()
            .flat_map(|f| f.op.iter())
            .chain(self.queue.queued().iter().flat_map(|v| v.iter()))
    }

    pub(crate) fn suggestions(&self) -> Vec<Suggestion> {
        self.confirmed
            .suggestions
            .iter()
            .map(|s| self.pending().fold(s.clone(), Suggestion::through))
            .collect()
    }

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

    pub(crate) fn settled(&self) -> bool {
        !self.queue.has_pending()
    }

    pub(crate) fn receive(&mut self, entry: &Entry) -> Result<Vec<Splice>, String> {
        let current_rev = self.rev();
        let ours = entry.kind == EntryKind::Splices
            && entry
                .op
                .as_ref()
                .is_some_and(|op| self.queue.in_flight_id() == Some(op.id.as_str()));
        if entry.rev <= current_rev {
            if ours && let Some(op) = entry.op.as_ref() {
                self.queue.ack(&op.id, entry.rev as i64);
            }
            return Ok(Vec::new());
        }
        if entry.rev != current_rev + 1 {
            return Err(format!(
                "entry {} came after rev {}",
                entry.rev, current_rev
            ));
        }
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
        if ours && let Some(op) = op {
            self.queue.ack(&op.id, entry.rev as i64);
            return Ok(Vec::new());
        }
        self.queue.advance_rev(entry.rev as i64);
        let Some(op) = op.filter(|_| matches!(entry.kind, EntryKind::Splices | EntryKind::Revert))
        else {
            return Ok(Vec::new());
        };
        let first = self.id < op.client;
        let mut theirs = op.splices.clone();
        self.queue.transform_pending(|splices| {
            let (mine, rest) = transform_both(splices, &theirs, first);
            *splices = mine;
            theirs = rest;
        });
        Ok(theirs)
    }

    pub(crate) fn reopened(&mut self, snapshot: Snapshot) -> Vec<Splice> {
        let start_rev = self.rev();
        let contiguous_entries = !self.id.is_empty()
            && !snapshot.since_entries.is_empty()
            && snapshot.rev > start_rev
            && snapshot.since_entries.len() == snapshot.rev - start_rev
            && snapshot
                .since_entries
                .iter()
                .enumerate()
                .all(|(i, e)| e.rev == start_rev + 1 + i);

        if contiguous_entries {
            let mut staged = self.clone();
            let mut theirs = Vec::new();
            let mut replayed_ok = true;
            for entry in &snapshot.since_entries {
                match staged.receive(entry) {
                    Ok(remote) => theirs.extend(remote),
                    Err(_) => {
                        replayed_ok = false;
                        break;
                    }
                }
            }
            if replayed_ok
                && staged.rev() == snapshot.rev
                && staged.confirmed.fragment.text == snapshot.document.fragment.text
            {
                self.confirmed = snapshot.document;
                self.queue = staged.queue;
                self.queue
                    .reconcile_snapshot(snapshot.rev as i64, snapshot.pending_op_applied);
                self.queue.prune_empty(Vec::is_empty);
                self.doc = snapshot.doc;
                self.id = snapshot.client;
                return theirs;
            }
        }

        self.doc = snapshot.doc;
        self.id = snapshot.client;
        let old_confirmed = std::mem::replace(&mut self.confirmed, snapshot.document);
        let landed_flight = self
            .queue
            .reconcile_snapshot(snapshot.rev as i64, snapshot.pending_op_applied);
        let base_text = match landed_flight {
            Some(splices) => applied(&old_confirmed.fragment.text, &splices)
                .unwrap_or(old_confirmed.fragment.text),
            None => old_confirmed.fragment.text,
        };
        let mut theirs = in_turn(word_changes(&base_text, &self.confirmed.fragment.text));
        if !theirs.is_empty() {
            self.queue.transform_pending(|splices| {
                let (mine, rest) = transform_both(splices, &theirs, true);
                *splices = mine;
                theirs = rest;
            });
            self.queue.prune_empty(Vec::is_empty);
        }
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
        documents: Vec<Scenario>,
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

    #[test]
    fn apply_reaches_the_daemons_result_for_every_document_in_the_shared_corpus() {
        let vectors: Vectors = serde_json::from_str(VECTORS).expect("the corpus parses");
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
