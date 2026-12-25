mod table;
mod view;

use std::collections::BTreeMap;

use attn_protocol::{DelegationPreferences, DelegationPreferencesSaveMessage};
use attn_ui::system::LongText;
use rune::Tx;

use super::harnesses;
use super::sections::Section;
use crate::State;
pub(super) use view::{overlay, page, pill};

#[derive(Default)]
pub(crate) struct Delegation {
    preferences: Option<DelegationPreferences>,
    confirmed: Option<DelegationPreferences>,
    revision: i64,
    generation: u64,
    error: String,
    pending: Option<Pending>,
    flight: Option<Flight>,
    deferred: bool,
    floor: u64,
    undo: Option<Undo>,
    expanded: Option<String>,
    expanded_alt: Option<String>,
    adoption: Option<BTreeMap<String, String>>,
    adoption_open: Option<String>,
    drafts: BTreeMap<String, Draft>,
}

struct Pending {
    value: DelegationPreferences,
    install_workflow_skill: bool,
}

enum Flight {
    Saving,
    Recovering(String),
}

struct Undo {
    label: String,
    previous: DelegationPreferences,
    generation: u64,
}

struct Draft {
    edit: LongText,
    field: table::Field,
}

fn page_state(state: &State) -> &Delegation {
    &state.window.settings.delegation
}

fn page_state_mut(state: &mut State) -> &mut Delegation {
    &mut state.window.settings.delegation
}

pub(super) fn busy(state: &State) -> bool {
    let d = page_state(state);
    d.flight.is_some() || d.pending.is_some()
}

pub(super) fn arrive(state: &mut State, tx: &mut Tx) {
    if state.window.settings.section != Section::Delegation {
        return;
    }
    let d = page_state_mut(state);
    d.undo = None;
    d.expanded = None;
    d.expanded_alt = None;
    d.adoption = None;
    d.adoption_open = None;
    d.drafts.clear();
    if d.preferences.is_some() {
        reload(state, tx);
    }
}

pub(super) fn reload(state: &mut State, tx: &mut Tx) {
    let d = page_state_mut(state);
    if d.flight.is_some() {
        d.deferred = true;
        return;
    }
    d.error.clear();
    fetch(state, tx);
}

fn fetch(state: &mut State, tx: &mut Tx) {
    let floor = page_state(state).floor;
    if harnesses::reading(state).is_some_and(|epoch| epoch > floor) {
        return;
    }
    harnesses::read(state, tx);
}

pub(super) fn fetched(
    state: &mut State,
    epoch: u64,
    read: Result<DelegationPreferences, String>,
    tx: &mut Tx,
) {
    let d = page_state_mut(state);
    if epoch <= d.floor {
        return;
    }
    match read {
        Ok(preferences) => {
            if preferences.revision != d.revision {
                d.generation += 1;
            }
            d.apply(preferences);
        }
        Err(why) => d.error = why,
    }
    if let Some(Flight::Recovering(refusal)) = &d.flight {
        let refusal = refusal.clone();
        if d.pending.take().is_some() {
            d.error = refusal;
        }
        land(state, tx);
    }
}

impl Delegation {
    fn confirm(&mut self, preferences: DelegationPreferences) {
        self.revision = preferences.revision;
        self.confirmed = Some(preferences);
    }

    fn apply(&mut self, preferences: DelegationPreferences) {
        self.preferences = Some(preferences.clone());
        self.confirm(preferences);
    }

    fn live_undo(&self) -> Option<&Undo> {
        self.undo
            .as_ref()
            .filter(|undo| undo.generation == self.generation)
    }
}

fn persist(state: &mut State, value: DelegationPreferences, install: bool, tx: &mut Tx) {
    let d = page_state_mut(state);
    d.preferences = Some(value.clone());
    d.error.clear();
    d.generation += 1;
    let install_workflow_skill =
        install || d.pending.as_ref().is_some_and(|p| p.install_workflow_skill);
    d.pending = Some(Pending {
        value,
        install_workflow_skill,
    });
    if d.flight.is_some() {
        return;
    }
    let floor = harnesses::epoch(state);
    let d = page_state_mut(state);
    d.floor = floor;
    d.flight = Some(Flight::Saving);
    drain(state, tx);
}

fn drain(state: &mut State, tx: &mut Tx) {
    let d = page_state_mut(state);
    let Some(Pending {
        mut value,
        install_workflow_skill,
    }) = d.pending.take()
    else {
        land(state, tx);
        return;
    };
    value.revision = d.revision;
    state.ask(
        move |request_id| DelegationPreferencesSaveMessage {
            request_id,
            preferences: value,
            install_workflow_skill: install_workflow_skill.then_some(true),
            ..DelegationPreferencesSaveMessage::new()
        },
        |state, answer, tx: &mut Tx| {
            let saved = answer.outcome().and_then(|reply| {
                harnesses::answered(&reply, "Saving delegation preferences failed")
            });
            match saved {
                Ok(read) => {
                    let preferences = read.preferences.clone();
                    harnesses::remember(state, read);
                    let d = page_state_mut(state);
                    if d.pending.is_some() {
                        d.confirm(preferences);
                    } else {
                        d.apply(preferences);
                    }
                    drain(state, tx);
                }
                Err(why) => {
                    let d = page_state_mut(state);
                    d.pending = None;
                    d.error = why.clone();
                    if let Some(confirmed) = d.confirmed.clone() {
                        d.preferences = Some(confirmed);
                    }
                    d.generation += 1;
                    d.flight = Some(Flight::Recovering(why));
                    fetch(state, tx);
                }
            }
        },
        tx,
    );
}

fn land(state: &mut State, tx: &mut Tx) {
    harnesses::caught_up(state);
    super::invalidate(state);
    let d = page_state_mut(state);
    d.flight = None;
    if std::mem::take(&mut d.deferred) {
        fetch(state, tx);
    }
}

pub(super) fn workflow_skill_installed(state: &State) -> Option<bool> {
    page_state(state)
        .confirmed
        .as_ref()
        .map(|p| p.workflow_skill_enabled)
}

pub(super) fn install_workflow_skill(state: &mut State, tx: &mut Tx) {
    let Some(preferences) = page_state(state).preferences.clone() else {
        return;
    };
    let next = DelegationPreferences {
        workflow_skill_enabled: true,
        ..preferences
    };
    persist(state, next, true, tx);
}

pub(super) fn refusal(state: &State) -> Option<&str> {
    let error = &page_state(state).error;
    (!error.is_empty()).then_some(error.as_str())
}

fn commit(state: &mut State, next: DelegationPreferences, tx: &mut Tx) {
    persist(state, next, false, tx);
}

fn commit_undoable(state: &mut State, next: DelegationPreferences, label: String, tx: &mut Tx) {
    let Some(previous) = page_state(state).preferences.clone() else {
        return;
    };
    persist(state, next, false, tx);
    let d = page_state_mut(state);
    d.undo = Some(Undo {
        label,
        previous,
        generation: d.generation,
    });
}

fn undo(state: &mut State, tx: &mut Tx) {
    let Some(previous) = page_state_mut(state).undo.take().map(|u| u.previous) else {
        return;
    };
    commit(state, previous, tx);
}

fn commit_draft(state: &mut State, key: &str, tx: &mut Tx) {
    let d = page_state(state);
    let (Some(draft), Some(preferences)) = (d.drafts.get(key), &d.preferences) else {
        return;
    };
    if let Some(next) = draft.field.commit(preferences, &draft.edit.text) {
        commit(state, next, tx);
    }
}

fn draft_mut<'a>(state: &'a mut State, field: &table::Field) -> &'a mut LongText {
    let key = field.key();
    let value = page_state(state)
        .preferences
        .as_ref()
        .map(|p| field.value(p))
        .unwrap_or_default();
    let draft = page_state_mut(state)
        .drafts
        .entry(key)
        .or_insert_with(|| Draft {
            edit: LongText::new(value.clone()),
            field: field.clone(),
        });
    if !draft.edit.focused && draft.edit.text != value {
        let height = draft.edit.dragged_height();
        draft.edit = LongText::new(value);
        draft.edit.set_dragged_height(height);
    }
    &mut draft.edit
}

pub(super) fn wanted(state: &State) -> Vec<super::route::Wanted> {
    let Some(preferences) = &page_state(state).preferences else {
        return Vec::new();
    };
    let mut wanted: Vec<super::route::Wanted> = Vec::new();
    for selection in table::selections(preferences) {
        let Some(kind) = view::route_through(state, selection).0.kind else {
            continue;
        };
        let routed = (selection.harness.clone(), true, kind);
        if super::catalogs::asked(state, true, &selection.harness, kind)
            && !wanted.contains(&routed)
        {
            wanted.push(routed);
        }
    }
    wanted
}
