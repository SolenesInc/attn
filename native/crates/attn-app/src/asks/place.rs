//! Where an ask is drawn: in the Asks panel, or in a module screen's `ui.ask`. Both draw it
//! through [`super::view`]. The panel's keys and its focus follow the one ask it shows, and a
//! part's controls act on the ask they were drawn for.

use std::borrow::Cow;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use attn_client::{Facts, TileKey};
use attn_protocol::{Ask, AskReply};
use attn_tile::{AskPart, Data};
use attn_ui::system::LongText;
use rune::{ClipboardContent, El, Key, KeyEvent, TextEdit, Tx};

use super::inline::Line;
use super::{Draft, Kind, view};
use crate::State;
use crate::files::place::From;
use crate::uploads::Attaching;

#[derive(Clone)]
enum Place {
    Panel,
    Part {
        key: Rc<str>,
        under_panel: bool,
        in_sidebar: bool,
        from: From,
    },
}

#[derive(Clone)]
pub(super) struct At {
    pub(super) ask: Rc<str>,
    place: Place,
}

impl At {
    pub(super) fn panel(ask: &str) -> At {
        At {
            ask: ask.into(),
            place: Place::Panel,
        }
    }

    pub(super) fn in_panel(&self) -> bool {
        matches!(self.place, Place::Panel)
    }

    /// Whether the letters of an id here copy it. Those of the sidebar do not.
    pub(super) fn copies_ids(&self) -> bool {
        !matches!(
            self.place,
            Place::Part {
                in_sidebar: true,
                ..
            }
        )
    }

    /// Where a link pressed here opens from: the ask in the panel, and in a part what a link of
    /// the part's screen opens from.
    pub(super) fn from(&self) -> From {
        match &self.place {
            Place::Panel => From::Ask(self.ask.to_string()),
            Place::Part { from, .. } => from.clone(),
        }
    }

    /// The key here of the element that the panel keys `key`, unique in the window.
    pub(super) fn key(&self, key: impl Into<String>) -> String {
        match &self.place {
            Place::Panel => key.into(),
            Place::Part { key: part, .. } => format!("{part}.{}", key.into()),
        }
    }

    /// The text of a field here, without the keyboard while the panel is open over it.
    pub(super) fn typed<'a>(&self, edit: Option<&'a LongText>) -> Cow<'a, LongText> {
        match edit {
            None => Cow::Owned(LongText::default()),
            Some(edit) => match self.place {
                Place::Part { under_panel, .. } if under_panel && edit.focused => {
                    Cow::Owned(unfocused(edit))
                }
                _ => Cow::Borrowed(edit),
            },
        }
    }

    /// What a field here edits. Rune keeps a field's focus in its text, and of two fields on one
    /// text the one drawn last would take it from the other. So while the panel is open over a
    /// part, the part's field has a copy.
    pub(super) fn edits(
        &self,
        text: impl for<'a> Fn(&'a mut State) -> &'a mut LongText + 'static,
    ) -> impl for<'a> Fn(&'a mut State) -> &'a mut LongText + 'static {
        let (in_panel, ask) = (self.in_panel(), self.ask.clone());
        move |state| {
            if in_panel || !super::stands_over_part(state, &ask) {
                return text(state);
            }
            let copy = unfocused(text(state));
            state.window.asks.covered = copy;
            &mut state.window.asks.covered
        }
    }

    /// What a field of one line here edits, as [`At::edits`].
    pub(super) fn line_edits(
        &self,
        text: impl for<'a> Fn(&'a mut State) -> &'a mut LongText + 'static,
    ) -> impl for<'a> Fn(&'a mut State) -> &'a mut TextEdit + 'static {
        let edits = self.edits(text);
        move |state| edits(state)
    }

    pub(super) fn keys(&self) -> impl Fn(&mut State, &KeyEvent, &mut Tx) -> bool + 'static {
        let at = self.clone();
        move |state, ev, tx| {
            if at.in_panel() {
                return view::field_key(state, ev, tx);
            }
            let sends = ev.key == Key::Enter && (ev.mods.cmd || ev.mods.ctrl);
            if sends {
                super::send_shown(state, &at.ask, tx);
            }
            sends
        }
    }

    pub(super) fn pastes(
        &self,
    ) -> impl Fn(&mut State, &ClipboardContent, &mut Tx) -> bool + 'static {
        let at = self.clone();
        move |state, content, _| match at.in_panel() {
            true => super::paste_into_field(state, content),
            false => super::paste_into_field_of(state, &at.ask, content),
        }
    }
}

fn unfocused(edit: &LongText) -> LongText {
    let mut copy = edit.clone();
    copy.focused = false;
    copy
}

/// `ui.ask` in a module screen: an open ask, or an answered one that the screen was opened for.
pub(crate) fn part(state: &State, part: &AskPart<TileKey>) -> Option<El> {
    let ask = state.facts.ask(part.ask)?;
    if ask.reply.is_some() && !names(part.subject, part.ask) {
        return None;
    }
    let at = At {
        ask: part.ask.into(),
        place: Place::Part {
            key: format!("{}/{}", part.key, part.ask).into(),
            under_panel: super::stands_over_part(state, part.ask),
            in_sidebar: crate::module::is_sidebar(part.screen),
            from: From::screen(state, part.screen),
        },
    };
    let t = crate::colors(&state.facts.settings, part.dark).ui;
    Some(view::part(state, ask, &at, &t))
}

fn names(subject: &Data, ask: &str) -> bool {
    matches!(subject, Data::Map(names) if names.get("ask").and_then(Data::as_str) == Some(ask))
}

/// What moves when the asks that module screens draw would be drawn otherwise. While the panel
/// is open over them they wait with what is written in it.
pub(crate) fn reads(state: &State) -> u64 {
    let named = state.scripts.asks_named();
    if named.is_empty() {
        return 0;
    }
    let asks = &state.window.asks;
    let mut h = DefaultHasher::new();
    (
        Arc::as_ptr(&state.facts.asks) as usize,
        Arc::as_ptr(&state.facts.asks_read) as usize,
        Arc::as_ptr(&state.facts.sessions) as usize,
        Arc::as_ptr(&state.facts.settings) as usize,
        state.readings.revision,
        state.pictures.revision,
        state.window.now_ms / 60_000,
        (
            super::is_open(state),
            super::tile::on_screen(state).map(|(ask, _)| &ask.id),
        ),
        asks.sending.is_some(),
        &asks.error,
        &asks.dropping_on,
        &asks.follows_open,
    )
        .hash(&mut h);
    named.hash(&mut h);
    if !super::is_open(state) {
        let parts = (named.iter()).filter(|ask| !super::stands_over_part(state, ask));
        for draft in parts.filter_map(|ask| asks.drafts.get(ask)) {
            draft.hash_drawn(&mut h);
        }
    }
    h.finish()
}

impl Draft {
    fn hash_drawn(&self, h: &mut DefaultHasher) {
        for (question, answer) in &self.answers {
            (
                question,
                &answer.picked,
                &answer.other,
                &answer.text,
                &answer.condition,
                answer.taken().map(super::proposals::Proposal::said),
                answer.replaced().map(super::proposals::Mine::said),
            )
                .hash(h);
        }
        (&self.note, self.note_opened, self.taken).hash(h);
        (self.sends_after_upload.is_some(), self.refusal()).hash(h);
        for file in self.files() {
            let pictured = file.picture.as_ref().is_some_and(|p| p.is_ready());
            (
                &file.id,
                file.uploading(),
                file.failed().is_some(),
                pictured,
            )
                .hash(h);
        }
    }
}

/// Whether a part draws `ask` as one question with a pill for each choice, where a press
/// answers. An ask with more to answer or a command to run draws whole, with Send, and so does
/// one whose draft or answer holds more than one choice.
pub(super) fn brief(state: &State, ask: &Ask) -> bool {
    let mut questions = super::questions(ask);
    let (Some(question), None) = (questions.next(), questions.next()) else {
        return false;
    };
    let plain = Kind::of(question) == Kind::One
        && !question.choices.is_empty()
        && question.default.is_none()
        && ask.re.is_none()
        && super::commands::of(ask).is_empty();
    plain
        && match &ask.reply {
            Some(reply) => one_choice(reply),
            None => (state.window.asks.drafts.get(&ask.id)).is_none_or(Draft::only_picks),
        }
}

/// The name of the routine whose chat asks.
pub(super) fn routine_asking<'a>(facts: &'a Facts, ask: &Ask) -> Option<&'a str> {
    let session = facts.sessions.iter().find(|s| s.id == ask.session_id)?;
    session.routine.map(|_| session.label.as_str())
}

/// Whether the subject of `ask` says more than its first question does.
pub(super) fn subject_adds(ask: &Ask) -> bool {
    let subject = Line::plain(&ask.subject);
    super::questions(ask)
        .next()
        .is_none_or(|question| Line::plain(&question.prompt).trim() != subject.trim())
}

fn one_choice(reply: &AskReply) -> bool {
    let empty = |text: &Option<String>| text.as_deref().is_none_or(str::is_empty);
    empty(&reply.note)
        && reply.attachments.as_ref().is_none_or(Vec::is_empty)
        && matches!(
            reply.answers.as_slice(),
            [answer] if answer.picked.len() == 1 && empty(&answer.other) && empty(&answer.condition)
        )
}

impl Draft {
    fn only_picks(&self) -> bool {
        self.files.is_empty()
            && self.note.text.is_empty()
            && (self.answers.values())
                .all(|answer| answer.other.text.is_empty() && answer.condition.is_none())
    }
}

/// Whether an answer to `ask` is on its way or has been taken.
pub(super) fn taken(state: &State, ask: &str) -> bool {
    let asks = &state.window.asks;
    asks.sending.is_some() || asks.drafts.get(ask).is_some_and(|draft| draft.taken)
}

/// Answers `question` of `ask` with the choice `label`, once however often it is pressed.
pub(super) fn answer_with(state: &mut State, ask: &str, question: &str, label: &str, tx: &mut Tx) {
    if taken(state, ask) {
        return;
    }
    super::choose(state, ask, question, Kind::One, label, tx);
    super::send_shown(state, ask, tx);
}
