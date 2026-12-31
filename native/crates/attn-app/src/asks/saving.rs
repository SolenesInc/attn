use std::collections::{BTreeMap, BTreeSet};

use attn_client::Facts;
use attn_protocol::{AskAnswer, AskDraft, AttachmentOwner, DraftKind};
use attn_ui::system::LongText;
use rune::{TextEdit, Tx};
use serde_json::Value;

use super::attach::{self, Attached};
use super::{Answer, Draft, Stop};
use crate::State;
use crate::draft_keeping::{Keeping, Kept, adopt_text, follow, joined, save_due};
use crate::draft_local::{LocalCopy, Place};
use crate::uploads::{Attaching, File, carry_on, copy_with_files, follow_files, pasted};

fn restored_files(stored: &AskDraft) -> Vec<Attached> {
    let on_note = stored
        .attachments
        .iter()
        .flatten()
        .map(|id| (id, Stop::Note));
    let on_questions = stored.answers.iter().flat_map(|a| {
        a.attachments
            .iter()
            .flatten()
            .map(|id| (id, Stop::Question(a.key.clone())))
    });
    on_note
        .chain(on_questions)
        .map(|(id, stop)| Attached {
            stop,
            file: File::named_by_draft(id),
        })
        .collect()
}

fn restored_answers(answers: &[AskAnswer]) -> BTreeMap<String, Answer> {
    answers
        .iter()
        .map(|a| {
            let answer = Answer {
                picked: a.picked.clone(),
                other: LongText::new(a.other.clone().unwrap_or_default()),
                text: LongText::new(a.text.clone().unwrap_or_default()),
                condition: a.condition.clone().map(LongText::new),
                from_page: super::proposals::FromPage::default(),
            };
            (a.key.clone(), answer)
        })
        .collect()
}

/// Makes room for the draft of each open ask, and lets go of the drafts whose ask took its answer
/// or closed. What another profile's asks still have to save stays.
pub(crate) fn follow_drafts(state: &mut State) {
    let (facts, shared) = (state.facts.clone(), state.shared.clone());
    let drafts = &mut state.window.asks.drafts;
    for ask in facts.asks.iter().filter(|ask| ask.reply.is_none()) {
        let stored = facts.drafts.get(&Draft::KIND, &ask.id);
        if stored.is_some_and(|stored| stored.ask.is_some()) {
            drafts.entry(ask.id.clone()).or_default();
        }
    }
    drafts.retain(|id, draft| {
        if (facts.asks.iter()).any(|ask| ask.id == *id && ask.reply.is_none()) {
            return true;
        }
        let profile = &draft.keeping.profile;
        if !profile.is_empty() && *profile != facts.drafts.profile {
            return draft.holds_unsaved();
        }
        (draft.keeping).owner_gone(shared.draft_copies(), &Draft::KIND, id);
        false
    });
}

/// Follows the draft of every ask. Answers whether one changed.
pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let (facts, shared) = (state.facts.clone(), state.shared.clone());
    let Some(root) = shared.draft_copies() else {
        return false;
    };
    let mut changed = false;
    let (mut due, mut moved) = (Vec::new(), Vec::new());
    for (id, draft) in &mut state.window.asks.drafts {
        let Some(followed) = follow(draft, id, (&facts, root), None, now) else {
            continue;
        };
        changed |= followed.changed;
        due.push((id.clone(), followed.due));
        if followed.reached {
            let held = facts.drafts.get(&Draft::KIND, id);
            let files = held.and_then(|stored| stored.files.as_deref());
            moved.push((id.clone(), follow_files(draft, files.unwrap_or_default())));
        }
    }
    changed |= moved.iter().any(|(_, files)| files.arrived);
    save_due::<Draft>(state, due, tx);
    for (ask, files) in moved {
        carry_on::<Draft>(state, &ask, files, tx);
    }
    changed
}

impl Kept for Draft {
    const KIND: DraftKind = DraftKind::Ask;

    type Keeper = State;

    fn find<'a>(state: &'a mut State, ask: &str) -> Option<&'a mut Draft> {
        state.window.asks.drafts.get_mut(ask)
    }

    fn profile<'a>(facts: &'a Facts, ask: &str) -> Option<&'a str> {
        let open = (facts.asks.iter()).any(|a| a.id == ask && a.reply.is_none());
        (open && !facts.drafts.profile.is_empty()).then_some(&facts.drafts.profile)
    }

    fn restore(state: &mut State, ask: &str, place: &Place, copy: LocalCopy) {
        let draft = (state.window.asks.drafts)
            .entry(ask.to_owned())
            .or_default();
        draft.adopt(&copy.draft);
        for at in &mut draft.files {
            let picture = |png| attach::drawn(&state.pictures, png);
            at.file.resume(place, &copy, picture);
        }
        draft.keeping = Keeping::unconfirmed(&state.facts.drafts.profile, copy);
    }

    fn keeping(&self) -> &Keeping {
        &self.keeping
    }

    fn keeping_mut(&mut self) -> &mut Keeping {
        &mut self.keeping
    }

    /// The answers and the note, with every file: one still uploading is named too, so no window
    /// sends the answer without it.
    fn form(&self) -> Value {
        let kept = AskDraft {
            answers: self.kept_answers(),
            note: written(&self.note),
            attachments: self.file_ids(&Stop::Note),
        };
        if kept.answers.is_empty() && kept.note.is_none() && kept.attachments.is_none() {
            return Value::Null;
        }
        serde_json::to_value(kept).unwrap_or(Value::Null)
    }

    fn copy(&self, form: &Value) -> LocalCopy {
        copy_with_files(self, LocalCopy::of(form))
    }

    fn in_transit(&self) -> bool {
        self.files().any(File::only_here)
    }

    fn pasted(&self) -> Vec<(&str, &[u8])> {
        pasted(self)
    }

    fn adopt(&mut self, form: &Value) {
        let stored: AskDraft = serde_json::from_value(form.clone()).unwrap_or_default();
        let mut answers = restored_answers(&stored.answers);
        for key in self.answers.keys() {
            answers.entry(key.clone()).or_default();
        }
        for (key, next) in answers {
            let answer = self.answers.entry(key).or_default();
            answer.picked = next.picked;
            answer.from_page = next.from_page;
            adopt_text(&mut answer.other, &next.other.text);
            adopt_text(&mut answer.text, &next.text.text);
            match (&mut answer.condition, next.condition) {
                (Some(condition), next) => {
                    adopt_text(condition, next.as_ref().map_or("", |next| &next.text));
                }
                (condition, next) => *condition = next,
            }
        }
        adopt_text(&mut self.note, stored.note.as_deref().unwrap_or_default());
        let mut before = std::mem::take(&mut self.files);
        self.files = restored_files(&stored)
            .into_iter()
            .map(|next| {
                let same = |held: &Attached| held.file.id == next.file.id;
                let Some(at) = before.iter().position(same) else {
                    return next;
                };
                Attached {
                    stop: next.stop,
                    file: before.swap_remove(at).file,
                }
            })
            .collect();
    }

    fn join(&mut self, form: &Value) {
        let mut theirs = Draft::default();
        theirs.adopt(form);
        for (key, theirs) in theirs.answers {
            let answer = self.answers.entry(key).or_default();
            if answer.picked.is_empty() && answer.other.text.is_empty() {
                answer.picked = theirs.picked;
                answer.other = theirs.other;
            }
            if answer.condition.is_none() {
                answer.condition = theirs.condition;
            }
            let text = joined(&theirs.text.text, &answer.text.text);
            adopt_text(&mut answer.text, &text);
        }
        let note = joined(&theirs.note.text, &self.note.text);
        adopt_text(&mut self.note, &note);
        for theirs in theirs.files {
            if self.files().all(|ours| ours.id != theirs.file.id) {
                self.files.push(theirs);
            }
        }
    }
}

impl Attaching for Draft {
    fn files(&self) -> impl Iterator<Item = &File> {
        self.files.iter().map(|at| &at.file)
    }

    fn files_mut(&mut self) -> impl Iterator<Item = &mut File> {
        self.files.iter_mut().map(|at| &mut at.file)
    }

    fn owner(&self, ask: &str) -> AttachmentOwner {
        AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::Ask,
            id: ask.to_owned(),
        }
    }

    fn settled(state: &mut State, ask: &str, tx: &mut Tx) {
        super::uploaded(state, ask, tx);
    }

    fn say(state: &mut State, ask: &str, said: String) {
        state.window.asks.error = Some((ask.to_owned(), said));
    }
}

impl Draft {
    pub(super) fn refusal(&self) -> Option<&str> {
        self.keeping.sync.last_error()
    }

    fn kept_answers(&self) -> Vec<AskAnswer> {
        let attached = self.files.iter().filter_map(|at| match &at.stop {
            Stop::Question(key) => Some(key),
            Stop::Note => None,
        });
        let keys: BTreeSet<&String> = self.answers.keys().chain(attached).collect();
        keys.into_iter()
            .filter_map(|key| {
                let attachments = self.file_ids(&Stop::Question(key.clone()));
                let written = self.answers.get(key).and_then(|a| a.kept(key));
                match (written, attachments) {
                    (Some(answer), attachments) => Some(AskAnswer {
                        attachments,
                        ..answer
                    }),
                    (None, Some(attachments)) => Some(AskAnswer {
                        key: key.clone(),
                        attachments: Some(attachments),
                        ..AskAnswer::default()
                    }),
                    (None, None) => None,
                }
            })
            .collect()
    }

    fn file_ids(&self, stop: &Stop) -> Option<Vec<String>> {
        let ids: Vec<String> = self.files_on(stop).map(|f| f.id.clone()).collect();
        (!ids.is_empty()).then_some(ids)
    }
}

impl Answer {
    fn kept(&self, key: &str) -> Option<AskAnswer> {
        let answer = AskAnswer {
            key: key.to_owned(),
            picked: self.picked.clone(),
            other: written(&self.other),
            text: written(&self.text),
            condition: self.condition.as_ref().and_then(|c| written(c)),
            attachments: None,
            artifact: None,
        };
        let empty = answer.picked.is_empty()
            && answer.other.is_none()
            && answer.text.is_none()
            && answer.condition.is_none();
        (!empty).then_some(answer)
    }
}

fn written(edit: &TextEdit) -> Option<String> {
    (!edit.text.is_empty()).then(|| edit.text.clone())
}
