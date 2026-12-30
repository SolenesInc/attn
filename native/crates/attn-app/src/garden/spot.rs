use attn_ui::system::LongText;
use rune::{Key, KeyEvent, Tx};
use serde::Serialize;

use crate::State;
use crate::requests::Answer;

#[derive(Default)]
pub(crate) struct Edit {
    writing: bool,
    busy: bool,
    failure: Option<String>,
    words: LongText,
    handover: Option<super::handover::Handover>,
}

#[derive(Clone, Copy)]
pub(super) enum Sends {
    Return,
    CmdReturn,
}

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct Spot {
    at: String,
    seed: String,
    part: String,
}

impl Spot {
    pub(super) fn new(at: &str, seed: &str, part: &str) -> Spot {
        Spot {
            at: at.to_owned(),
            seed: seed.to_owned(),
            part: part.to_owned(),
        }
    }

    pub(super) fn key(&self, suffix: &str) -> String {
        format!("{}.{}.{suffix}", self.at, self.part)
    }

    pub(super) fn field(&self) -> String {
        self.key("field")
    }

    pub(super) fn seed(&self) -> &str {
        &self.seed
    }

    pub(super) fn part(&self) -> &str {
        &self.part
    }

    fn edit<'a>(&self, state: &'a State) -> Option<&'a Edit> {
        state.window.garden.edits.get(self)
    }

    pub(super) fn busy(&self, state: &State) -> bool {
        self.edit(state).is_some_and(|e| e.busy)
    }

    pub(super) fn words_mut<'a>(&self, state: &'a mut State) -> &'a mut LongText {
        state.window.garden.revision += 1;
        &mut state
            .window
            .garden
            .edits
            .entry(self.clone())
            .or_default()
            .words
    }

    pub(super) fn words(&self, state: &State) -> String {
        self.edit(state)
            .map_or("", |e| e.words.text.trim())
            .to_owned()
    }

    pub(super) fn handover_draft<'a>(
        &self,
        state: &'a mut State,
    ) -> &'a mut super::handover::Handover {
        state.window.garden.revision += 1;
        state
            .window
            .garden
            .edits
            .entry(self.clone())
            .or_default()
            .handover
            .get_or_insert_with(Default::default)
    }

    pub(super) fn handover_mut<'a>(
        &self,
        state: &'a mut State,
    ) -> Option<&'a mut super::handover::Handover> {
        state
            .window
            .garden
            .edits
            .get_mut(self)
            .and_then(|e| e.handover.as_mut())
    }

    pub(super) fn write(&self, state: &mut State, words: &str, tx: &mut Tx) {
        self.write_with(state, words, None, tx);
    }

    pub(super) fn write_with(
        &self,
        state: &mut State,
        words: &str,
        handover: Option<super::handover::Handover>,
        tx: &mut Tx,
    ) {
        if self.busy(state) {
            return;
        }
        let mut words = LongText::new(words);
        words.anchor = 0;
        state.window.garden.edits.insert(
            self.clone(),
            Edit {
                writing: true,
                words,
                handover,
                ..Edit::default()
            },
        );
        state.window.garden.revision += 1;
        tx.focus_and_reveal(self.field(), true);
    }

    pub(super) fn field_key(
        &self,
        state: &mut State,
        ev: &KeyEvent,
        (home, sends): (&str, Sends),
        commit: impl FnOnce(&mut State, String, &mut Tx),
        tx: &mut Tx,
    ) -> bool {
        let answer_due = self.edit(state).is_some_and(|e| e.busy);
        let send = match sends {
            Sends::Return => !ev.mods.shift,
            Sends::CmdReturn => ev.mods.cmd,
        };
        match ev.key {
            Key::Enter | Key::Escape if answer_due => true,
            Key::Enter if send => {
                let words = self.words(state);
                commit(state, words, tx);
                true
            }
            Key::Escape => {
                self.close(state, home, true, tx);
                true
            }
            _ => false,
        }
    }

    pub(super) fn fail(&self, state: &mut State, reason: String) {
        if let Some(edit) = state.window.garden.edits.get_mut(self) {
            edit.busy = false;
            edit.failure = Some(reason);
        }
        state.window.garden.revision += 1;
    }

    pub(super) fn put_away(&self, state: &mut State, home: &str, tx: &mut Tx) {
        self.close(state, home, true, tx);
    }

    pub(super) fn forget(&self, state: &mut State) {
        state.window.garden.edits.remove(self);
        state.window.garden.revision += 1;
    }

    pub(super) fn put_away_written(
        state: &mut State,
        (at, seed): (&str, &str),
        home: &str,
        tx: &mut Tx,
    ) -> bool {
        let written: Vec<Spot> = state
            .window
            .garden
            .edits
            .iter()
            .filter(|(spot, edit)| spot.at == at && spot.seed == seed && edit.writing && !edit.busy)
            .map(|(spot, _)| spot.clone())
            .collect();
        for spot in &written {
            spot.close(state, home, true, tx);
        }
        !written.is_empty()
    }

    fn close(&self, state: &mut State, home: &str, ring: bool, tx: &mut Tx) {
        self.forget(state);
        tx.focus_and_reveal(home.to_owned(), ring);
    }

    fn may_move_keyboard(&self, state: &State, tx: &Tx) -> bool {
        let Some(focused) = tx.focused() else {
            return true;
        };
        !state
            .window
            .garden
            .edits
            .iter()
            .any(|(spot, edit)| spot != self && edit.writing && focused.starts_with(&spot.key("")))
    }

    pub(super) fn send<M: Serialize>(
        &self,
        state: &mut State,
        build: impl FnOnce(String) -> M,
        home: String,
        tx: &mut Tx,
    ) {
        self.send_as(state, None, build, home, |_, _, _| {}, tx);
    }

    pub(super) fn send_as<M: Serialize>(
        &self,
        state: &mut State,
        id: Option<String>,
        build: impl FnOnce(String) -> M,
        home: String,
        after: impl FnOnce(&mut State, &Answer, &mut Tx) + 'static,
        tx: &mut Tx,
    ) {
        let Some(writing) = self.begin(state) else {
            return;
        };
        let spot = self.clone();
        let id = id.unwrap_or_else(|| state.next_request_id());
        let command = build(id.clone());
        let profile_gen = state.current_profile_gen();
        state.ask_as(
            id,
            &command,
            move |state, answer, tx| {
                after(state, &answer, tx);
                let same_profile = state.current_profile_gen() == profile_gen;
                spot.finish(
                    state,
                    answer.outcome().map(|_| ()),
                    writing,
                    &home,
                    same_profile,
                    tx,
                );
            },
            tx,
        );
    }

    pub(super) fn begin(&self, state: &mut State) -> Option<bool> {
        if self.busy(state) {
            return None;
        }
        let garden = &mut state.window.garden;
        garden
            .edits
            .retain(|spot, edit| spot == self || edit.writing || edit.busy);
        let edit = garden.edits.entry(self.clone()).or_default();
        let writing = edit.writing;
        edit.busy = true;
        edit.failure = None;
        garden.revision += 1;
        Some(writing)
    }

    pub(super) fn finish(
        &self,
        state: &mut State,
        outcome: Result<(), String>,
        writing: bool,
        home: &str,
        same_profile: bool,
        tx: &mut Tx,
    ) {
        if self.edit(state).is_none() {
            return;
        }
        let moves_keyboard = same_profile && self.may_move_keyboard(state, tx);
        match outcome {
            Ok(()) if moves_keyboard => self.close(state, home, writing, tx),
            Ok(()) => self.forget(state),
            Err(reason) => {
                self.fail(state, reason);
                if writing && moves_keyboard {
                    tx.focus_and_reveal(self.field(), true);
                }
            }
        }
    }
}

pub(super) struct Shown<'a> {
    pub(super) writing: bool,
    pub(super) words: Option<&'a LongText>,
    pub(super) handover: Option<&'a super::handover::Handover>,
    pub(super) busy: bool,
    pub(super) failure: Option<&'a str>,
}

impl super::Garden {
    pub(super) fn shown(&self, spot: &Spot) -> Shown<'_> {
        let edit = self.edits.get(spot);
        Shown {
            writing: edit.is_some_and(|e| e.writing),
            words: edit.filter(|e| e.writing).map(|e| &e.words),
            handover: edit.filter(|e| e.writing).and_then(|e| e.handover.as_ref()),
            busy: edit.is_some_and(|e| e.busy),
            failure: edit.and_then(|e| e.failure.as_deref()),
        }
    }
}
