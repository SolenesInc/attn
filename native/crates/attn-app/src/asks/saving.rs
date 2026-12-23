use std::collections::{BTreeMap, BTreeSet};

use attn_client::Connection;
use attn_protocol::{AskAnswer, AskDraft, AskDraftSaveMessage, AskDraftSaveResultMessage};
use attn_ui::system::LongText;
use rune::{TextEdit, Tx};
use serde_json::Value;

use super::{Answer, Draft, Stop, attach};
use crate::State;
use crate::sync_queue::{PendingMutations, RefusalOutcome};

/// How long editing pauses before the draft is saved: an annotation note's pause, measured to
/// clear an ordinary gap between keystrokes, 100 to 250 ms.
const PAUSE: f64 = 0.4;

pub(super) struct DraftSync {
    queue: PendingMutations<Value>,
    next_generation: i64,
    confirmed_form: Value,
    last_seen_form: Value,
    debounce_at: Option<f64>,
}

impl Default for DraftSync {
    fn default() -> Self {
        Self::restored(0, Value::Null)
    }
}

impl DraftSync {
    fn restored(generation: i64, form: Value) -> Self {
        Self {
            queue: PendingMutations::new_latest_value(generation, 1),
            next_generation: generation,
            confirmed_form: form.clone(),
            last_seen_form: form,
            debounce_at: None,
        }
    }

    fn can_adopt_remote(&self, remote_generation: i64, current_form: &Value) -> bool {
        remote_generation > self.queue.confirmed_rev()
            && self.queue.is_synced()
            && *current_form == self.confirmed_form
    }

    fn set_synced(&mut self, generation: i64, form: Value) {
        self.queue.set_confirmed_rev(generation);
        self.queue.clear_error();
        self.next_generation = self.next_generation.max(generation);
        self.confirmed_form = form.clone();
        self.last_seen_form = form;
        self.debounce_at = None;
    }

    fn on_disconnected(&mut self) {
        self.queue.on_disconnected();
        self.queue.resume();
    }
}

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
        .filter_map(|(id, stop)| {
            let file = held.iter().find(|f| &f.attachment.id == id)?;
            Some(attach::File::restored(file, stop))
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

pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) {
    if state.facts.connection != Connection::Connected {
        for draft in state.window.asks.drafts.values_mut() {
            draft.saving.on_disconnected();
        }
        return;
    }
    let mut due = Vec::new();
    let mut wake = f64::INFINITY;
    for (id, draft) in &mut state.window.asks.drafts {
        let form = draft.form();
        if form != draft.saving.last_seen_form {
            draft.saving.last_seen_form = form.clone();
            if form == draft.saving.confirmed_form && draft.saving.queue.is_synced() {
                draft.saving.debounce_at = None;
            } else {
                draft.saving.queue.replace_queued(form);
                draft.saving.debounce_at = Some(now + PAUSE);
            }
        }
        if !draft.saving.queue.has_ready_to_send() {
            draft.saving.debounce_at = None;
            continue;
        }
        match draft.saving.debounce_at {
            Some(at) if now >= at => {
                draft.saving.debounce_at = None;
                due.push(id.clone());
            }
            Some(at) => {
                wake = wake.min(at);
            }
            None => {
                draft.saving.debounce_at = Some(now + PAUSE);
                wake = wake.min(now + PAUSE);
            }
        }
    }
    for id in due {
        save(state, &id, tx);
    }
    if wake.is_finite() {
        tx.wake_at(wake);
    }
}

fn save(state: &mut State, id: &str, tx: &mut Tx) {
    let Some((op_id, sent_form, generation, message)) = ({
        let Some(draft) = state.window.asks.drafts.get_mut(id) else {
            return;
        };
        let current = draft.form();
        if current != draft.saving.last_seen_form {
            draft.saving.last_seen_form = current.clone();
            draft.saving.queue.replace_queued(current);
        }
        let Some(flight) = draft.saving.queue.begin_send() else {
            return;
        };
        let op_id = flight.id.clone();
        let sent_form = flight.op.clone();
        draft.saving.next_generation = draft
            .saving
            .next_generation
            .max(draft.saving.queue.confirmed_rev())
            + 1;
        let generation = draft.saving.next_generation;
        draft.saving.debounce_at = None;
        let message = AskDraftSaveMessage {
            ask_id: id.to_owned(),
            draft: draft.kept_with_generation(generation),
            ..AskDraftSaveMessage::new()
        };
        Some((op_id, sent_form, generation, message))
    }) else {
        return;
    };
    let id = id.to_owned();
    state.ask(
        move |request_id| AskDraftSaveMessage {
            request_id,
            ..message
        },
        move |state, answer, tx| {
            let result = answer.parse::<AskDraftSaveResultMessage>();
            let Some(draft) = state.window.asks.drafts.get_mut(&id) else {
                return;
            };
            let mut flush_next = false;
            match result {
                None => {
                    draft.saving.queue.on_transport_lost(&op_id);
                }
                Some(r) if r.stale == Some(true) && r.generation >= generation => {
                    draft.saving.queue.set_confirmed_rev(r.generation);
                    draft.saving.next_generation = draft.saving.next_generation.max(r.generation);
                    draft.saving.queue.on_transport_lost(&op_id);
                    flush_next = true;
                }
                Some(r) if !r.success => {
                    let open = state
                        .facts
                        .asks
                        .iter()
                        .any(|a| a.id == id && a.reply.is_none());
                    let err = r.error.unwrap_or_else(|| "the daemon refused it".into());
                    if open {
                        let outcome = draft.saving.queue.on_refused(Some(&op_id), err);
                        flush_next = outcome == Some(RefusalOutcome::Retry)
                            && draft.saving.debounce_at.is_none();
                    } else {
                        draft.saving.queue.ack(&op_id, generation);
                    }
                }
                Some(r) => {
                    if draft
                        .saving
                        .queue
                        .ack(&op_id, generation.max(r.generation))
                        .is_some()
                    {
                        draft.saving.confirmed_form = sent_form;
                    }
                    flush_next = draft.saving.queue.has_ready_to_send()
                        && draft.saving.debounce_at.is_none();
                }
            }
            if flush_next && state.facts.connection == Connection::Connected {
                save(state, &id, tx);
            }
        },
        tx,
    );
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
        self.saving.queue.last_error()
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
