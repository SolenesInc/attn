use std::collections::BTreeMap;

use attn_protocol::SetSettingMessage;
use rune::{TextEdit, Tx};

use crate::State;
use crate::acts::Act;

/// How long a field's Saved mark shows once its value lands.
const SAVED_MARK_SECONDS: f64 = 1.6;

#[derive(Clone, Copy)]
pub(crate) struct Codec {
    pub(crate) actual: fn(&BTreeMap<String, String>, &str) -> String,
    pub(crate) serialize: fn(&str, &str) -> Result<String, String>,
}

fn stored(settings: &BTreeMap<String, String>, key: &str) -> String {
    settings.get(key).cloned().unwrap_or_default()
}

/// The setting as the daemon holds it, saved as typed.
pub(crate) const PLAIN: Codec = Codec {
    actual: stored,
    serialize: |_, draft| Ok(draft.to_owned()),
};

/// The setting as the daemon holds it, saved trimmed.
pub(crate) const TRIMMED: Codec = Codec {
    actual: stored,
    serialize: |_, draft| Ok(draft.trim().to_owned()),
};

const PROFILE_SCOPED: &[&str] = &[
    super::desktop::NOTEBOOK_ROOT,
    super::instructions::SWITCH,
    super::agents::OWN_PR_COMMENTS,
    super::agents::TENDER_RESUME,
    super::phone_rules::ROLES,
    super::phone_rules::ASKS_ALWAYS,
    crate::file_openers::CHOSEN,
];

pub(super) fn is_profile_scoped(key: &str) -> bool {
    PROFILE_SCOPED.contains(&key)
}

#[derive(Default)]
pub(crate) struct Autosave {
    fields: BTreeMap<String, Field>,
    profile: String,
    profile_epoch: u64,
}

pub(crate) struct Field {
    pub(crate) draft: TextEdit,
    saved: String,
    actual: String,
    attempting: Option<String>,
    pending: bool,
    requested: Option<Cause>,
    pub(crate) error: Option<String>,
    pub(crate) notice: Option<String>,
    confirmed: bool,
    saved_mark: Option<f64>,
    codec: Codec,
    on: Option<(String, String)>,
}

impl Default for Field {
    fn default() -> Field {
        Field {
            draft: TextEdit::default(),
            saved: String::new(),
            actual: String::new(),
            attempting: None,
            pending: false,
            requested: None,
            error: None,
            notice: None,
            confirmed: false,
            saved_mark: None,
            codec: PLAIN,
            on: None,
        }
    }
}

impl Field {
    fn dirty(&self) -> bool {
        self.draft.text != self.saved || self.pending || self.error.is_some()
    }
}

impl Autosave {
    pub(crate) fn field(&self, key: &str) -> Option<&Field> {
        self.fields.get(key)
    }

    pub(crate) fn draft(&self, key: &str) -> &str {
        self.fields.get(key).map_or("", |f| f.draft.text.as_str())
    }

    pub(crate) fn draft_mut(&mut self, key: &str) -> &mut TextEdit {
        &mut self.fields.entry(key.to_owned()).or_default().draft
    }

    pub(crate) fn ensure(&mut self, key: &str, settings: &BTreeMap<String, String>, codec: Codec) {
        self.fields.entry(key.to_owned()).or_insert_with(|| {
            let actual = (codec.actual)(settings, key);
            Field {
                draft: TextEdit::new(actual.clone()),
                saved: actual.clone(),
                actual,
                codec,
                ..Field::default()
            }
        });
    }

    pub(crate) fn ensure_on(
        &mut self,
        machine: &str,
        key: &str,
        settings: &BTreeMap<String, String>,
        codec: Codec,
    ) {
        self.fields
            .entry(on_machine(machine, key))
            .or_insert_with(|| {
                let actual = (codec.actual)(settings, key);
                Field {
                    draft: TextEdit::new(actual.clone()),
                    saved: actual.clone(),
                    actual,
                    codec,
                    on: Some((machine.to_owned(), key.to_owned())),
                    ..Field::default()
                }
            });
    }

    pub(crate) fn follow_profile(&mut self, selected: &str) -> bool {
        if self.profile == selected {
            return false;
        }
        self.profile = selected.to_owned();
        self.profile_epoch += 1;
        self.fields
            .retain(|key, field| field.on.is_some() || !is_profile_scoped(key));
        true
    }

    pub(crate) fn sync(&mut self, settings: &BTreeMap<String, String>) {
        self.sync_where(settings, |on| on.is_none());
    }

    pub(crate) fn sync_on(&mut self, machine: &str, settings: &BTreeMap<String, String>) {
        self.sync_where(settings, |on| on.is_some_and(|(m, _)| m == machine));
    }

    fn sync_where(
        &mut self,
        settings: &BTreeMap<String, String>,
        follows: impl Fn(Option<&(String, String)>) -> bool,
    ) {
        for (id, field) in &mut self.fields {
            if !follows(field.on.as_ref()) {
                continue;
            }
            let key = field
                .on
                .as_ref()
                .map_or(id.as_str(), |(_, key)| key.as_str());
            let actual = (field.codec.actual)(settings, key);
            if field.actual == actual {
                continue;
            }
            if field.draft.text == field.saved && !field.pending {
                field.draft = TextEdit::new(actual.clone());
                field.saved = actual.clone();
            }
            field.actual = actual;
        }
    }

    pub(crate) fn needs_flush(&self) -> bool {
        self.fields
            .values()
            .any(|f| f.pending || f.draft.text != f.saved || f.error.is_some())
    }

    pub(crate) fn sending(&self, key: &str) -> bool {
        self.fields.get(key).is_some_and(|f| f.pending)
    }

    pub(crate) fn saving(&self) -> bool {
        self.fields.values().any(|f| f.pending)
    }

    pub(crate) fn refusals(&self) -> impl Iterator<Item = (&str, &str)> {
        self.fields
            .iter()
            .filter_map(|(key, f)| f.error.as_deref().map(|e| (key.as_str(), e)))
    }

    pub(crate) fn saved(&self) -> bool {
        !self.saving()
            && self.fields.values().all(|f| f.error.is_none())
            && self.fields.values().any(|f| f.confirmed)
            && self.fields.values().all(|f| f.draft.text == f.saved)
    }

    pub(crate) fn shows_saved_mark(&self, key: &str) -> bool {
        self.fields.get(key).is_some_and(|f| f.saved_mark.is_some())
    }

    pub(crate) fn keys(&self) -> Vec<String> {
        self.fields.keys().cloned().collect()
    }

    pub(crate) fn expire(&mut self, now: f64) -> bool {
        let mut went = false;
        for field in self.fields.values_mut() {
            if field.saved_mark.is_some_and(|until| now >= until) {
                field.saved_mark = None;
                went = true;
            }
        }
        went
    }
}

pub(crate) fn on_machine(machine: &str, key: &str) -> String {
    format!("{machine}.{key}")
}

fn autosave(state: &mut State) -> &mut Autosave {
    &mut state.window.settings.autosave
}

pub(crate) fn apply(state: &mut State, key: &str, value: &str, tx: &mut Tx) {
    if is_profile_scoped(key) && !state.facts.profile_settings_ready {
        return;
    }
    let settings = crate::machine::settings(&state.facts).into_owned();
    let fields = autosave(state);
    fields.ensure(key, &settings, PLAIN);
    let field = fields.fields.get_mut(key).expect("ensured");
    field.draft = TextEdit::new(value);
    field.confirmed = false;
    commit(state, key, tx);
}

#[derive(Clone)]
pub(crate) enum Cause {
    At { control: Option<String>, act: Act },
    Left,
}

impl Cause {
    pub(crate) fn at(control: impl Into<String>, tx: &Tx) -> Cause {
        Cause::At {
            control: Some(control.into()),
            act: Act::of(tx),
        }
    }

    pub(crate) fn here(tx: &Tx) -> Cause {
        Cause::At {
            control: tx.focused().map(str::to_owned),
            act: Act::of(tx),
        }
    }

    pub(crate) fn show(&self, refusal: String, tx: &mut Tx) {
        match self {
            Cause::At { control, act } if !act.is_past() => {
                attn_ui::blocks::show_refusal(tx, super::BODY, refusal, control.as_deref())
            }
            _ => {
                tx.instant();
                crate::scroll::keep_focus_in_place(tx);
            }
        }
    }
}

pub(crate) fn commit(state: &mut State, key: &str, tx: &mut Tx) {
    send(state, key, Cause::here(tx), tx);
}

fn send(state: &mut State, key: &str, cause: Cause, tx: &mut Tx) {
    let Some(field) = autosave(state).fields.get_mut(key) else {
        return;
    };
    if field.pending {
        if field.attempting.as_deref() != Some(field.draft.text.as_str()) {
            field.requested = Some(cause);
        }
        return;
    }
    if field.draft.text == field.saved {
        field.error = None;
        return;
    }
    let draft = field.draft.text.clone();
    field.attempting = Some(draft.clone());
    let value = match (field.codec.serialize)(key, &draft) {
        Ok(value) => value,
        Err(reason) => {
            field.error = Some(reason);
            field.confirmed = false;
            cause.show(refusal_key(key), tx);
            super::flushed(state, tx);
            return;
        }
    };
    tx.instant();
    field.pending = true;
    let (machine, setting) = match &field.on {
        Some((machine, setting)) => (Some(machine.clone()), setting.clone()),
        None => (None, key.to_owned()),
    };
    let profile_scoped = machine.is_none() && is_profile_scoped(&setting);
    let sent_profile_epoch = profile_scoped.then_some(autosave(state).profile_epoch);
    let profile_id = (profile_scoped && !state.facts.profiles.selected.is_empty())
        .then(|| state.facts.profiles.selected.clone());
    let key = key.to_owned();
    let id = state.next_request_id();
    let reach = match machine {
        Some(_) => attn_client::Reach::Home,
        None => crate::machine::reach(&state.facts, &setting),
    };
    let command = SetSettingMessage {
        key: setting,
        value,
        machine,
        profile_id: profile_id.map(attn_protocol::ProfileRef::new),
        request_id: Some(id.clone()),
        ..SetSettingMessage::new()
    };
    state.ask_on(
        reach,
        id,
        &command,
        move |state, answer, tx| {
            let outcome = answer
                .outcome()
                .map(|reply| reply.body["notice"].as_str().map(str::to_owned));
            landed(state, &key, draft, sent_profile_epoch, outcome, cause, tx);
        },
        tx,
    );
}

pub(crate) fn commit_on_leave(state: &mut State, key: &str, tx: &mut Tx) {
    let Some(field) = autosave(state).fields.get(key) else {
        return;
    };
    if !field.dirty() {
        return;
    }
    if field.error.is_some() && field.attempting.as_deref() == Some(field.draft.text.as_str()) {
        return;
    }
    send(state, key, Cause::Left, tx);
}

fn refusal_key(key: &str) -> String {
    format!("settings.refusal.{key}")
}

fn landed(
    state: &mut State,
    key: &str,
    draft: String,
    sent_profile_epoch: Option<u64>,
    outcome: Result<Option<String>, String>,
    cause: Cause,
    tx: &mut Tx,
) {
    if sent_profile_epoch.is_some_and(|epoch| autosave(state).profile_epoch != epoch) {
        return;
    }
    let now = tx.clock();
    let Some(field) = autosave(state).fields.get_mut(key) else {
        return;
    };
    field.pending = false;
    match outcome {
        Ok(notice) => {
            field.saved = draft;
            field.confirmed = true;
            field.error = None;
            field.notice = notice;
            field.saved_mark = Some(now + SAVED_MARK_SECONDS);
            tx.wake_at(now + SAVED_MARK_SECONDS);
        }
        Err(reason) => {
            field.error = Some(reason);
            field.notice = None;
            field.confirmed = false;
        }
    }
    tx.instant();
    let refused = field.error.is_some();
    let requested = field.requested.take();
    if refused {
        cause.show(refusal_key(key), tx);
    }
    if let Some(requested) = requested {
        send(state, key, requested, tx);
    }
    super::flushed(state, tx);
}

pub(crate) fn flush(state: &mut State, tx: &mut Tx) {
    for key in autosave(state).keys() {
        commit(state, &key, tx);
    }
}
