//! What the person says to a chat from its tile: words from the composer, which the tile sends
//! again under their request until the daemon answers them; an answer to a call the chat asks
//! about; stop and continue; the move of a command that holds the run to the background; and the
//! model and effort the chat asks next.

use std::collections::HashSet;

use attn_client::{Chat, RowKind};
use attn_protocol::{
    ChatApproveMessage, ChatBackgroundMessage, ChatContinueMessage, ChatModelMessage,
    ChatResultMessage, ChatSendMessage, ChatStopMessage,
};
use attn_ui::Tokens;
use attn_ui::system::{Button, Look, Size, Type, keycaps, keys_hint, words};
use rune::{El, Key, KeyEvent, TextEdit, Tx};
use serde_json::Value;

use crate::State;
use crate::requests::{Answer, Refused};
use crate::settings::route::ChipWords;
use crate::settings::{Route, RouteHarness, RouteTarget, Rules};

#[derive(Default)]
pub(super) struct Talk {
    pub(super) draft: TextEdit,
    /// What left for the chat with no answer yet, oldest first.
    unanswered: Vec<Said>,
    /// The calls answered, until the chat stops asking about them.
    answered: HashSet<String>,
    /// The call the tile last asked about, so a new one takes the keyboard once.
    asked: Option<String>,
    /// The stops sent whose interrupted row has yet to give back the words they took.
    stops: Vec<String>,
    /// Typing started a message and the composer has yet to take the keyboard, so what is typed
    /// meanwhile goes to it.
    pub(super) writing: bool,
    /// The model picker opened on the provider's setup as the new chat opened, once.
    set_up_on_open: bool,
}

struct Said {
    request: String,
    what: What,
    /// Whether it is on its way: words not on their way go again once the app connects.
    sent: bool,
}

#[derive(Clone)]
enum What {
    Words(String),
    Answer { approval: String, allow: bool },
}

/// A call the chat waits on the person to allow.
pub(super) struct Asking {
    pub(super) approval: String,
    name: String,
    subject: Option<String>,
}

pub(super) fn composer_key(pane: &str) -> String {
    format!("tile.{pane}.chat.composer")
}

pub(super) fn ask_key(pane: &str) -> String {
    format!("tile.{pane}.chat.ask")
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

/// Whether the run waits on a command the chat runs, which can move to the background.
fn waits_on_a_command(chat: &Chat) -> bool {
    working(chat)
        && chat.rows().rev().any(|row| {
            let call = row.value();
            row.kind() == Some(RowKind::Call)
                && call.get("kind").and_then(Value::as_str) == Some("execute")
                && call.get("status").and_then(Value::as_str) == Some("running")
        })
}

/// Whether the chat's last run ended with no answer, so it can run again from there.
fn ended_unanswered(chat: &Chat) -> bool {
    idle(chat)
        && chat
            .rows()
            .next_back()
            .is_some_and(|row| row.kind() == Some(RowKind::End))
}

/// The first call the chat waits on that the person has not answered.
pub(super) fn asking(chat: &Chat, talk: &Talk) -> Option<Asking> {
    let approvals = chat.state()?.get("approvals")?.as_array()?;
    approvals.iter().find_map(|a| {
        let approval = a.get("approval")?.as_str()?;
        (!talk.answered.contains(approval)).then(|| Asking {
            approval: approval.to_owned(),
            name: a
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("a tool")
                .to_owned(),
            subject: a.get("subject").and_then(Value::as_str).map(str::to_owned),
        })
    })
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

/// Sends what the composer holds to the chat of `session`: the chat takes it as its next
/// message, or into the run that works. While the chat's provider needs setup, the model picker
/// opens on it and the words wait in the composer.
pub(super) fn send(state: &mut State, session: &str, tx: &mut Tx) {
    if set_up(state, session, tx) {
        return;
    }
    let request = state.next_request_id();
    let talk = talk_of(state, session);
    let text = talk.draft.text.trim().to_owned();
    if text.is_empty() {
        return;
    }
    talk.draft.clear();
    talk.unanswered.push(Said {
        request: request.clone(),
        what: What::Words(text),
        sent: false,
    });
    changed(state);
    deliver(state, session, &request, tx);
}

/// Answers the call `approval` of the chat of `session`; the chat counts the first answer.
pub(super) fn answer(state: &mut State, session: &str, approval: &str, allow: bool, tx: &mut Tx) {
    let request = state.next_request_id();
    let talk = talk_of(state, session);
    if !talk.answered.insert(approval.to_owned()) {
        return;
    }
    talk.unanswered.push(Said {
        request: request.clone(),
        what: What::Answer {
            approval: approval.to_owned(),
            allow,
        },
        sent: false,
    });
    changed(state);
    deliver(state, session, &request, tx);
}

/// Answers the call from its own ask in tile `pane`, and hands the keyboard back to the composer
/// once no other call of the chat waits.
fn answer_here(
    state: &mut State,
    (pane, session): (&str, &str),
    approval: &str,
    allow: bool,
    tx: &mut Tx,
) {
    answer(state, session, approval, allow, tx);
    let waits = state
        .facts
        .chats
        .get(session)
        .zip(state.window.desk.chats.talks.get(session))
        .is_some_and(|(chat, talk)| asking(chat, talk).is_some());
    if !waits {
        tx.focus(composer_key(pane), true);
    }
}

fn deliver(state: &mut State, session: &str, request: &str, tx: &mut Tx) {
    let Some(what) = talk_of(state, session)
        .unanswered
        .iter()
        .find(|said| said.request == request)
        .map(|said| said.what.clone())
    else {
        return;
    };
    let then = {
        let (session, request) = (session.to_owned(), request.to_owned());
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            answered(state, &session, &request, answer, tx)
        }
    };
    let sent = match what {
        What::Words(text) => {
            let message = ChatSendMessage {
                request_id: request.to_owned(),
                session_id: session.to_owned(),
                text,
                ..ChatSendMessage::new()
            };
            state.ask_as(request.to_owned(), &message, then, tx)
        }
        What::Answer { approval, allow } => {
            let message = ChatApproveMessage {
                request_id: request.to_owned(),
                session_id: session.to_owned(),
                approval,
                allow,
                ..ChatApproveMessage::new()
            };
            state.ask_as(request.to_owned(), &message, then, tx)
        }
    };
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
    let notice = match said.what {
        What::Words(text) => {
            give_back(&mut talk.draft, [text]);
            format!("Could not send to the chat: {why}")
        }
        What::Answer { approval, .. } => {
            talk.answered.remove(&approval);
            format!("Could not answer the chat: {why}")
        }
    };
    changed(state);
    state.window.notify(notice, tx);
}

/// Stops the run of the chat of `session`. The words the stop takes back come back to the
/// composer from the chat's interrupted row, so they come back also when the answer is lost.
pub(super) fn stop(state: &mut State, session: &str, tx: &mut Tx) {
    let request = state.next_request_id();
    talk_of(state, session).stops.push(request.clone());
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

/// The person's words that each of `stops` took back, by stop, from the interrupted rows the
/// chat shows: the inputs the stop withdrew that were written by whoever stopped it.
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

/// Puts words that did not reach the chat back in the composer, ahead of what it holds, as
/// Sigma's own composer does.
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
    let provider = crate::accounts::of_chat(&state.facts, session).map(|p| p.id);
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

/// Moves the command the run of the chat of `session` waits on to the background, where it goes
/// on as a job while the run goes on. When the chat's server moves nothing, says why in its words.
fn background(state: &mut State, session: &str, tx: &mut Tx) {
    let session = session.to_owned();
    state.act(
        |request_id| ChatBackgroundMessage {
            request_id,
            session_id: session,
            ..ChatBackgroundMessage::new()
        },
        Refused::Prefixed("Could not move the command to the background"),
        |state, reply, tx| {
            let Some(result) = reply.parse::<ChatResultMessage>() else {
                return;
            };
            if result.moved.is_some_and(|moved| !moved.is_empty()) {
                return;
            }
            let mut reasons: Vec<String> = Vec::new();
            for held in result.held.unwrap_or_default() {
                if !reasons.contains(&held.reason) {
                    reasons.push(held.reason);
                }
            }
            let why = match reasons.is_empty() {
                true => "no command holds the run".to_owned(),
                false => reasons.join("; "),
            };
            (state.window).notify(format!("Nothing moved to the background: {why}"), tx);
        },
        tx,
    );
}

/// Sends again, under their own requests, the words and answers that left while the app could
/// not reach the daemon or whose answer a lost connection took; keeps a newly asked call's
/// answer in front of the keyboard of the chat `held` names.
pub(super) fn follow(state: &mut State, held: Option<(&str, &str)>, tx: &mut Tx) {
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let sessions: Vec<String> = state.window.desk.chats.talks.keys().cloned().collect();
    for session in sessions {
        give_back_stopped(state, &session);
        let asking = state
            .facts
            .chats
            .get(&session)
            .zip(state.window.desk.chats.talks.get(&session))
            .and_then(|(chat, talk)| asking(chat, talk))
            .map(|asking| asking.approval);
        let still_asked: HashSet<String> = state
            .facts
            .chats
            .get(&session)
            .and_then(|chat| chat.state()?.get("approvals")?.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|a| a.get("approval")?.as_str().map(str::to_owned))
            .collect();
        let talk = talk_of(state, &session);
        talk.answered
            .retain(|approval| still_asked.contains(approval));
        if talk.asked != asking {
            talk.asked = asking.clone();
            if let Some((held, pane)) = held
                && held == session
            {
                let answered_here = tx.focused() == Some(ask_key(pane).as_str());
                let composing = talk.writing || tx.focused() == Some(composer_key(pane).as_str());
                match asking {
                    Some(_) if composing => {}
                    Some(_) => tx.focus(ask_key(pane), true),
                    None if answered_here => tx.focus(composer_key(pane), true),
                    None => {}
                }
            }
        }
        if !connected {
            continue;
        }
        let waiting: Vec<String> = talk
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

/// What the person writes and answers with, under a chat's rows: its background `jobs`, the
/// call it asks about, while it asks, then the composer and what it can do now.
pub(super) fn dock(
    (pane, session): (&str, &str),
    chat: &Chat,
    talk: &Talk,
    chip: Option<&ChipWords>,
    jobs: Option<El>,
    t: &Tokens,
) -> El {
    let asked = asking(chat, talk).map(|asking| ask(pane, session, &asking, t));
    let parts = jobs
        .into_iter()
        .chain(asked)
        .chain([
            attn_ui::blocks::chat_composer(field(pane, session, talk, t), t),
            footer(pane, session, chat, chip, t),
        ])
        .collect();
    attn_ui::blocks::chat_dock(format!("tile.{pane}.chat.dock"), parts, t)
}

fn ask(pane: &str, session: &str, asking: &Asking, t: &Tokens) -> El {
    let question = match &asking.subject {
        Some(subject) => format!("Allow {} on {subject}?", asking.name),
        None => format!("Allow {}?", asking.name),
    };
    let answer_with = |allow: bool| {
        let (pane, session, approval) =
            (pane.to_owned(), session.to_owned(), asking.approval.clone());
        move |state: &mut State, tx: &mut Tx| {
            answer_here(state, (&pane, &session), &approval, allow, tx)
        }
    };
    let allow = El::from(
        Button::new("Allow")
            .look(Look::Primary)
            .size(Size::Compact)
            .on_press_tx(answer_with(true))
            .build(t),
    )
    .key(format!("{}.allow", ask_key(pane)))
    .description("Return");
    let deny = El::from(
        Button::new("Deny")
            .size(Size::Compact)
            .on_press_tx(answer_with(false))
            .build(t),
    )
    .key(format!("{}.deny", ask_key(pane)))
    .description("Escape");
    let keys = {
        let (pane, session, approval) =
            (pane.to_owned(), session.to_owned(), asking.approval.clone());
        move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
                return false;
            }
            let allow = match ev.key {
                Key::Enter => true,
                Key::Escape => false,
                _ => return false,
            };
            answer_here(state, (&pane, &session), &approval, allow, tx);
            true
        }
    };
    attn_ui::blocks::chat_ask(
        words(question.clone(), Type::Body, t.text_primary).wrap(),
        vec![allow, deny, keys_hint(["↩", "esc"], "allow · deny", t)],
        t,
    )
    .key(ask_key(pane))
    .role("alertdialog")
    .label(question)
    .focusable(true)
    .on_key(keys)
}

fn field(pane: &str, session: &str, talk: &Talk, t: &Tokens) -> El {
    let (edited, keyed, left) = (session.to_owned(), session.to_owned(), session.to_owned());
    let pane = pane.to_owned();
    attn_ui::blocks::chat_field(&talk.draft, "Message the chat", t)
        .key(composer_key(&pane))
        .label("Message")
        .return_breaks_line()
        .on_edit(move |state: &mut State| &mut talk_of(state, &edited).draft)
        .on_input_change(|state: &mut State, _: &mut Tx| changed(state))
        .on_focus_lost(move |state: &mut State, _: &mut Tx| {
            talk_of(state, &left).draft.focused = false
        })
        .on_input_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            composer_keys(state, (&pane, &keyed), ev, tx)
        })
}

const BACKGROUND_CHORD: &str = "ctrl+b";
const CONTINUE_CHORD: &str = "mod+enter";
const MODEL_CHORD: &str = "mod+shift+m";

pub(super) fn chord(spec: &str) -> rune::Chord {
    rune::Chord::parse(spec).expect("a chat chord parses")
}

fn chord_label(spec: &str) -> String {
    chord(spec).label_on(rune::KeyPlatform::current())
}

/// The chat's chords, from its composer or while it holds the keyboard: the background chord
/// moves the command the run waits on to the background, the continue chord runs again a run that
/// ended without an answer, and the model chord opens the model and effort picker.
pub(super) fn chords(state: &mut State, session: &str, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(chat) = state.facts.chats.get(session) else {
        return false;
    };
    if chord(MODEL_CHORD).matches(ev) && super::state_line::names_a_model(chat) {
        crate::settings::open_route_picker(state, model_target(session), tx);
        return true;
    }
    if chord(BACKGROUND_CHORD).matches(ev) && waits_on_a_command(chat) {
        background(state, session, tx);
        return true;
    }
    if chord(CONTINUE_CHORD).matches(ev) && ended_unanswered(chat) {
        continue_run(state, session, tx);
        return true;
    }
    false
}

/// The composer's keys: Return sends, Shift+Return breaks the line, Escape stops the run that
/// works or else lets go of the composer, and the chat's chords.
fn composer_keys(
    state: &mut State,
    (pane, session): (&str, &str),
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    talk_of(state, session).writing = false;
    if chords(state, session, ev, tx) {
        return true;
    }
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    match ev.key {
        Key::Enter => send(state, session, tx),
        Key::Escape => {
            let chat = state.facts.chats.get(session);
            let waits = chat
                .zip(state.window.desk.chats.talks.get(session))
                .is_some_and(|(chat, talk)| asking(chat, talk).is_some());
            match chat {
                Some(chat) if working(chat) => stop(state, session, tx),
                _ if waits => tx.focus(ask_key(pane), true),
                _ => tx.blur(),
            }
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
        if waits_on_a_command(chat) {
            let keys = chord(BACKGROUND_CHORD).keycaps_on(rune::KeyPlatform::current());
            acts.push(keycaps(keys, t).a11y_hidden());
            acts.push(act(
                "Background",
                "background",
                chord_label(BACKGROUND_CHORD),
                Look::Plain,
                background,
            ));
        }
        acts.push(act("Stop", "stop", "Escape".to_owned(), Look::Plain, stop));
    } else {
        if ended_unanswered(chat) {
            acts.push(act(
                "Continue",
                "continue",
                chord_label(CONTINUE_CHORD),
                Look::Plain,
                continue_run,
            ));
        }
        acts.push(act(
            "Send",
            "send",
            "Return".to_owned(),
            Look::Primary,
            send,
        ));
    }
    attn_ui::blocks::chat_footer(model, acts)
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
            let (host, agent) = machine_and_agent(state, session)?;
            (state.facts.desktops.iter().flat_map(|d| d.panes.iter()))
                .any(|pane| pane.session_id == session)
                .then_some(())?;
            let model = state.facts.chats.get(session)?.state()?.get("model")?;
            let named = running_model(state, session)?;
            let effort = model.get("effort").and_then(Value::as_str).unwrap_or("");
            let rules = Rules {
                host,
                harnesses: crate::harness::catalog::offered(&state.facts.harnesses)
                    .filter(|h| h.id == agent)
                    .map(RouteHarness::from)
                    .collect(),
                fixed_harness: true,
                model_required: true,
                provider: model
                    .get("provider")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                ..Rules::default()
            };
            Some((Route::new(&agent, &named, effort), rules))
        },
        write: |state, id, route, tx| {
            let Some(session) = session_of_target(id).map(str::to_owned) else {
                return;
            };
            let keeps_model = running_model(state, &session).as_deref() == Some(&route.model);
            state.act(
                |request_id| ChatModelMessage {
                    request_id,
                    session_id: session,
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

/// The model the chat of `session` runs on: its catalog id, or the server's own name for a model
/// the catalog doesn't list.
fn running_model(state: &State, session: &str) -> Option<String> {
    let (host, agent) = machine_and_agent(state, session)?;
    let model = state.facts.chats.get(session)?.state()?.get("model")?;
    let provider = model.get("provider").and_then(Value::as_str);
    let asked = model.get("model").and_then(Value::as_str);
    Some(
        models(state, &host, &agent)
            .iter()
            .find(|m| Some(m.provider.as_str()) == provider && m.family.as_deref() == asked)
            .map_or_else(|| asked.unwrap_or_default().to_owned(), |m| m.id.clone()),
    )
}

/// The machine `session` runs on, empty for the home, and its harness.
fn machine_and_agent(state: &State, session: &str) -> Option<(String, String)> {
    let session = state.facts.sessions.iter().find(|s| s.id == session)?;
    Some((
        session.host.clone().unwrap_or_default(),
        session.agent.clone(),
    ))
}

/// The models `agent` offers on `host`, once discovered: what a chat's chip names and picks from.
fn models<'a>(state: &'a State, host: &str, agent: &str) -> &'a [attn_protocol::HarnessModel] {
    let discovery = state
        .facts
        .harnesses
        .iter()
        .any(|h| h.id == agent && h.options.discovery);
    crate::settings::discovered_models(state, host, agent, discovery)
}

/// The models of the chip of each chat shown, so they are known when its picker opens.
pub(super) fn discover(state: &mut State, sessions: &[String], tx: &mut Tx) {
    let targets: Vec<RouteTarget> = sessions.iter().map(|s| model_target(s)).collect();
    crate::settings::discover_routes(state, &targets, tx);
}
