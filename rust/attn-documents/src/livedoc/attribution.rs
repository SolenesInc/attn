use std::collections::{BTreeMap, HashSet};

use attn_markdown::nested::{Nested, deep};
use serde::{Deserialize, Serialize};

use super::{Collab, Op, Splice, Suggestion, Thread, Time, fits, is_false};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AuthorKind {
    User,
    Refine,
    Agent,
    #[default]
    Unknown,
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Author {
    pub kind: AuthorKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub session_id: String,
    /// The crew member that takes part, in whichever session it runs.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub member: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub harness: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model_call: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Edit {
    pub id: String,
    pub author: Author,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub activity: String,
    #[serde(default)]
    pub at: Time,
    #[serde(default, skip_serializing_if = "is_false")]
    pub reviewed: bool,
}

impl Edit {
    pub fn by_user() -> Edit {
        Edit {
            author: Author {
                kind: AuthorKind::User,
                ..Author::default()
            },
            ..Edit::default()
        }
    }

    fn is_by_user(&self) -> bool {
        self.author.kind == AuthorKind::User
    }

    fn one_principal_with(&self, other: &Edit) -> bool {
        let (a, b) = (&self.author, &other.author);
        let both_agents = a.kind == AuthorKind::Agent && b.kind == AuthorKind::Agent;
        self.id == other.id
            || both_agents && !a.session_id.is_empty() && a.session_id == b.session_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub edit: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tombstone {
    pub at: usize,
    pub edit: String,
    pub removed: Fragment,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fragment {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<Span>,
    #[serde(default, skip_serializing_if = "is_empty")]
    pub tombstones: Nested<Vec<Tombstone>>,
}

fn is_empty(tombstones: &Nested<Vec<Tombstone>>) -> bool {
    tombstones.is_empty()
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "Stored")]
pub struct Document {
    #[serde(flatten)]
    pub fragment: Fragment,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub edits: BTreeMap<String, Edit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<Suggestion>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<Thread>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collab: Option<Collab>,
}

#[derive(Deserialize)]
struct Stored {
    #[serde(default)]
    text: String,
    #[serde(default)]
    spans: Vec<Span>,
    #[serde(default)]
    tombstones: Nested<Vec<Tombstone>>,
    #[serde(default)]
    edits: BTreeMap<String, Edit>,
    #[serde(default)]
    suggestions: Vec<Suggestion>,
    #[serde(default)]
    threads: Vec<Thread>,
    collab: Option<Collab>,
}

impl From<Stored> for Document {
    fn from(stored: Stored) -> Self {
        Document {
            fragment: Fragment {
                text: stored.text,
                spans: stored.spans,
                tombstones: stored.tombstones,
            },
            edits: stored.edits,
            suggestions: stored.suggestions,
            threads: stored.threads,
            collab: stored.collab,
        }
    }
}

impl Document {
    pub fn new(text: &str) -> Document {
        Document {
            fragment: Fragment::of(text),
            ..Document::default()
        }
    }

    /// Reads a stored document. Each edit that removes text around an older removal nests the document three levels of
    /// JSON deeper, so serde's own limit of 128 is off here. A mark or a suggestion that would cut a character is left out,
    /// and a thread there looks for its quote: Go keeps text that is not UTF-8 while it runs, and stores a longer one in
    /// its place without moving what points into it.
    pub fn read(text: &str) -> serde_json::Result<Document> {
        let mut reader = serde_json::Deserializer::from_str(text);
        reader.disable_recursion_limit();
        let mut document = Document::deserialize(&mut reader)?;
        reader.end()?;
        document.fragment.drop_marks_inside_characters();
        let text = &document.fragment.text;
        document
            .suggestions
            .retain(|suggestion| fits(text, suggestion.start, suggestion.end));
        for thread in &mut document.threads {
            if !thread.orphan && !fits(text, thread.start, thread.end) {
                thread.fit_anchor(text);
            }
        }
        Ok(document)
    }

    pub fn apply(&mut self, op: &Op, by: &Edit) -> Result<(), String> {
        if !by.is_by_user() {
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
            edit.is_some_and(|edit| !edit.reviewed && edit.one_principal_with(by))
        };
        let mut fragment = self.fragment.clone();
        let mut removes = false;
        for (i, splice) in op.splices.iter().enumerate() {
            let end = fragment
                .fits(splice)
                .map_err(|err| format!("splice {i}: {err}"))?;
            if splice.del > 0 {
                fragment = fragment.deleted(splice.at, end, by, &own);
                removes = true;
            }
            if !splice.ins.is_empty() {
                fragment = fragment.inserted(splice.at, &splice.ins, by);
            }
        }
        self.fragment = fragment;
        if !by.is_by_user() {
            self.edits.insert(by.id.clone(), by.clone());
            self.suggestions
                .retain(|suggestion| suggestion.edit != by.id);
        }
        if removes || !by.is_by_user() {
            self.drop_unreferenced_edits();
        }
        self.move_anchors(&op.splices);
        Ok(())
    }

    fn move_anchors(&mut self, splices: &[Splice]) {
        for suggestion in &mut self.suggestions {
            suggestion.go_through(splices);
        }
        if splices.is_empty() {
            return;
        }
        for thread in &mut self.threads {
            thread.go_through(&self.fragment.text, splices);
        }
    }

    pub fn revert(&mut self, id: &str) -> Result<Vec<Splice>, String> {
        let edit = self.edits.get(id).ok_or_else(|| format!("no edit {id}"))?;
        if edit.reviewed {
            return Err(format!("edit {id} is reviewed"));
        }
        let (fragment, splices) = std::mem::take(&mut self.fragment).reverted(id);
        self.fragment = fragment;
        self.drop_unreferenced_edits();
        self.move_anchors(&splices);
        Ok(splices)
    }

    pub fn review(&mut self, id: &str) -> Result<(), String> {
        let edit = self
            .edits
            .get_mut(id)
            .ok_or_else(|| format!("no edit {id}"))?;
        edit.reviewed = true;
        self.fragment = std::mem::take(&mut self.fragment).without_marks_of(id);
        self.drop_unreferenced_edits();
        Ok(())
    }

    fn drop_unreferenced_edits(&mut self) {
        let mut used = HashSet::new();
        self.fragment.references(&mut used);
        self.edits.retain(|id, _| used.contains(id.as_str()));
    }
}

impl Fragment {
    fn of(text: &str) -> Fragment {
        Fragment {
            text: text.to_owned(),
            ..Fragment::default()
        }
    }

    pub fn holds_user_text(&self, start: usize, end: usize) -> bool {
        let mut covered = start;
        for span in &self.spans {
            if span.end <= covered {
                continue;
            }
            if span.start > covered || covered >= end {
                break;
            }
            covered = span.end;
        }
        covered < end
    }

    fn references<'a>(&'a self, used: &mut HashSet<&'a str>) {
        deep(|| {
            used.extend(self.spans.iter().map(|span| span.edit.as_str()));
            for tombstone in &self.tombstones {
                used.insert(&tombstone.edit);
                tombstone.removed.references(used);
            }
        });
    }

    /// Answers with the end of what the splice removes.
    fn fits(&self, splice: &Splice) -> Result<usize, String> {
        let (at, del, len) = (splice.at, splice.del, self.text.len());
        let end = at
            .checked_add(del)
            .filter(|&end| end <= len)
            .ok_or_else(|| format!("{del} bytes at {at} do not fit in {len} bytes of text"))?;
        if !self.text.is_char_boundary(at) || !self.text.is_char_boundary(end) {
            return Err(format!("{del} bytes at {at} split a character"));
        }
        Ok(end)
    }

    fn is_empty(&self) -> bool {
        self.text.is_empty() && self.tombstones.is_empty()
    }

    fn deleted(self, at: usize, end: usize, by: &Edit, own: &impl Fn(&str) -> bool) -> Fragment {
        let mut mark = Vec::new();
        if !by.is_by_user() && !by.reviewed {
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

    fn reverted(mut self, id: &str) -> (Fragment, Vec<Splice>) {
        deep(|| {
            let mut splices = Vec::new();
            let added = self.spans.iter().filter(|span| span.edit == id);
            for Span { start, end, .. } in added.cloned().collect::<Vec<_>>().into_iter().rev() {
                self = std::mem::take(&mut self).collapsed(start, end);
                splices.push(Splice {
                    at: start,
                    del: end - start,
                    ins: String::new(),
                });
            }
            while let Some(i) = self.tombstones.iter().rposition(|mark| mark.edit == id) {
                let mark = self.tombstones.remove(i);
                if !mark.removed.text.is_empty() {
                    splices.push(Splice {
                        at: mark.at,
                        del: 0,
                        ins: mark.removed.text.clone(),
                    });
                }
                self = std::mem::take(&mut self).with(mark.at, mark.removed, i);
            }
            self.tombstones = self.changing_marks(|removed| removed.reverted(id).0);
            (self, splices)
        })
    }

    fn changing_marks(&mut self, change: impl Fn(Fragment) -> Fragment) -> Nested<Vec<Tombstone>> {
        std::mem::take(&mut self.tombstones)
            .into_iter()
            .map(|mark| Tombstone {
                removed: change(mark.removed),
                ..mark
            })
            .filter(|mark| !mark.removed.is_empty())
            .collect()
    }

    fn collapsed(self, at: usize, end: usize) -> Fragment {
        let inside = self
            .tombstones
            .iter()
            .filter(|mark| mark.at > at && mark.at < end)
            .map(|mark| Tombstone { at, ..mark.clone() })
            .collect();
        self.without(at, end, inside)
    }

    fn without(self, at: usize, end: usize, in_place_of_inside: Vec<Tombstone>) -> Fragment {
        let n = end - at;
        let mut spans = Vec::with_capacity(self.spans.len());
        for span in self.spans {
            let (start, stop) = if span.end <= at {
                (span.start, span.end)
            } else if span.start >= end {
                (span.start - n, span.end - n)
            } else {
                (span.start.min(at), span.end.max(end) - n)
            };
            if stop > start || span.end <= at || span.start >= end {
                add_span(
                    &mut spans,
                    Span {
                        start,
                        end: stop,
                        edit: span.edit,
                    },
                );
            }
        }
        let (mut tombstones, mut after) = (Vec::new(), Vec::new());
        for mark in self.tombstones {
            if mark.at <= at {
                tombstones.push(mark);
            } else if mark.at >= end {
                after.push(Tombstone {
                    at: mark.at - n,
                    ..mark
                });
            }
        }
        tombstones.extend(in_place_of_inside);
        tombstones.extend(after);
        let mut text = self.text;
        text.replace_range(at..end, "");
        Fragment {
            text,
            spans,
            tombstones: tombstones.into(),
        }
    }

    fn cut(&self, at: usize, end: usize) -> Fragment {
        let spans = self.spans.iter().filter_map(|span| {
            let (start, stop) = (span.start.max(at), span.end.min(end));
            (stop > start).then(|| Span {
                start: start - at,
                end: stop - at,
                edit: span.edit.clone(),
            })
        });
        let tombstones = self
            .tombstones
            .iter()
            .filter(|mark| mark.at > at && mark.at < end)
            .map(|mark| Tombstone {
                at: mark.at - at,
                ..mark.clone()
            });
        Fragment {
            text: self.text[at..end].to_owned(),
            spans: spans.collect(),
            tombstones: tombstones.collect(),
        }
    }

    fn without_text_of(mut self, drop: &impl Fn(&str) -> bool) -> Fragment {
        for span in self.spans.clone().into_iter().rev() {
            if drop(&span.edit) {
                self = self.collapsed(span.start, span.end);
            }
        }
        self
    }

    fn inserted(self, at: usize, ins: &str, by: &Edit) -> Fragment {
        let mut added = Fragment::of(ins);
        if !by.is_by_user() {
            added.spans.push(Span {
                start: 0,
                end: ins.len(),
                edit: by.id.clone(),
            });
        }
        let before = self
            .tombstones
            .iter()
            .take_while(|mark| mark.at <= at)
            .count();
        self.with(at, added, before)
    }

    fn with(self, at: usize, added: Fragment, marks_before: usize) -> Fragment {
        let n = added.text.len();
        let (mut before, mut after) = (Vec::new(), Vec::new());
        for span in self.spans {
            if span.end <= at {
                before.push(span);
            } else if span.start >= at {
                after.push(Span {
                    start: span.start + n,
                    end: span.end + n,
                    ..span
                });
            } else {
                after.push(Span {
                    start: at + n,
                    end: span.end + n,
                    edit: span.edit.clone(),
                });
                before.push(Span { end: at, ..span });
            }
        }
        let added_spans = added.spans.into_iter().map(|span| Span {
            start: span.start + at,
            end: span.end + at,
            ..span
        });
        let mut spans = Vec::new();
        for span in before.into_iter().chain(added_spans).chain(after) {
            add_span(&mut spans, span);
        }
        let mut tombstones: Vec<Tombstone> = self.tombstones.into_iter().collect();
        let marks_after = tombstones.split_off(marks_before);
        let shifted = |marks: Vec<Tombstone>, by: usize| {
            marks.into_iter().map(move |mark| Tombstone {
                at: mark.at + by,
                ..mark
            })
        };
        tombstones.extend(shifted(added.tombstones.into_iter().collect(), at));
        tombstones.extend(shifted(marks_after, n));
        let mut text = self.text;
        text.insert_str(at, &added.text);
        Fragment {
            text,
            spans,
            tombstones: tombstones.into(),
        }
    }

    fn drop_marks_inside_characters(&mut self) {
        deep(|| {
            let text = &self.text;
            let fits = |at: usize| text.is_char_boundary(at);
            self.spans
                .retain(|span| span.start <= span.end && fits(span.start) && fits(span.end));
            self.tombstones.retain(|mark| fits(mark.at));
            for mark in &mut self.tombstones {
                mark.removed.drop_marks_inside_characters();
            }
        });
    }

    fn without_marks_of(mut self, id: &str) -> Fragment {
        deep(|| {
            self.tombstones.retain(|mark| mark.edit != id);
            self.tombstones = self.changing_marks(|removed| removed.without_marks_of(id));
            self
        })
    }
}

fn add_span(spans: &mut Vec<Span>, span: Span) {
    match spans.last_mut() {
        Some(last) if last.end == span.start && last.edit == span.edit => last.end = span.end,
        _ => spans.push(span),
    }
}
