use std::collections::{BTreeMap, BTreeSet};

use attn_client::Connection;
use attn_protocol::{AskAnswer, AskDraft, AskDraftSaveMessage, AskDraftSaveResultMessage};
use attn_ui::system::LongText;
use rune::{TextEdit, Tx};
use serde_json::Value;

use super::{Answer, Draft, Stop, attach};
use crate::State;
use crate::draft_sync::{DraftSync, Due, PAUSE, Saved};

pub(super) fn restore(state: &mut State) {
    for ask in state.facts.asks.iter().filter(|a| a.reply.is_none()) {
        let Some(stored) = &ask.draft else {
            continue;
        };
        let held = ask.draft_files.as_deref().unwrap_or_default();
        if let Some(existing) = state.window.asks.drafts.get_mut(&ask.id) {
            for file in &mut existing.files {
                file.arrived(held);
            }
            let current_form = existing.form();
            if !existing
                .saving
                .can_adopt_remote(stored.generation, &current_form)
            {
                continue;
            }
            existing.adopt(stored, held);
            let adopted_form = existing.form();
            existing.saving.set_synced(stored.generation, adopted_form);
            continue;
        }
        let mut draft = Draft {
            answers: restored_answers(&stored.answers),
            note: LongText::new(stored.note.clone().unwrap_or_default()),
            files: restored_files(stored, held),
            ..Draft::default()
        };
        let form = draft.form();
        draft.saving = DraftSync::restored(stored.generation, form);
        state.window.asks.drafts.insert(ask.id.clone(), draft);
    }
}

fn restored_files(stored: &AskDraft, held: &[attn_protocol::AskDraftFile]) -> Vec<attach::File> {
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
        .map(|(id, stop)| attach::File::named_by_draft(id, stop, held))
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

pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) {
    if state.facts.connection != Connection::Connected {
        for draft in state.window.asks.drafts.values_mut() {
            draft.saving.on_disconnected();
        }
        return;
    }
    let mut ready = Vec::new();
    let mut wake = f64::INFINITY;
    for (id, draft) in &mut state.window.asks.drafts {
        let form = draft.form();
        draft.saving.note(form, now, PAUSE);
        match draft.saving.due(now) {
            Due::Now => ready.push(id.clone()),
            Due::At(at) => wake = wake.min(at),
            Due::Nothing => {}
        }
    }
    for id in ready {
        save(state, &id, tx);
    }
    if wake.is_finite() {
        tx.wake_at(wake);
    }
}

fn save(state: &mut State, id: &str, tx: &mut Tx) {
    let Some(draft) = state.window.asks.drafts.get_mut(id) else {
        return;
    };
    let current = draft.form();
    let Some(sending) = draft.saving.begin(current) else {
        return;
    };
    let generation = sending.generation;
    let message = AskDraftSaveMessage {
        ask_id: id.to_owned(),
        draft: draft.kept_with_generation(generation),
        ..AskDraftSaveMessage::new()
    };
    let id = id.to_owned();
    state.ask(
        move |request_id| AskDraftSaveMessage {
            request_id,
            ..message
        },
        move |state, answer, tx| {
            let saved = match answer.parse::<AskDraftSaveResultMessage>() {
                None => Saved::Lost,
                Some(r) if r.stale == Some(true) && r.generation >= generation => {
                    Saved::Stale(r.generation)
                }
                Some(r) if r.success => Saved::Done(r.generation),
                Some(r) if is_open(state, &id) => {
                    Saved::Refused(r.error.unwrap_or_else(|| "the daemon refused it".into()))
                }
                Some(_) => Saved::OwnerGone,
            };
            let Some(draft) = state.window.asks.drafts.get_mut(&id) else {
                return;
            };
            let next = draft.saving.answered(sending, saved);
            if next && state.facts.connection == Connection::Connected {
                save(state, &id, tx);
            }
        },
        tx,
    );
}

fn is_open(state: &State, id: &str) -> bool {
    (state.facts.asks.iter()).any(|ask| ask.id == id && ask.reply.is_none())
}

fn adopt_text(edit: &mut TextEdit, text: &str) {
    if edit.text != text {
        edit.replace_text(text);
    }
}

impl Draft {
    fn adopt(&mut self, stored: &AskDraft, held: &[attn_protocol::AskDraftFile]) {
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
        self.files = restored_files(stored, held)
            .into_iter()
            .map(|next| {
                let own = before
                    .iter()
                    .position(|file| file.id == next.id && file.uploaded_here());
                match own {
                    Some(at) => {
                        let mut file = before.swap_remove(at);
                        file.stop = next.stop;
                        file
                    }
                    None => next,
                }
            })
            .collect();
    }

    pub(super) fn refusal(&self) -> Option<&str> {
        self.saving.last_error()
    }

    pub(super) fn kept_with_generation(&self, generation: i64) -> AskDraft {
        AskDraft {
            generation,
            answers: self.kept_answers(),
            note: written(&self.note),
            attachments: self.file_ids(&Stop::Note),
        }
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

    fn form(&self) -> Value {
        let kept = self.kept_with_generation(0);
        if kept.answers.is_empty() && kept.note.is_none() && kept.attachments.is_none() {
            return Value::Null;
        }
        serde_json::to_value(kept).unwrap_or(Value::Null)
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
