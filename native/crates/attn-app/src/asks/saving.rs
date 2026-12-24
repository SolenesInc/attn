use std::collections::{BTreeMap, BTreeSet};

use attn_client::Facts;
use attn_protocol::{AskAnswer, AskDraft};
use attn_ui::system::LongText;
use rune::{TextEdit, Tx};
use serde_json::Value;

use super::{Answer, Draft, Stop, attach};
use crate::State;
use crate::draft_keeping::{Keeping, Kept, follow, joined, save_due};
use crate::draft_local::{LocalCopy, Place};

fn restored_files(stored: &AskDraft) -> Vec<attach::File> {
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
        .map(|(id, stop)| attach::File::named_by_draft(id, stop))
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
        let stored = facts.drafts.get(Draft::KIND, &ask.id);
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
        (draft.keeping).owner_gone(shared.draft_copies(), Draft::KIND, id);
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
    let (mut due, mut arrived, mut coming) = (Vec::new(), Vec::new(), Vec::new());
    for (id, draft) in &mut state.window.asks.drafts {
        let Some(followed) = follow(draft, id, (&facts, root), None, now) else {
            continue;
        };
        changed |= followed.changed;
        due.push((id.clone(), followed.due));
        if !followed.reached {
            continue;
        }
        let held = (facts.drafts.get(Draft::KIND, id)).and_then(|stored| stored.files.as_deref());
        let mut came = false;
        for file in &mut draft.files {
            came |= file.arrived(held.unwrap_or_default());
            if file.uploading() && draft.keeping.carry(&file.id) {
                coming.push((id.clone(), file.id.clone()));
            }
        }
        if came {
            arrived.push(id.clone());
        }
    }
    changed |= !arrived.is_empty();
    save_due::<Draft>(state, due, tx);
    for (ask, file) in coming {
        attach::put(state, ask, file, tx);
    }
    for ask in arrived {
        super::uploaded(state, &ask, tx);
    }
    changed
}

fn adopt_text(edit: &mut TextEdit, text: &str) {
    if edit.text != text {
        edit.replace_text(text);
    }
}

impl Kept for Draft {
    const KIND: &'static str = "ask";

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
        for file in &mut draft.files {
            if let Some(path) = copy.sources.get(&file.id) {
                file.resume_from_path(path);
            } else if copy.uploading.contains(&file.id)
                && let Ok(png) = std::fs::read(place.bytes_at(&file.id))
            {
                file.resume_from_png(png.into(), &state.pictures);
            }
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
        LocalCopy {
            draft: form.clone(),
            uploading: (self.pasted().iter())
                .map(|(id, _)| (*id).to_owned())
                .collect(),
            sources: (self.files.iter())
                .filter_map(|file| Some((file.id.clone(), file.coming_from()?.to_owned())))
                .collect(),
            ..LocalCopy::default()
        }
    }

    fn in_transit(&self) -> bool {
        self.files.iter().any(attach::File::uploading)
    }

    fn pasted(&self) -> Vec<(&str, &[u8])> {
        (self.files.iter())
            .filter_map(|file| Some((file.id.as_str(), file.coming_png()?)))
            .collect()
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
                let Some(at) = before.iter().position(|file| file.id == next.id) else {
                    return next;
                };
                let mut file = before.swap_remove(at);
                file.stop = next.stop;
                file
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
        for file in theirs.files {
            if self.files.iter().all(|ours| ours.id != file.id) {
                self.files.push(file);
            }
        }
    }
}

impl Draft {
    pub(super) fn refusal(&self) -> Option<&str> {
        self.keeping.sync.last_error()
    }

    fn kept_answers(&self) -> Vec<AskAnswer> {
        let attached = self.files.iter().filter_map(|f| match &f.stop {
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
