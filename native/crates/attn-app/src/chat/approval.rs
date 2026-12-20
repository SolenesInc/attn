use attn_client::Row;
use attn_protocol::ChatApproveMessage;
use attn_ui::Tokens;
use attn_ui::blocks::{DiffSign, approval_answers, approval_card};
use attn_ui::system::{Button, FieldState, Look, Size, line_box};
use rune::{El, Key, KeyEvent, TextEdit, Tx};
use rune_kit::TextInput;
use serde_json::Value;

use super::Tile;
use crate::State;
use crate::requests::Answer;

pub(super) const PLACEHOLDER: &str = "Write to refuse with a reason, or answer on the card";

#[derive(Clone, Copy)]
enum Choice {
    Now,
    Refuse,
}

impl Choice {
    fn id(self) -> &'static str {
        match self {
            Choice::Now => "now",
            Choice::Refuse => "refuse",
        }
    }
}

pub(super) fn waits(tile: &Tile) -> bool {
    !tile.waiting.is_empty()
}

/// The waiting call the keys answer: the one selected while it still waits, else
/// the oldest.
pub(super) fn selected(tile: &Tile) -> Option<&str> {
    let waiting = |key: &&str| tile.waiting.iter().any(|w| w == key);
    (tile.selected.as_deref().filter(waiting)).or_else(|| tile.waiting.first().map(String::as_str))
}

/// Whether the card keyed `key` shows it is selected: it is the selected one of two or more.
pub(super) fn shows_selection(tile: &Tile, key: &str) -> bool {
    tile.waiting.len() > 1 && selected(tile) == Some(key)
}

fn reason_key(pane: &str) -> String {
    format!("tile.{pane}.chat.reason")
}

fn tile_of<'a>(state: &'a mut State, session: &str) -> Option<&'a mut Tile> {
    state.window.desk.chats.tiles.get_mut(session)
}

/// The keys of a chat with a waiting call, outside text fields: ⏎ allows the selected call now, Esc
/// refuses it, R opens its reason line, and Tab selects the next waiting call. A card the row keys
/// stand on is the one they answer; while they stand on another row, the keys stay that row's.
pub(super) fn key(
    state: &mut State,
    (pane, session): (&str, &str),
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
        return false;
    }
    let Some(tile) = state.window.desk.chats.tiles.get(session) else {
        return false;
    };
    let on_card = tile
        .row()
        .filter(|on| tile.waiting.iter().any(|key| key == on));
    if tile.row().is_some() && on_card.is_none() {
        return false;
    }
    let Some(selected) = on_card.or_else(|| selected(tile)).map(str::to_owned) else {
        return false;
    };
    match &ev.key {
        Key::Enter if !ev.mods.shift => answer(state, session, &selected, Choice::Now, None, tx),
        Key::Escape if !ev.mods.shift => {
            answer(state, session, &selected, Choice::Refuse, None, tx)
        }
        Key::Text(typed) if typed.eq_ignore_ascii_case("r") => {
            open_reason(state, (pane, session), &selected, tx)
        }
        Key::Tab if !ev.mods.shift => step_selection(state, (pane, session), tx),
        _ => return false,
    }
    true
}

fn step_selection(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let keys = &tile.waiting;
    let at = selected(tile).and_then(|selected| keys.iter().position(|key| key == selected));
    let Some(next) = at.map(|at| keys[(at + 1) % keys.len()].clone()) else {
        return;
    };
    tile.selected = Some(next.clone());
    chats.revision += 1;
    tx.scroll_row_into_view_in(super::view_key(pane), next);
}

fn select(state: &mut State, session: &str, key: &str) {
    let chats = &mut state.window.desk.chats;
    if let Some(tile) = chats.tiles.get_mut(session) {
        tile.selected = Some(key.to_owned());
        chats.revision += 1;
    }
}

fn open_reason(state: &mut State, (pane, session): (&str, &str), key: &str, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    tile.selected = Some(key.to_owned());
    tile.reason = Some((key.to_owned(), TextEdit::default()));
    chats.revision += 1;
    tx.scroll_row_into_view_in(super::view_key(pane), key.to_owned());
    tx.focus(reason_key(pane), true);
}

fn close_reason(state: &mut State, session: &str, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    if let Some(tile) = chats.tiles.get_mut(session)
        && tile.reason.take().is_some()
    {
        chats.revision += 1;
        tx.blur();
    }
}

fn refuse_with_reason(state: &mut State, session: &str, tx: &mut Tx) {
    let Some((key, edit)) = tile_of(state, session).and_then(|tile| tile.reason.take()) else {
        return;
    };
    state.window.desk.chats.revision += 1;
    tx.blur();
    let words = Some(edit.text.trim().to_owned()).filter(|words| !words.is_empty());
    answer(state, session, &key, Choice::Refuse, words, tx);
}

/// Sends the message the person wrote while a call waits as their reason for refusing the
/// selected call: true when one waits, and so the message went as the refusal.
pub(super) fn refuse_selected(state: &mut State, session: &str, words: &str, tx: &mut Tx) -> bool {
    let selected = state
        .window
        .desk
        .chats
        .tiles
        .get(session)
        .and_then(selected);
    let Some(key) = selected.map(str::to_owned) else {
        return false;
    };
    answer(
        state,
        session,
        &key,
        Choice::Refuse,
        Some(words.to_owned()),
        tx,
    );
    true
}

fn answer(
    state: &mut State,
    session: &str,
    key: &str,
    choice: Choice,
    words: Option<String>,
    tx: &mut Tx,
) {
    let tile = state.window.desk.chats.tiles.get(session);
    let Some(call) = tile.and_then(|tile| tile.items.iter().find(|item| item.key == key)) else {
        return;
    };
    let message = ChatApproveMessage {
        request_id: state.next_request_id(),
        session_id: session.to_owned(),
        call: call.row.id().to_owned(),
        choice: choice.id().to_owned(),
        words: words.clone(),
        ..ChatApproveMessage::new()
    };
    let owner = session.to_owned();
    let then = move |state: &mut State, answer: Answer, tx: &mut Tx| {
        let Err(why) = answer.outcome() else {
            return;
        };
        if let Some(words) = words {
            super::talk::give_back_words(state, &owner, words);
        }
        state
            .window
            .notify(format!("Could not answer the call: {why}"), tx);
    };
    state.ask_as(message.request_id.clone(), &message, then, tx);
}

/// What the call it waits on asks the person, as its kind says it.
fn asks(kind: &str, name: &str) -> String {
    match kind {
        "read" => "Read a file",
        "edit" => "Edit a file",
        "execute" => "Run a command",
        "search" => "Search",
        "fetch" => "Read a web page",
        "agent" => "Start an agent",
        "plan" => "Make a plan",
        _ => return format!("Use {name}"),
    }
    .to_owned()
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or_default()
}

/// A waiting call's card, keyed by its row, with the reason line in place of its buttons while
/// `reason` holds what the person writes there.
pub(super) fn card(
    (pane, session, key): (&str, &str, &str),
    row: &Row,
    selected: bool,
    reason: Option<&TextEdit>,
    t: &Tokens,
) -> El {
    let value = row.value();
    let head = format!(
        "Needs your OK · {}",
        asks(text(value, "kind"), text(value, "name"))
    );
    let question = value
        .get("summary")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let shown = value
        .get("subject")
        .and_then(Value::as_str)
        .map(|subject| (DiffSign::Kept, subject.to_owned()))
        .into_iter()
        .chain(
            value
                .pointer("/diff/patch")
                .and_then(Value::as_str)
                .into_iter()
                .flat_map(str::lines)
                .map(|line| (super::rows::sign(line), line.to_owned())),
        )
        .collect();
    let button = |label: &'static str, cap: &'static str, look: Look, part: &str| {
        Button::new(label)
            .look(look)
            .size(Size::Compact)
            .keycap(cap)
            .build(t)
            .key(format!("tile.{pane}.chat.card.{part}"))
    };
    let (s, k) = (session.to_owned(), key.to_owned());
    let foot = match reason {
        None => {
            let (now_s, now_k, refuse_s, refuse_k, why) = (
                s.clone(),
                k.clone(),
                s.clone(),
                k.clone(),
                (pane.to_owned(), s.clone(), k.clone()),
            );
            vec![approval_answers(vec![
                El::from(button("Now", "↩", Look::Primary, "now")).on_press_tx(
                    move |state: &mut State, tx: &mut Tx| {
                        answer(state, &now_s, &now_k, Choice::Now, None, tx)
                    },
                ),
                El::from(button("Refuse", "Esc", Look::Plain, "refuse")).on_press_tx(
                    move |state: &mut State, tx: &mut Tx| {
                        answer(state, &refuse_s, &refuse_k, Choice::Refuse, None, tx)
                    },
                ),
                El::from(button("Refuse with a reason…", "R", Look::Plain, "reason")).on_press_tx(
                    move |state: &mut State, tx: &mut Tx| {
                        open_reason(state, (&why.0, &why.1), &why.2, tx)
                    },
                ),
            ])]
        }
        Some(edit) => {
            let (edit_s, submit_s, key_s, refuse_s, back_s) =
                (s.clone(), s.clone(), s.clone(), s.clone(), s.clone());
            let input = TextInput::new(edit)
                .key(reason_key(pane))
                .label("Why you refuse")
                .placeholder("Why? The agent reads this. ↩ refuses, Esc goes back")
                .on_edit(move |state: &mut State| {
                    &mut tile_of(state, &edit_s)
                        .and_then(|tile| tile.reason.as_mut())
                        .expect("the reason line is open")
                        .1
                })
                .on_change(|state: &mut State, _: &mut Tx| state.window.desk.chats.revision += 1)
                .on_submit(move |state: &mut State, tx: &mut Tx| {
                    refuse_with_reason(state, &submit_s, tx)
                })
                .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
                    let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift);
                    if plain && ev.key == Key::Escape {
                        close_reason(state, &key_s, tx);
                        return true;
                    }
                    false
                });
            vec![
                El::from(line_box(input, FieldState::Ready, t)).w_full(),
                approval_answers(vec![
                    El::from(button("Refuse", "↩", Look::Primary, "refuse")).on_press_tx(
                        move |state: &mut State, tx: &mut Tx| {
                            refuse_with_reason(state, &refuse_s, tx)
                        },
                    ),
                    El::from(button("Back", "Esc", Look::Plain, "back")).on_press_tx(
                        move |state: &mut State, tx: &mut Tx| close_reason(state, &back_s, tx),
                    ),
                ]),
            ]
        }
    };
    let (select_s, select_k) = (s, k);
    let why = (value.pointer("/approval/reason").and_then(Value::as_str))
        .filter(|why| !why.is_empty())
        .map(str::to_owned);
    approval_card(head, question, (shown, why), foot, selected, t)
        .key(format!("tile.{pane}.chat.card.{}", row.id()))
        .role("group")
        .label("Needs your OK")
        .on_press(move |state: &mut State| select(state, &select_s, &select_k))
}

/// How the person answered a call that asked first, as its row says it.
pub(super) fn answered(value: &Value) -> Option<&'static str> {
    let approval = value.get("approval")?;
    Some(match text(approval, "state") {
        "allowed" => "you allowed it once",
        "refused" => "you refused it",
        "cancelled" => "not answered: the run stopped",
        _ => return None,
    })
}

/// What a call that never ran because no one allowed it says it did not do.
pub(super) fn held_back(value: &Value) -> Option<String> {
    if !matches!(
        value.pointer("/approval/state").and_then(Value::as_str),
        Some("refused" | "cancelled")
    ) {
        return None;
    }
    Some(match text(value, "kind") {
        "read" => "Did not read".to_owned(),
        "edit" => "Did not edit".to_owned(),
        "execute" => "Did not run".to_owned(),
        "search" => "Did not search".to_owned(),
        "fetch" => "Did not fetch".to_owned(),
        "agent" => "Did not start an agent".to_owned(),
        "plan" => "Did not plan".to_owned(),
        _ => format!("Did not use {}", text(value, "name")),
    })
}

/// The words the person refused a call with.
pub(super) fn refused_with(value: &Value) -> Option<&str> {
    value
        .pointer("/approval/words")
        .and_then(Value::as_str)
        .filter(|words| !words.is_empty())
}
