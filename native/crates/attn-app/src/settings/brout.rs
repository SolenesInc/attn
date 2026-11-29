//! The brout row under the attention supervisor in Settings → Experimental: the TypeSafe key
//! the home keeps, where it keeps it, and whether this machine serves brout's API. The app sees
//! the key only while the person types it, and lets go of it once the set is sent.

use std::collections::BTreeMap;

use attn_protocol::SetSettingMessage;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Facts, Field, Inline, Refusal};
use attn_ui::system::{Button, FieldState, line_box};
use rune::{El, TextEdit, Tx};
use rune_kit::TextInput;

use super::autosave::Cause;
use crate::State;

const KEY: &str = "brout.typesafe_key";
pub(crate) const STATE: &str = "brout.state";
const SAVE: &str = "settings.brout.save";
const CLEAR: &str = "settings.brout.clear";
const REFUSAL: &str = "settings.brout.refusal";

#[derive(Default)]
pub(crate) struct Brout {
    draft: TextEdit,
    sending: Option<Sending>,
    refusal: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sending {
    Key,
    Clear,
}

/// Where the home keeps the key, as the settings payload says it.
enum Stored {
    Nowhere,
    Keychain,
    Database,
    Somewhere,
}

impl Stored {
    fn of(settings: &BTreeMap<String, String>) -> Stored {
        match settings.get(KEY).map(String::as_str) {
            None | Some("") => Stored::Nowhere,
            Some("set (keychain)") => Stored::Keychain,
            Some("set (attn database)") => Stored::Database,
            Some(_) => Stored::Somewhere,
        }
    }
}

fn row(state: &mut State) -> &mut Brout {
    &mut state.window.settings.brout
}

/// Lets go of a key typed and never saved, and of a refusal the page no longer shows.
pub(super) fn forget(state: &mut State) {
    let brout = row(state);
    brout.draft = TextEdit::default();
    brout.refusal = None;
}

fn save(state: &mut State, tx: &mut Tx) {
    if row(state).sending.is_some() {
        return;
    }
    let key = std::mem::take(&mut row(state).draft).text.trim().to_owned();
    if key.is_empty() {
        return;
    }
    send(state, key, Sending::Key, Cause::here(tx), tx);
}

fn clear(state: &mut State, tx: &mut Tx) {
    send(
        state,
        String::new(),
        Sending::Clear,
        Cause::at(CLEAR, tx),
        tx,
    );
}

fn send(state: &mut State, value: String, sending: Sending, cause: Cause, tx: &mut Tx) {
    let id = state.next_request_id();
    let command = SetSettingMessage {
        key: KEY.to_owned(),
        value,
        request_id: Some(id.clone()),
        ..SetSettingMessage::new()
    };
    let brout = row(state);
    brout.sending = Some(sending);
    brout.refusal = None;
    tx.instant();
    state.ask_on(
        crate::machine::reach(&state.facts, KEY),
        id,
        &command,
        move |state, answer, tx| {
            let brout = row(state);
            brout.sending = None;
            brout.refusal = answer.outcome().err();
            tx.instant();
            if brout.refusal.is_some() {
                cause.show(REFUSAL.to_owned(), tx);
            }
        },
        tx,
    );
}

/// The key's field with Save and Clear, then where the home keeps the key and whether this
/// machine serves brout's API.
pub(super) fn blocks(state: &State, t: &Tokens) -> Vec<Block> {
    let brout = &state.window.settings.brout;
    let settings = crate::machine::settings(&state.facts);
    let stored = Stored::of(&settings);
    let input_key = super::field_key(KEY);
    let placeholder = match stored {
        Stored::Nowhere => "Paste your TypeSafe key",
        _ => "Paste a key to replace the one set",
    };
    let input = TextInput::new(&brout.draft)
        .secure()
        .key(input_key.clone())
        .label("TypeSafe key")
        .placeholder(placeholder)
        .on_edit(|state: &mut State| &mut row(state).draft)
        .on_submit(save);
    let field = Field::new(input_key, "TypeSafe key")
        .control(line_box(
            input,
            FieldState::failed_if(brout.refusal.is_some()),
            t,
        ))
        .action(buttons(brout, &stored, t))
        .refusal(
            brout
                .refusal
                .as_ref()
                .map(|why| Refusal::new(REFUSAL, why.clone()).build(t)),
        )
        .hint(
            "Saving sends TypeSafe one test request. While the supervisor is on, attn then sends \
             TypeSafe what it knows of each agent the supervisor judges, with the end of its last \
             message.",
        )
        .build(t);
    let home = crate::machine::Machines::of(&state.facts).home_place();
    let kept = match (brout.sending, stored) {
        (Some(Sending::Key), _) => "Checking the key with TypeSafe…".to_owned(),
        (Some(Sending::Clear), _) => "Clearing…".to_owned(),
        (None, Stored::Nowhere) => "Not set".to_owned(),
        (None, Stored::Keychain) => format!("Set, in the keychain on {home}"),
        (None, Stored::Database) => format!("Set, in attn's database on {home}"),
        (None, Stored::Somewhere) => "Set".to_owned(),
    };
    let mut facts = Facts::new("settings.brout").fact("settings.brout.stored", "Key", kept);
    if let Some(serving) = settings.get(STATE).filter(|s| !s.is_empty()) {
        facts = facts.code(
            "settings.brout.state",
            "brout's API on this machine",
            serving.clone(),
        );
    }
    vec![field, facts.build(t)]
}

fn buttons(brout: &Brout, stored: &Stored, t: &Tokens) -> El {
    let busy = brout.sending.is_some();
    let save = Button::new("Save")
        .disabled(busy || brout.draft.text.trim().is_empty())
        .on_press_tx(save)
        .build(t)
        .key(SAVE);
    let clear = (!matches!(stored, Stored::Nowhere)).then(|| {
        El::from(
            Button::new("Clear")
                .disabled(busy)
                .on_press_tx(clear)
                .build(t)
                .key(CLEAR),
        )
    });
    Inline::tight().child(El::from(save)).children(clear)
}
