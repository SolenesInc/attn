use std::cell::RefCell;

use attn_protocol::go_values::FEATURES;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Field, Inline, Refusal, SettingItem, Stack, saved};
use attn_ui::keycap;
use attn_ui::system::{
    Beside, Button, Control, FieldState, Segment, Segmented, TextInput, Type, arrows, line_box,
    number_box, switch, words,
};
use rune::{El, Tx};

use super::autosave;
use crate::{State, setting};

pub(super) struct SettingField {
    key: String,
    label: String,
    placeholder: String,
    step: Option<f64>,
    hint: Option<String>,
}

impl SettingField {
    pub(super) fn new(key: impl Into<String>, label: impl Into<String>) -> SettingField {
        SettingField {
            key: key.into(),
            label: label.into(),
            placeholder: String::new(),
            step: None,
            hint: None,
        }
    }

    pub(super) fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub(super) fn step(mut self, step: f64) -> Self {
        self.step = Some(step);
        self
    }

    pub(super) fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub(super) fn build(self, state: &State, t: &Tokens) -> Block {
        let key = self.key.as_str();
        let input = setting_input(state, key, &self.label, &self.placeholder);
        let refused = refused(state, key);
        let control = match self.step {
            Some(step) => number_box(input.trailing(setting_arrows(key, step, t)), refused, t),
            None => line_box(input, refused, t),
        };
        let mut field = Field::new(super::field_key(key), self.label)
            .mark(saved_mark(state, key, t))
            .control(control)
            .refusal(refusal(state, key, t));
        if let Some(hint) = self.hint {
            field = field.hint(hint);
        }
        field.build(t)
    }
}

fn setting_input(state: &State, key: &str, label: &str, placeholder: &str) -> TextInput {
    let field = state.window.settings.autosave.field(key);
    let empty = rune::TextEdit::default();
    let (edit, submit, left) = (key.to_owned(), key.to_owned(), key.to_owned());
    TextInput::new(field.map_or(&empty, |f| &f.draft))
        .key(super::field_key(key))
        .label(label.to_owned())
        .placeholder(placeholder.to_owned())
        .on_edit(move |state: &mut State| state.window.settings.autosave.draft_mut(&edit))
        .on_submit(move |state: &mut State, tx: &mut Tx| autosave::commit(state, &submit, tx))
        .on_blur(move |state: &mut State, tx: &mut Tx| autosave::commit_on_leave(state, &left, tx))
}

fn refused(state: &State, key: &str) -> FieldState {
    let field = state.window.settings.autosave.field(key);
    FieldState::failed_if(field.is_some_and(|f| f.error.is_some()))
}

pub(super) fn number_field(
    state: &State,
    key: &'static str,
    label: &str,
    placeholder: &str,
    step: f64,
    t: &Tokens,
) -> El {
    let input =
        setting_input(state, key, label, placeholder).trailing(setting_arrows(key, step, t));
    Stack::tight()
        .items_end()
        .child(
            Inline::loose()
                .child(El::from(number_box(input, refused(state, key), t)))
                .children(saved_mark(state, key, t)),
        )
        .children(refusal(state, key, t))
}

pub(super) fn setting_arrows(key: &str, step: f64, t: &Tokens) -> El {
    let setting = key.to_owned();
    arrows(
        &super::field_key(key),
        t,
        move |state: &mut State, up, tx| {
            let next = stepped_value(state.window.settings.autosave.draft(&setting), step, up);
            autosave::apply(state, &setting, &next, tx);
        },
    )
}

pub(super) fn saved_mark(state: &State, key: &str, t: &Tokens) -> Option<El> {
    state
        .window
        .settings
        .autosave
        .shows_saved_mark(key)
        .then(|| saved(format!("settings.saved.{key}"), t))
}

pub(super) fn stepped_value(typed: &str, step: f64, up: bool) -> String {
    let now = typed.trim().parse::<f64>().unwrap_or(0.0);
    let next = if up { now + step } else { now - step };
    if next.fract() == 0.0 {
        format!("{}", next as i64)
    } else {
        format!("{next}")
    }
}

#[derive(Default)]
pub(crate) struct Anchors(RefCell<Vec<(String, String)>>);

impl Anchors {
    fn anchor(&self, key: &str, focus: String) {
        self.0.borrow_mut().push((key.to_owned(), focus));
    }

    pub(super) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub(super) fn focus(&self, key: &str) -> String {
        self.0
            .borrow()
            .iter()
            .find(|(anchored, _)| anchored == key)
            .map_or_else(|| retry_key(key), |(_, focus)| focus.clone())
    }

    fn has(&self, key: &str) -> bool {
        self.0.borrow().iter().any(|(anchored, _)| anchored == key)
    }
}

pub(super) fn unanchored_refusals(state: &State, t: &Tokens) -> Vec<El> {
    let dialog = &state.window.settings;
    dialog
        .autosave
        .refusals()
        .filter(|(key, _)| !dialog.anchors.has(key))
        .map(|(key, reason)| refusal_line(key.to_owned(), reason, t))
        .collect()
}

fn retry_key(key: &str) -> String {
    format!("settings.retry.{key}")
}

pub(super) fn refusal(state: &State, key: &str, t: &Tokens) -> Option<El> {
    refusal_beside(state, key, super::field_key(key), t)
}

pub(super) fn refusal_beside(state: &State, key: &str, focus: String, t: &Tokens) -> Option<El> {
    state.window.settings.anchors.anchor(key, focus);
    let reason = state
        .window
        .settings
        .autosave
        .field(key)?
        .error
        .as_deref()?;
    Some(refusal_line(key.to_owned(), reason, t))
}

fn refusal_line(key: String, reason: &str, t: &Tokens) -> El {
    let retried = key.clone();
    Refusal::new(format!("settings.refusal.{key}"), reason.to_owned())
        .retry(
            Button::new("Retry")
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    autosave::commit(state, &retried, tx)
                })
                .build(t)
                .key(retry_key(&key))
                .label("Retry"),
        )
        .build(t)
}

pub(super) fn segmented(
    key: &str,
    label: &str,
    options: &'static [(&'static str, &'static str)],
    chosen: &str,
    t: &Tokens,
    choose: fn(&mut State, &'static str, &mut Tx),
) -> Control {
    Segmented::new(format!("settings.choice.{key}"), label)
        .options(options.iter().enumerate().map(|(i, &(value, name))| {
            Segment::new(format!("segment{i}"), name)
                .chosen(value == chosen)
                .on_press(move |state: &mut State, tx: &mut Tx| choose(state, value, tx))
        }))
        .build(t)
}

pub(super) fn feature_switch(
    state: &State,
    key: &'static str,
    beside: Beside,
    t: &Tokens,
) -> Control {
    let feature = feature(key);
    let on = setting::on(&state.facts.settings, key);
    switch(
        format!("settings.feature.{key}"),
        feature.name,
        on,
        beside,
        false,
        t,
        move |state: &mut State, tx: &mut Tx| {
            autosave::apply(state, key, if on { "false" } else { "true" }, tx)
        },
    )
}

pub(super) fn feature(key: &str) -> &'static attn_protocol::go_values::Feature {
    FEATURES
        .iter()
        .find(|f| f.key == key)
        .expect("a settings page names a declared feature")
}

pub(super) fn feature_note(state: &State, key: &str, t: &Tokens) -> Option<El> {
    let feature = feature(key);
    let shortcut = (key == "asks_enabled")
        .then(|| state.keymap.binding(&crate::Action::DockAsks))
        .flatten()
        .map(|binding| state.keymap.label(binding));
    let rest: Vec<&str> = [feature.note, feature.timing]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect();
    let said = |s: String| words(s, Type::Small, t.text_muted);
    let key = format!("settings.feature-note.{key}");
    match shortcut {
        Some(chord) => {
            let sentence = format!("Open it with {chord}.");
            let heard = [sentence.as_str()]
                .into_iter()
                .chain(rest.iter().copied())
                .collect::<Vec<_>>()
                .join(" ");
            Some(
                Stack::tight()
                    .key(key)
                    .label(heard)
                    .child(
                        Inline::tight()
                            .child(said("Open it with".into()).a11y_hidden())
                            .child(keycap::Keys::ledged(&[chord]).build(t).a11y_hidden()),
                    )
                    .children(
                        (!rest.is_empty()).then(|| said(rest.join(" ")).wrap().a11y_hidden()),
                    ),
            )
        }
        None if !rest.is_empty() => Some(said(rest.join(" ")).key(key).wrap()),
        None => None,
    }
}

pub(super) fn setting_switch(state: &State, key: &'static str, label: &str, t: &Tokens) -> Control {
    let on = setting::on(&crate::machine::settings(&state.facts), key);
    switch(
        format!("settings.switch.{key}"),
        label,
        on,
        Beside::Nothing,
        false,
        t,
        move |state: &mut State, tx: &mut Tx| {
            autosave::apply(state, key, if on { "false" } else { "true" }, tx)
        },
    )
}

/// Width of an inline text box + action button pair inside a setting row: wide enough for
/// `provider/model` or a path beside its button on normal screens, capped at 100% when narrow.
const ROW_TEXT_WITH_ACTION_W: f32 = 340.0;
const ROW_TEXT_W: f32 = 260.0;
const ROW_TEXT_INPUT_FLOOR: f32 = 160.0;

pub(super) fn switch_row(
    state: &State,
    row_key: impl Into<String>,
    key: &'static str,
    label: &str,
    t: &Tokens,
) -> SettingItem {
    SettingItem::new(
        row_key,
        label.to_owned(),
        setting_switch(state, key, label, t),
    )
}

pub(super) fn feature_row(state: &State, key: &'static str, t: &Tokens) -> SettingItem {
    let feature = feature(key);
    SettingItem::new(
        format!("settings.flag.{key}"),
        feature.name,
        feature_switch(state, key, Beside::Nothing, t),
    )
    .copy(feature.summary)
    .note(feature_note(state, key, t))
}

pub(super) fn choice_row(
    row_key: impl Into<String>,
    key: &str,
    title: &str,
    options: &'static [(&'static str, &'static str)],
    chosen: &str,
    t: &Tokens,
    choose: fn(&mut State, &'static str, &mut Tx),
) -> SettingItem {
    SettingItem::new(
        row_key,
        title.to_owned(),
        segmented(key, title, options, chosen, t, choose),
    )
}

pub(super) fn number_control(
    input: TextInput,
    state: FieldState,
    unit: Option<&'static str>,
    mark: Option<El>,
    t: &Tokens,
) -> El {
    Inline::loose()
        .children(mark)
        .child(El::from(number_box(input, state, t)))
        .children(unit.map(|u| words(u, Type::Small, t.text_tertiary)))
}

pub(super) fn text_control(
    input: TextInput,
    state: FieldState,
    action: Option<El>,
    mark: Option<El>,
    t: &Tokens,
) -> El {
    match action {
        Some(action) => {
            let pair = Inline::loose()
                .w(ROW_TEXT_WITH_ACTION_W)
                .max_w_frac(1.0)
                .min_w(0.0)
                .child(
                    El::from(line_box(input, state, t))
                        .grow(1.0)
                        .flex_basis(ROW_TEXT_INPUT_FLOOR)
                        .min_w(0.0),
                )
                .child(action);
            match mark {
                Some(mark) => Inline::loose().child(mark).child(pair),
                None => pair,
            }
        }
        None => Inline::loose().children(mark).child(
            El::from(line_box(input, state, t))
                .w(ROW_TEXT_W)
                .max_w_frac(1.0)
                .min_w(0.0)
                .shrink(),
        ),
    }
}

pub(super) struct NumberRow {
    key: String,
    title: String,
    placeholder: String,
    step: f64,
    unit: Option<&'static str>,
    copy: attn_ui::system::Said,
}

impl NumberRow {
    pub(super) fn new(key: impl Into<String>, title: impl Into<String>, step: f64) -> NumberRow {
        NumberRow {
            key: key.into(),
            title: title.into(),
            placeholder: String::new(),
            step,
            unit: None,
            copy: attn_ui::system::Said::default(),
        }
    }

    pub(super) fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub(super) fn unit(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }

    pub(super) fn copy(mut self, copy: impl Into<attn_ui::system::Said>) -> Self {
        self.copy = copy.into();
        self
    }

    pub(super) fn build(self, state: &State, t: &Tokens) -> SettingItem {
        let key = self.key.as_str();
        let row_key = format!("settings.row.{key}");
        let input = setting_input(state, key, &self.title, &self.placeholder)
            .trailing(setting_arrows(key, self.step, t));
        let control = number_control(
            input,
            refused(state, key),
            self.unit,
            saved_mark(state, key, t),
            t,
        );
        SettingItem::new(row_key, self.title, control)
            .copy(self.copy)
            .under(refusal(state, key, t))
    }
}

pub(super) struct TextRow {
    key: String,
    title: String,
    placeholder: String,
    action: Option<El>,
    copy: attn_ui::system::Said,
}

impl TextRow {
    pub(super) fn new(key: impl Into<String>, title: impl Into<String>) -> TextRow {
        TextRow {
            key: key.into(),
            title: title.into(),
            placeholder: String::new(),
            action: None,
            copy: attn_ui::system::Said::default(),
        }
    }

    pub(super) fn placeholder(mut self, placeholder: impl Into<String>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    pub(super) fn action(mut self, button: impl Into<El>) -> Self {
        self.action = Some(button.into());
        self
    }

    pub(super) fn copy(mut self, copy: impl Into<attn_ui::system::Said>) -> Self {
        self.copy = copy.into();
        self
    }

    pub(super) fn build(self, state: &State, t: &Tokens) -> SettingItem {
        let key = self.key.as_str();
        let row_key = format!("settings.row.{key}");
        let input = setting_input(state, key, &self.title, &self.placeholder);
        let control = text_control(
            input,
            refused(state, key),
            self.action,
            saved_mark(state, key, t),
            t,
        );
        SettingItem::new(row_key, self.title, control)
            .copy(self.copy)
            .under(refusal(state, key, t))
    }
}
