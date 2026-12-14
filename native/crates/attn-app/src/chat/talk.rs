//! What the person says to a chat from its tile: words from the composer, which the tile sends
//! again under their request until the daemon answers them; stop and continue; and the model and
//! effort the chat asks next.
use attn_client::{Chat, RowKind};
use attn_protocol::{
    ChatContinueMessage, ChatModelMessage, ChatResultMessage, ChatSendMessage, ChatStopMessage,
};
use attn_ui::Tokens;
use attn_ui::blocks::{
    Block, Popover, chat_composer, chat_dock, chat_field, chat_footer, chat_queue_tray,
    chat_stash_drawer, chat_stash_row, chat_stash_shoulder,
};
use attn_ui::system::{Button, FieldState, ListRow, Look, Size, Type, keys_hint, line_box, words};
use rune::{El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col};
use rune_kit::{Placement, ScrollBar, TextInput};
use serde_json::Value;

use super::Tiles;
use crate::State;
use crate::requests::{Answer, Refused};
use crate::settings::route::ChipWords;
use crate::settings::{Route, RouteHarness, RouteTarget, Rules};

const STOP_CLICK_GUARD_MS: i64 = 500;
const MAX_STASH: usize = 32;
const MAX_HISTORY: usize = 200;
const STASH_SNIPPET_CHARS: usize = 90;

const CONTINUE_CHORD: &str = "mod+enter";
const MODEL_CHORD: &str = "mod+shift+m";
const EFFORT_CHORD: &str = "mod+alt+f";
const STASH_CHORD: &str = "mod+s";
const DETAIL_CHORD: &str = "mod+alt+v";
const DELETE_STASH_CHORD: &str = "mod+backspace";

#[derive(Clone)]
pub(super) struct StashEntry {
    pub(super) id: u64,
    pub(super) text: String,
}

pub(super) struct StashMenu {
    pub(super) session: String,
    pub(super) pane: String,
    pub(super) highlighted: usize,
    pub(super) return_focus: Option<String>,
}

#[derive(Clone)]
pub(super) struct HistoryNav {
    index: usize,
    saved_draft: String,
    loaded: String,
}

pub(super) struct HistoryPopover {
    pub(super) session: String,
    pub(super) pane: String,
    pub(super) query: TextEdit,
    pub(super) highlighted: usize,
}

#[derive(Default)]
pub(super) struct Talk {
    pub(super) draft: TextEdit,
    unanswered: Vec<Said>,
    stops: Vec<String>,
    pub(super) writing: bool,
    /// The model picker opened on the provider's setup as the new chat opened, once.
    set_up_on_open: bool,
    stop_pending: bool,
    stop_guard_until_ms: Option<i64>,
    history: Vec<String>,
    pub(super) history_nav: Option<HistoryNav>,
}

struct Said {
    request: String,
    text: String,
    sent: bool,
}

pub(super) fn composer_key(pane: &str) -> String {
    format!("tile.{pane}.chat.composer")
}

fn stash_menu_key(pane: &str) -> String {
    format!("tile.{pane}.chat.stash_menu")
}

fn history_filter_key(pane: &str) -> String {
    format!("tile.{pane}.chat.history.filter")
}

fn status(chat: &Chat) -> Option<&str> {
    chat.state()?.get("status")?.as_str()
}

pub(super) fn working(chat: &Chat) -> bool {
    status(chat) == Some("working")
}

pub(super) fn idle(chat: &Chat) -> bool {
    status(chat) == Some("idle")
}

/// Whether the chat's last run ended with no answer, so it can run again from there.
fn ended_unanswered(chat: &Chat) -> bool {
    idle(chat)
        && chat
            .rows()
            .next_back()
            .is_some_and(|row| row.kind() == Some(RowKind::End))
}

fn talk_of<'a>(state: &'a mut State, session: &str) -> &'a mut Talk {
    state
        .window
        .desk
        .chats
        .talks
        .entry(session.to_owned())
        .or_default()
}

fn changed(state: &mut State) {
    state.window.desk.chats.revision += 1;
}

fn record_history(talk: &mut Talk, text: &str) {
    if talk.history.last().map(String::as_str) == Some(text) {
        return;
    }
    talk.history.push(text.to_owned());
    if talk.history.len() > MAX_HISTORY {
        let excess = talk.history.len() - MAX_HISTORY;
        talk.history.drain(0..excess);
    }
}

fn all_history(chat: Option<&Chat>, talk: &Talk) -> Vec<String> {
    let mut entries: Vec<String> = Vec::new();
    if let Some(chat) = chat {
        for row in chat.rows() {
            if row.kind() == Some(RowKind::User)
                && let Some(text) = row.value().get("text").and_then(Value::as_str)
            {
                let trimmed = text.trim();
                if !trimmed.is_empty() && entries.last().map(String::as_str) != Some(trimmed) {
                    entries.push(trimmed.to_owned());
                }
            }
        }
    }
    let overlap = (1..=talk.history.len())
        .rev()
        .find(|&k| {
            entries.len() >= k
                && entries[entries.len() - k..]
                    .iter()
                    .zip(&talk.history[..k])
                    .all(|(a, b)| a == b)
        })
        .unwrap_or(0);
    for item in &talk.history[overlap..] {
        if entries.last().map(String::as_str) != Some(item.as_str()) {
            entries.push(item.clone());
        }
    }
    entries
}

/// Sends what the composer holds to the chat of `session`: the chat takes it as its next
/// message, or into the run that works. While the chat's provider needs setup, the model picker
/// opens on it and the words wait in the composer.
pub(super) fn send(state: &mut State, session: &str, tx: &mut Tx) {
    if set_up(state, session, tx) {
        return;
    }
    let text = talk_of(state, session).draft.text.trim().to_owned();
    if text.is_empty() {
        return;
    }
    let request = state.next_request_id();
    super::arm_new_turn_anchor(state, session);
    let talk = talk_of(state, session);
    record_history(talk, &text);
    talk.history_nav = None;
    talk.draft.clear();
    talk.unanswered.push(Said {
        request: request.clone(),
        text,
        sent: false,
    });
    changed(state);
    deliver(state, session, &request, tx);
    state.tick(tx);
}

fn send_click(state: &mut State, session: &str, tx: &mut Tx) {
    if stop_guarded(state, session) {
        return;
    }
    send(state, session, tx);
}

fn continue_click(state: &mut State, session: &str, tx: &mut Tx) {
    if stop_guarded(state, session) {
        return;
    }
    continue_run(state, session, tx);
}

fn stop_guarded(state: &State, session: &str) -> bool {
    let now_ms = state.wall_ms();
    state
        .window
        .desk
        .chats
        .talks
        .get(session)
        .and_then(|talk| talk.stop_guard_until_ms)
        .is_some_and(|until| now_ms < until)
}

fn deliver(state: &mut State, session: &str, request: &str, tx: &mut Tx) {
    let Some(text) = talk_of(state, session)
        .unanswered
        .iter()
        .find(|said| said.request == request)
        .map(|said| said.text.clone())
    else {
        return;
    };
    let then = {
        let (session, request) = (session.to_owned(), request.to_owned());
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            answered(state, &session, &request, answer, tx)
        }
    };
    let message = ChatSendMessage {
        request_id: request.to_owned(),
        session_id: session.to_owned(),
        text,
        ..ChatSendMessage::new()
    };
    let sent = state.ask_as(request.to_owned(), &message, then, tx);
    if let Some(said) = talk_of(state, session)
        .unanswered
        .iter_mut()
        .find(|said| said.request == request)
    {
        said.sent = sent;
    }
}

fn answered(state: &mut State, session: &str, request: &str, answer: Answer, tx: &mut Tx) {
    let talk = talk_of(state, session);
    let Some(at) = talk
        .unanswered
        .iter()
        .position(|said| said.request == request)
    else {
        return;
    };
    let reply = match answer {
        Answer::NotSent | Answer::Dropped => {
            talk.unanswered[at].sent = false;
            return;
        }
        Answer::Reply(reply) => reply,
    };
    let said = talk.unanswered.remove(at);
    let refused = match reply.parse::<ChatResultMessage>() {
        Some(result) if result.success => None,
        Some(result) => Some(result.error.unwrap_or_else(|| "the chat refused it".into())),
        None => Some(format!("{} failed", reply.event)),
    };
    let Some(why) = refused else {
        return changed(state);
    };
    give_back(&mut talk.draft, [said.text]);
    super::cancel_pending_anchor(state, session);
    changed(state);
    (state.window).notify(format!("Could not send to the chat: {why}"), tx);
}

pub(super) fn stop(state: &mut State, session: &str, tx: &mut Tx) {
    let request = state.next_request_id();
    let talk = talk_of(state, session);
    talk.stops.push(request.clone());
    talk.stop_pending = true;
    changed(state);
    let message = ChatStopMessage {
        request_id: request.clone(),
        session_id: session.to_owned(),
        ..ChatStopMessage::new()
    };
    state.act_as(
        request,
        &message,
        Refused::Prefixed("Could not stop the chat"),
        |_, _, _| {},
        tx,
    );
}

fn taken_back(chat: &Chat, stops: &[String]) -> Vec<(String, Vec<String>)> {
    let author = |value: &Value| value.get("author")?.get("id")?.as_str().map(str::to_owned);
    chat.rows()
        .filter(|row| row.kind() == Some(RowKind::Notice))
        .filter_map(|row| {
            let row = row.value();
            let request = row.get("requestId")?.as_str()?;
            if row.get("event")?.as_str()? != "interrupted" || !stops.iter().any(|s| s == request) {
                return None;
            }
            let stopper = author(row);
            let words = row
                .get("withdrawn")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|input| author(input) == stopper)
                .filter_map(|input| input.get("text")?.as_str().map(str::to_owned))
                .collect();
            Some((request.to_owned(), words))
        })
        .collect()
}

fn give_back_stopped(state: &mut State, session: &str) {
    let taken = match (
        state.facts.chats.get(session),
        state.window.desk.chats.talks.get(session),
    ) {
        (Some(chat), Some(talk)) if !talk.stops.is_empty() => taken_back(chat, &talk.stops),
        _ => return,
    };
    if taken.is_empty() {
        return;
    }
    let talk = talk_of(state, session);
    for (request, words) in taken {
        talk.stops.retain(|stop| *stop != request);
        if !words.is_empty() {
            give_back(&mut talk.draft, words);
        }
    }
    changed(state);
}

fn give_back(draft: &mut TextEdit, words: impl IntoIterator<Item = String>) {
    let typed = draft.text.trim().to_owned();
    let words = words
        .into_iter()
        .chain((!typed.is_empty()).then_some(typed));
    draft.replace_text(words.collect::<Vec<_>>().join("\n\n"));
}

/// Opens the model picker of the chat of `session` on its provider's setup, while the provider
/// needs it; whether it does.
fn set_up(state: &mut State, session: &str, tx: &mut Tx) -> bool {
    if !crate::accounts::waits(state, session) {
        return false;
    }
    let provider = crate::accounts::of_chat(state, session).map(|p| p.id);
    let composer = (crate::desktop::terminal_panes(&state.facts, &state.window).into_iter())
        .find(|pane| pane.is_chat() && pane.session_id == session)
        .map(|pane| composer_key(&pane.pane_id));
    if let Some(provider) = provider
        && state.window.settings.route_picker.is_none()
    {
        let target = model_target(session);
        crate::settings::open_route_picker_on(state, target, &provider, composer, tx);
    }
    true
}

/// Opens the model picker on the provider's setup as a new chat whose provider is not ready
/// opens in front of the person.
pub(super) fn set_up_new_chat(state: &mut State, session: &str, tx: &mut Tx) {
    let new = (state.facts.chats.get(session)).is_some_and(|chat| {
        (chat.rows()).all(|row| row.kind() == Some(attn_client::chat::RowKind::Notice))
    });
    let asked = talk_of(state, session).set_up_on_open;
    if !new || asked || !crate::accounts::waits(state, session) {
        return;
    }
    talk_of(state, session).set_up_on_open = true;
    set_up(state, session, tx);
}

fn continue_run(state: &mut State, session: &str, tx: &mut Tx) {
    if set_up(state, session, tx) {
        return;
    }
    let session = session.to_owned();
    state.act(
        |request_id| ChatContinueMessage {
            request_id,
            session_id: session,
            ..ChatContinueMessage::new()
        },
        Refused::Prefixed("Could not continue the chat"),
        |_, _, _| {},
        tx,
    );
}

pub(super) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    let tiles_show =
        state.window.tile.is_some() || state.window.view == crate::shell::View::Desktop;
    if state.hidden || !tiles_show {
        return None;
    }
    state
        .window
        .desk
        .chats
        .tiles
        .keys()
        .filter_map(|session| state.window.desk.chats.talks.get(session))
        .filter_map(|talk| talk.stop_guard_until_ms.filter(|&until| until > now_ms))
        .min()
}

pub(super) fn follow_clock(state: &mut State, now_ms: i64) -> bool {
    let mut any = false;
    let sessions: Vec<String> = state.window.desk.chats.tiles.keys().cloned().collect();
    for session in sessions {
        let Some(talk) = state.window.desk.chats.talks.get_mut(&session) else {
            continue;
        };
        if talk
            .stop_guard_until_ms
            .is_some_and(|until| now_ms >= until)
        {
            talk.stop_guard_until_ms = None;
            any = true;
        }
    }
    if any {
        changed(state);
    }
    any
}

/// Sends again, under their own requests, the words that left while the app could not reach the
/// daemon or whose answer a lost connection took.
pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    let now_ms = state.wall_ms();
    state.window.now_ms = now_ms;
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let sessions: Vec<String> = state.window.desk.chats.talks.keys().cloned().collect();
    for session in sessions {
        give_back_stopped(state, &session);
        let is_working = state
            .facts
            .chats
            .get(&session)
            .is_some_and(|chat| working(chat));
        let talk = talk_of(state, &session);
        let revision_bump = if talk.stop_pending && !is_working {
            talk.stop_pending = false;
            talk.stop_guard_until_ms = Some(now_ms + STOP_CLICK_GUARD_MS);
            true
        } else if is_working && talk.stop_guard_until_ms.is_some() {
            talk.stop_guard_until_ms = None;
            true
        } else {
            false
        };
        if revision_bump {
            changed(state);
        }
        if !connected {
            continue;
        }
        let waiting: Vec<String> = talk_of(state, &session)
            .unanswered
            .iter()
            .filter(|said| !said.sent)
            .map(|said| said.request.clone())
            .collect();
        for request in waiting {
            deliver(state, &session, &request, tx);
        }
    }
}

fn inbox_items(chat: &Chat) -> Vec<String> {
    let inbox = chat.state().and_then(|s| s.get("inbox")?.as_array());
    (inbox.into_iter().flatten())
        .filter_map(|item| item.get("text")?.as_str().map(one_line))
        .collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn stash_snippet(text: &str) -> String {
    let compact = one_line(text);
    if compact.chars().count() <= STASH_SNIPPET_CHARS {
        compact
    } else {
        let head: String = compact.chars().take(STASH_SNIPPET_CHARS).collect();
        format!("{}…", head.trim_end())
    }
}

/// What the person writes with, under a chat's rows: stash, queued messages, the composer and
/// what it can do now.
pub(super) fn dock(
    (pane, session): (&str, &str),
    chat: &Chat,
    talk: &Talk,
    tiles: &Tiles,
    chip: Option<&ChipWords>,
    t: &Tokens,
) -> El {
    let stash_count = tiles.stash.len();
    let stash_menu_open = tiles
        .stash_menu
        .as_ref()
        .filter(|m| m.pane == pane && m.session == session);
    let shoulder = (stash_count > 0 && stash_menu_open.is_none()).then(|| {
        let (pane_owned, session_owned) = (pane.to_owned(), session.to_owned());
        let label = format!("Stash · {stash_count}");
        let badge = El::from(
            Button::new(label)
                .look(Look::Quiet)
                .size(Size::Compact)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    toggle_stash_menu_from_badge(state, &pane_owned, &session_owned, tx)
                })
                .build(t),
        )
        .key(format!("tile.{pane}.chat.stash_badge"));
        chat_stash_shoulder(badge)
    });
    let stash_drawer =
        stash_menu_open.map(|menu| stash_menu_view(pane, session, menu, &tiles.stash, t));
    let queued = inbox_items(chat);
    let queue_tray = (!queued.is_empty()).then(|| {
        let items = queued
            .into_iter()
            .enumerate()
            .map(|(i, text)| (format!("tile.{pane}.chat.queue_tray.{i}"), text))
            .collect();
        chat_queue_tray(format!("tile.{pane}.chat.queue_tray"), items, t)
    });
    let parts = shoulder
        .into_iter()
        .chain(stash_drawer)
        .chain(queue_tray)
        .chain([
            chat_composer(field(pane, session, talk, t), t)
                .key(format!("tile.{pane}.chat.composer.frame")),
            footer(pane, session, chat, chip, t),
        ])
        .collect();
    chat_dock(format!("tile.{pane}.chat.dock"), parts, t)
}

fn stash_menu_view(
    pane: &str,
    session: &str,
    menu: &StashMenu,
    entries: &[StashEntry],
    t: &Tokens,
) -> El {
    let highlighted = menu.highlighted.min(entries.len().saturating_sub(1));
    let rows: Vec<El> = entries
        .iter()
        .enumerate()
        .map(|(i, entry)| {
            let entry_id = entry.id;
            let (pane_r, session_r) = (pane.to_owned(), session.to_owned());
            let (pane_d, session_d) = (pane.to_owned(), session.to_owned());
            let delete = El::from(
                Button::new("×")
                    .look(Look::Quiet)
                    .size(Size::Compact)
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        delete_stash_by_id(state, &pane_d, &session_d, entry_id, tx)
                    })
                    .build(t),
            )
            .key(format!("tile.{pane}.chat.stash_menu.delete.{i}"))
            .label("Delete stashed prompt");
            chat_stash_row(
                format!("tile.{pane}.chat.stash_menu.item.{i}"),
                stash_snippet(&entry.text),
                i == highlighted,
                delete,
                t,
            )
            .role("option")
            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                restore_stash_by_id(state, &pane_r, &session_r, entry_id, tx)
            })
        })
        .collect();
    let delete_label = chord_label(DELETE_STASH_CHORD);
    let hint = keys_hint(
        ["↑↓", "↩", delete_label.as_str(), "esc"],
        "restore · delete",
        t,
    );
    let (pane_k, session_k) = (pane.to_owned(), session.to_owned());
    chat_stash_drawer(stash_menu_key(pane), entries.len(), rows, hint, t)
        .role("listbox")
        .label("Stashed prompts")
        .focusable(true)
        .on_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            stash_menu_key_event(state, &pane_k, &session_k, ev, tx)
        })
}

fn stash_menu_key_event(
    state: &mut State,
    pane: &str,
    session: &str,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    if chord(STASH_CHORD).matches(ev) {
        close_stash_menu(state, tx);
        return true;
    }
    if chord(DELETE_STASH_CHORD).matches(ev) {
        let entry_id = {
            let chats = &state.window.desk.chats;
            chats
                .stash_menu
                .as_ref()
                .and_then(|m| chats.stash.get(m.highlighted))
                .map(|e| e.id)
        };
        if let Some(id) = entry_id {
            delete_stash_by_id(state, pane, session, id, tx);
        }
        return true;
    }
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    match ev.key {
        Key::Escape => {
            close_stash_menu(state, tx);
            true
        }
        Key::Up => {
            step_stash_highlight(state, -1);
            true
        }
        Key::Down => {
            step_stash_highlight(state, 1);
            true
        }
        Key::Enter => {
            let entry_id = {
                let chats = &state.window.desk.chats;
                chats
                    .stash_menu
                    .as_ref()
                    .and_then(|m| chats.stash.get(m.highlighted))
                    .map(|e| e.id)
            };
            if let Some(id) = entry_id {
                restore_stash_by_id(state, pane, session, id, tx);
            }
            true
        }
        _ => false,
    }
}

fn step_stash_highlight(state: &mut State, delta: isize) {
    let chats = &mut state.window.desk.chats;
    let len = chats.stash.len();
    let Some(menu) = chats.stash_menu.as_mut() else {
        return;
    };
    if len == 0 {
        return;
    }
    let next = (menu.highlighted as isize + delta).rem_euclid(len as isize) as usize;
    menu.highlighted = next;
    chats.revision += 1;
}

fn close_stash_menu(state: &mut State, tx: &mut Tx) {
    let Some(menu) = state.window.desk.chats.stash_menu.take() else {
        return;
    };
    changed(state);
    match menu.return_focus {
        Some(key) => tx.focus(key, false),
        None => tx.blur(),
    }
}

fn toggle_stash_menu_from_badge(state: &mut State, pane: &str, session: &str, tx: &mut Tx) {
    let same = state
        .window
        .desk
        .chats
        .stash_menu
        .as_ref()
        .is_some_and(|m| m.pane == pane && m.session == session);
    if same {
        close_stash_menu(state, tx);
        return;
    }
    if state.window.desk.chats.stash.is_empty() {
        return;
    }
    let return_focus = tx.focused().map(str::to_owned);
    state.window.desk.chats.stash_menu = Some(StashMenu {
        session: session.to_owned(),
        pane: pane.to_owned(),
        highlighted: 0,
        return_focus,
    });
    changed(state);
    tx.focus(stash_menu_key(pane), true);
}

fn restore_stash_by_id(state: &mut State, pane: &str, session: &str, entry_id: u64, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(pos) = chats.stash.iter().position(|e| e.id == entry_id) else {
        return;
    };
    let entry = chats.stash.remove(pos);
    chats.stash_menu = None;
    let talk = chats.talks.entry(session.to_owned()).or_default();
    let current = talk.draft.text.trim_end().to_owned();
    let next = if current.is_empty() {
        entry.text
    } else {
        format!("{current}\n\n{}", entry.text)
    };
    talk.draft.replace_text(next);
    talk.history_nav = None;
    talk.writing = false;
    chats.revision += 1;
    tx.focus(composer_key(pane), false);
}

fn delete_stash_by_id(state: &mut State, pane: &str, _session: &str, entry_id: u64, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(pos) = chats.stash.iter().position(|e| e.id == entry_id) else {
        return;
    };
    chats.stash.remove(pos);
    let remaining = chats.stash.len();
    if remaining == 0 {
        chats.stash_menu = None;
        chats.revision += 1;
        tx.focus(composer_key(pane), false);
        return;
    }
    if let Some(menu) = chats.stash_menu.as_mut() {
        menu.highlighted = menu.highlighted.min(remaining - 1);
    }
    chats.revision += 1;
    tx.focus(stash_menu_key(pane), false);
}

fn smart_stash(state: &mut State, pane: &str, session: &str, tx: &mut Tx) {
    let menu_open = state
        .window
        .desk
        .chats
        .stash_menu
        .as_ref()
        .is_some_and(|m| m.pane == pane && m.session == session);
    if menu_open {
        close_stash_menu(state, tx);
        return;
    }
    let draft_text = talk_of(state, session).draft.text.trim_end().to_owned();
    if !draft_text.is_empty() {
        if state.window.desk.chats.stash.len() >= MAX_STASH {
            state
                .window
                .notify(format!("Stash is full ({MAX_STASH} prompts)."), tx);
            return;
        }
        let chats = &mut state.window.desk.chats;
        chats.next_stash_id += 1;
        let id = chats.next_stash_id;
        chats.stash.insert(
            0,
            StashEntry {
                id,
                text: draft_text,
            },
        );
        let talk = chats.talks.entry(session.to_owned()).or_default();
        talk.draft.clear();
        talk.history_nav = None;
        chats.revision += 1;
        return;
    }
    let count = state.window.desk.chats.stash.len();
    match count {
        0 => {}
        1 => {
            let entry_id = state.window.desk.chats.stash[0].id;
            restore_stash_by_id(state, pane, session, entry_id, tx);
        }
        _ => {
            let return_focus = tx.focused().map(str::to_owned);
            state.window.desk.chats.stash_menu = Some(StashMenu {
                session: session.to_owned(),
                pane: pane.to_owned(),
                highlighted: 0,
                return_focus,
            });
            changed(state);
            tx.focus(stash_menu_key(pane), true);
        }
    }
}

fn field(pane: &str, session: &str, talk: &Talk, t: &Tokens) -> El {
    let (edited, typed, left, focused_s, keyed) = (
        session.to_owned(),
        session.to_owned(),
        session.to_owned(),
        session.to_owned(),
        session.to_owned(),
    );
    let pane_focus = pane.to_owned();
    let pane = pane.to_owned();
    chat_field(&talk.draft, "Message the chat", t)
        .key(composer_key(&pane))
        .label("Message")
        .return_breaks_line()
        .on_edit(move |state: &mut State| &mut talk_of(state, &edited).draft)
        .on_input_change(move |state: &mut State, _: &mut Tx| {
            talk_of(state, &typed).history_nav = None;
            changed(state);
        })
        .on_focus_lost(move |state: &mut State, _: &mut Tx| {
            talk_of(state, &left).draft.focused = false
        })
        .on_focus_change(move |state: &mut State, gained, tx: &mut Tx| {
            if gained {
                let closed_stash = state
                    .window
                    .desk
                    .chats
                    .stash_menu
                    .as_ref()
                    .is_some_and(|m| m.pane == pane_focus && m.session == focused_s);
                if closed_stash {
                    state.window.desk.chats.stash_menu = None;
                }
                talk_of(state, &focused_s).writing = false;
                if closed_stash {
                    changed(state);
                } else {
                    tx.live_only();
                }
            } else {
                tx.live_only();
            }
        })
        .on_input_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            composer_keys(state, (&pane, &keyed), ev, tx)
        })
}

pub(super) fn chord(spec: &str) -> rune::Chord {
    rune::Chord::parse(spec).expect("a chat chord parses")
}

fn chord_label(spec: &str) -> String {
    chord(spec).label_on(rune::KeyPlatform::current())
}

/// The chat's chords, from its composer or while it holds the keyboard.
pub(super) fn chords(
    state: &mut State,
    pane: &str,
    session: &str,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    let Some(chat) = state.facts.chats.get(session) else {
        return false;
    };
    if chord(STASH_CHORD).matches(ev) {
        smart_stash(state, pane, session, tx);
        return true;
    }
    if chord(DETAIL_CHORD).matches(ev) {
        super::cycle_detail_preset(state, session);
        return true;
    }
    if chord(MODEL_CHORD).matches(ev) && super::state_line::names_a_model(chat) {
        crate::settings::open_route_picker(state, model_target(session), composer_key(pane), tx);
        return true;
    }
    if chord(EFFORT_CHORD).matches(ev) && super::state_line::names_a_model(chat) {
        crate::settings::open_route_picker_effort(
            state,
            model_target(session),
            composer_key(pane),
            tx,
        );
        return true;
    }
    if chord(CONTINUE_CHORD).matches(ev) && ended_unanswered(chat) {
        continue_run(state, session, tx);
        return true;
    }
    false
}

fn at_top_edge(draft: &TextEdit) -> bool {
    draft.anchor == draft.focus && !draft.text[..draft.focus.min(draft.text.len())].contains('\n')
}

fn at_bottom_edge(draft: &TextEdit) -> bool {
    draft.anchor == draft.focus && !draft.text[draft.focus.min(draft.text.len())..].contains('\n')
}

fn step_history(state: &mut State, session: &str, up: bool) -> bool {
    let entries = all_history(
        state.facts.chats.get(session).map(std::sync::Arc::as_ref),
        state
            .window
            .desk
            .chats
            .talks
            .get(session)
            .expect("talk exists"),
    );
    if entries.is_empty() {
        return false;
    }
    let talk = talk_of(state, session);
    let unmodified_nav = talk
        .history_nav
        .as_ref()
        .is_some_and(|nav| nav.loaded == talk.draft.text);
    if up {
        if !unmodified_nav && !at_top_edge(&talk.draft) {
            return false;
        }
        let next_nav = match &talk.history_nav {
            None => {
                let idx = entries.len() - 1;
                HistoryNav {
                    index: idx,
                    saved_draft: talk.draft.text.clone(),
                    loaded: entries[idx].clone(),
                }
            }
            Some(nav) if nav.index > 0 => {
                let idx = (nav.index - 1).min(entries.len() - 1);
                HistoryNav {
                    index: idx,
                    saved_draft: nav.saved_draft.clone(),
                    loaded: entries[idx].clone(),
                }
            }
            Some(_) => return true,
        };
        talk.draft.replace_text(next_nav.loaded.clone());
        talk.history_nav = Some(next_nav);
        changed(state);
        true
    } else {
        let Some(nav) = talk.history_nav.clone() else {
            return false;
        };
        if !unmodified_nav && !at_bottom_edge(&talk.draft) {
            return false;
        }
        if nav.index + 1 < entries.len() {
            let idx = nav.index + 1;
            let loaded = entries[idx].clone();
            talk.draft.replace_text(loaded.clone());
            talk.history_nav = Some(HistoryNav {
                index: idx,
                saved_draft: nav.saved_draft,
                loaded,
            });
        } else {
            talk.draft.replace_text(nav.saved_draft);
            talk.history_nav = None;
        }
        changed(state);
        true
    }
}

fn open_history_popover(state: &mut State, pane: &str, session: &str, tx: &mut Tx) -> bool {
    let chats = &mut state.window.desk.chats;
    chats.detail_menu = None;
    chats.stash_menu = None;
    chats.history_popover = Some(HistoryPopover {
        session: session.to_owned(),
        pane: pane.to_owned(),
        query: TextEdit::default(),
        highlighted: 0,
    });
    chats.revision += 1;
    tx.focus(history_filter_key(pane), true);
    true
}

fn filtered_history(state: &State, pop: &HistoryPopover) -> Vec<String> {
    let mut entries = state
        .window
        .desk
        .chats
        .talks
        .get(&pop.session)
        .map(|talk| {
            all_history(
                state
                    .facts
                    .chats
                    .get(&pop.session)
                    .map(std::sync::Arc::as_ref),
                talk,
            )
        })
        .unwrap_or_default();
    entries.reverse();
    let query = pop.query.text.to_lowercase();
    let terms: Vec<&str> = query.split_whitespace().collect();
    if terms.is_empty() {
        return entries;
    }
    entries
        .into_iter()
        .filter(|entry| {
            let lower = entry.to_lowercase();
            terms.iter().all(|term| lower.contains(term))
        })
        .collect()
}

pub(super) fn history_popover_overlay(state: &State, pop: &HistoryPopover, t: &Tokens) -> El {
    let pane = &pop.pane;
    let anchor = composer_key(pane);
    let key = format!("tile.{pane}.chat.history.popover");
    let matches = filtered_history(state, pop);
    let highlighted = pop.highlighted.min(matches.len().saturating_sub(1));
    let active = matches
        .get(highlighted)
        .map(|_| format!("tile.{pane}.chat.history.item.{highlighted}"));
    let filter_input = TextInput::new(&pop.query)
        .key(history_filter_key(pane))
        .label("Search prompt history")
        .placeholder("Search prompt history")
        .active_descendant(active)
        .on_edit(|state: &mut State| {
            &mut state
                .window
                .desk
                .chats
                .history_popover
                .as_mut()
                .expect("history popover open")
                .query
        })
        .on_change(|state: &mut State, _: &mut Tx| {
            if let Some(pop) = state.window.desk.chats.history_popover.as_mut() {
                pop.highlighted = 0;
            }
            changed(state);
        })
        .on_submit(|state: &mut State, tx: &mut Tx| pick_highlighted_history(state, tx))
        .on_key(history_filter_key_event);
    let mut popover = Popover::new(key.clone(), "Prompt history")
        .reading()
        .about(Block::custom(
            format!("{key}.search"),
            El::from(line_box(filter_input, FieldState::Ready, t)).w_full(),
        ));
    if matches.is_empty() {
        popover = popover.push(Block::custom(
            format!("{key}.empty"),
            words("No matching prompts", Type::Small, t.text_tertiary),
        ));
    } else {
        let rows: Vec<El> = matches
            .iter()
            .enumerate()
            .map(|(i, entry)| {
                let chosen = entry.clone();
                ListRow::new(
                    format!("tile.{pane}.chat.history.item.{i}"),
                    one_line(entry),
                )
                .role("option")
                .unfocusable()
                .title(stash_snippet(entry))
                .chosen(i == highlighted)
                .cursor(i == highlighted)
                .selected(i == highlighted)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    apply_history_entry(state, chosen.clone(), tx)
                })
                .build(t)
            })
            .collect();
        let list = col()
            .key(format!("tile.{pane}.chat.history.list"))
            .w_full()
            .max_h(180.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_bar_styled(attn_ui::scroll_bar(t))
            .children(rows);
        popover = popover.push(Block::custom(format!("{key}.list"), list));
        if let Some(preview_text) = matches.get(highlighted) {
            let preview = col()
                .key(format!("tile.{pane}.chat.history.preview"))
                .w_full()
                .max_h(120.0)
                .clip_fade_linear(0.0, 0.0, 0.0, 16.0)
                .child(
                    words(preview_text.clone(), Type::Body, t.text_primary)
                        .w_full()
                        .wrap(),
                );
            popover = popover.push(Block::custom(format!("{key}.preview_box"), preview));
        }
    }
    let surface = popover
        .build(t)
        .modal_tx(true, close_history_popover)
        .modal_press_through(true)
        .focus_return(anchor.clone());
    rune_kit::popover::anchored(attn_ui::kit(t), surface, &anchor, Placement::TopStart, 4.0)
}

fn history_filter_key_event(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    match ev.key {
        Key::Escape => {
            close_history_popover(state, tx);
            true
        }
        Key::Up => {
            step_history_popover(state, -1, tx);
            true
        }
        Key::Down => {
            step_history_popover(state, 1, tx);
            true
        }
        Key::Enter => {
            pick_highlighted_history(state, tx);
            true
        }
        _ => false,
    }
}

fn step_history_popover(state: &mut State, delta: isize, tx: &mut Tx) {
    let count = state
        .window
        .desk
        .chats
        .history_popover
        .as_ref()
        .map(|pop| filtered_history(state, pop).len())
        .unwrap_or(0);
    if count == 0 {
        return;
    }
    if let Some(pop) = state.window.desk.chats.history_popover.as_mut() {
        let next = (pop.highlighted as isize + delta).rem_euclid(count as isize) as usize;
        pop.highlighted = next;
        let item_key = format!("tile.{}.chat.history.item.{next}", pop.pane);
        changed(state);
        tx.scroll_into_view(item_key);
    }
}

fn pick_highlighted_history(state: &mut State, tx: &mut Tx) {
    let picked = state
        .window
        .desk
        .chats
        .history_popover
        .as_ref()
        .and_then(|pop| {
            let matches = filtered_history(state, pop);
            let idx = pop.highlighted.min(matches.len().saturating_sub(1));
            matches.into_iter().nth(idx)
        });
    match picked {
        Some(text) => apply_history_entry(state, text, tx),
        None => close_history_popover(state, tx),
    }
}

fn apply_history_entry(state: &mut State, text: String, tx: &mut Tx) {
    let Some(pop) = state.window.desk.chats.history_popover.take() else {
        return;
    };
    let talk = talk_of(state, &pop.session);
    talk.draft.replace_text(text);
    talk.history_nav = None;
    changed(state);
    tx.focus(composer_key(&pop.pane), false);
}

fn close_history_popover(state: &mut State, tx: &mut Tx) {
    let Some(pop) = state.window.desk.chats.history_popover.take() else {
        return;
    };
    changed(state);
    tx.focus(composer_key(&pop.pane), false);
}

fn composer_keys(
    state: &mut State,
    (pane, session): (&str, &str),
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    talk_of(state, session).writing = false;
    if chords(state, pane, session, ev, tx) {
        return true;
    }
    if ev.mods.shift && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt && ev.key == Key::Up {
        let on_top = at_top_edge(&talk_of(state, session).draft);
        if on_top {
            return open_history_popover(state, pane, session, tx);
        }
        return false;
    }
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    match ev.key {
        Key::Up => return step_history(state, session, true),
        Key::Down => return step_history(state, session, false),
        Key::Enter => send(state, session, tx),
        Key::Escape => {
            let is_working = state
                .facts
                .chats
                .get(session)
                .is_some_and(|chat| working(chat));
            if is_working {
                stop(state, session, tx);
            } else {
                tx.blur();
            }
            state.tick(tx);
        }
        _ => return false,
    }
    true
}

fn footer(pane: &str, session: &str, chat: &Chat, chip: Option<&ChipWords>, t: &Tokens) -> El {
    let model = chip.map(|said| {
        El::from(crate::settings::route::compact_chip(
            said,
            model_target(session),
            "Model and effort",
            t,
        ))
        .description(chord_label(MODEL_CHORD))
    });
    let act = |label: &'static str,
               key: &str,
               hint: String,
               look: Look,
               run: fn(&mut State, &str, &mut Tx)| {
        let session = session.to_owned();
        El::from(
            Button::new(label)
                .look(look)
                .size(Size::Compact)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| run(state, &session, tx))
                .build(t),
        )
        .key(format!("tile.{pane}.chat.{key}"))
        .description(hint)
    };
    let mut acts = Vec::new();
    if working(chat) {
        acts.push(act(
            "Queue",
            "send",
            "Return".to_owned(),
            Look::Primary,
            send_click,
        ));
        acts.push(act("Stop", "stop", "Escape".to_owned(), Look::Plain, stop));
    } else {
        if ended_unanswered(chat) {
            acts.push(act(
                "Continue",
                "continue",
                chord_label(CONTINUE_CHORD),
                Look::Plain,
                continue_click,
            ));
        }
        acts.push(act(
            "Send",
            "send",
            "Return".to_owned(),
            Look::Primary,
            send_click,
        ));
    }
    chat_footer(model, acts)
}

const TARGET: &str = "chat.";

/// The chat whose model a route picker's target `id` picks.
pub(crate) fn session_of_target(id: &str) -> Option<&str> {
    id.strip_prefix(TARGET)
}

/// The model and effort chip of the chat of `session`: what it asks now, and the picker that
/// switches it for its next step.
pub(super) fn model_target(session: &str) -> RouteTarget {
    RouteTarget {
        id: format!("{TARGET}{session}"),
        read: |state, id| {
            let session = session_of_target(id)?;
            let (host, agent) = machine_and_picked_harness(state, session)?;
            (state.facts.desktops.iter().flat_map(|d| d.panes.iter()))
                .any(|pane| pane.session_id == session)
                .then_some(())?;
            let model = state.facts.chats.get(session)?.state()?.get("model")?;
            let named = running_model(state, session)?;
            let effort = model.get("effort").and_then(Value::as_str).unwrap_or("");
            let rules = Rules {
                host,
                harnesses: (state.facts.harnesses.iter())
                    .filter(|h| h.id == agent || h.chat.as_ref().is_some_and(|a| a.offered))
                    .filter(|h| h.chat.is_some())
                    .map(|h| RouteHarness::through(h, crate::harness::catalog::CHAT_KIND))
                    .collect(),
                model_required: true,
                provider: crate::accounts::of_chat(state, session).map(|p| p.id),
                ..Rules::default()
            };
            Some((Route::new(&agent, &named, effort), rules))
        },
        write: |state, id, route, tx| {
            let Some(session) = session_of_target(id).map(str::to_owned) else {
                return;
            };
            let keeps_model = machine_and_picked_harness(state, &session)
                .is_some_and(|(_, picked)| picked == route.harness)
                && running_model(state, &session).as_deref() == Some(&route.model);
            let switches =
                machine_and_agent(state, &session).is_some_and(|(_, agent)| agent != route.harness);
            state.act(
                |request_id| ChatModelMessage {
                    request_id,
                    session_id: session,
                    harness: switches.then_some(route.harness),
                    model: if keeps_model {
                        String::new()
                    } else {
                        route.model
                    },
                    effort: Some(route.effort).filter(|effort| !effort.is_empty()),
                    ..ChatModelMessage::new()
                },
                Refused::Prefixed("Could not switch the model"),
                |_, _, _| {},
                tx,
            );
        },
    }
}

fn running_model(state: &State, session: &str) -> Option<String> {
    let (host, agent) = machine_and_picked_harness(state, session)?;
    let model = state.facts.chats.get(session)?.state()?.get("model")?;
    let ours = model.get("harness").and_then(Value::as_str) == Some(agent.as_str());
    let asked = model.get("model").and_then(Value::as_str);
    Some(
        models(state, &host, &agent)
            .iter()
            .find(|m| ours && m.family.as_deref() == asked)
            .map_or_else(|| asked.unwrap_or_default().to_owned(), |m| m.id.clone()),
    )
}

/// The chat's machine and the harness its model pick names: the session's, or the one a switch
/// waits to apply when the running reply ends.
fn machine_and_picked_harness(state: &State, session: &str) -> Option<(String, String)> {
    let (host, agent) = machine_and_agent(state, session)?;
    let picked = (state.facts.chats.get(session))
        .and_then(|chat| chat.state())
        .and_then(|chat| chat.get("model"))
        .and_then(|model| model.get("harness"))
        .and_then(Value::as_str)
        .map_or(agent, str::to_owned);
    Some((host, picked))
}

fn machine_and_agent(state: &State, session: &str) -> Option<(String, String)> {
    let session = state.facts.sessions.iter().find(|s| s.id == session)?;
    Some((
        session.host.clone().unwrap_or_default(),
        session.agent.clone(),
    ))
}

fn models<'a>(state: &'a State, host: &str, agent: &str) -> &'a [attn_protocol::HarnessModel] {
    let discovery = (state.facts.harnesses.iter())
        .any(|h| h.id == agent && h.chat.as_ref().is_some_and(|a| a.options.discovery));
    crate::settings::discovered_models(
        state,
        host,
        agent,
        crate::harness::catalog::CHAT_KIND,
        discovery,
    )
}

pub(super) fn discover(state: &mut State, sessions: &[String], tx: &mut Tx) {
    let targets: Vec<RouteTarget> = sessions.iter().map(|s| model_target(s)).collect();
    crate::settings::discover_routes(state, &targets, tx);
}
