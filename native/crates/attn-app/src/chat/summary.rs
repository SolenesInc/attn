use attn_client::{Chat, Row, RowKind};
use attn_protocol::{ChatNoteMessage, ChatResultMessage};
use attn_ui::blocks::{
    SummaryTitle, chat_card_notice, chat_summary_field, chat_summary_more, chat_summary_words,
    chat_turn_summary,
};
use attn_ui::system::{Button, IconSize, Look, Size};
use attn_ui::{Tokens, icon};
use rune::{El, Key, KeyEvent, TextEdit, Tx};
use serde_json::Value;

use super::go_back;
use super::talk::{self, composer_key, talk_of, working};
use crate::State;
use crate::requests::Answer;

/// What the chat's agent writes about the turns that leave, for the message that takes their
/// place. The protocol calls it a note.
pub(super) enum Summary {
    /// On its way as the answer to this request.
    Coming(String),
    Written(Box<TextEdit>),
    Failed(String),
}

impl Summary {
    pub(super) fn written(words: String) -> Summary {
        Summary::Written(Box::new(TextEdit::new(words)))
    }

    pub(super) fn is_coming(&self) -> bool {
        matches!(self, Summary::Coming(_))
    }

    /// Whether choosing another message would lose it.
    pub(super) fn is_kept(&self) -> bool {
        matches!(self, Summary::Coming(_) | Summary::Written(_))
    }

    /// What the agent gets of it.
    pub(super) fn said(&self) -> Option<String> {
        match self {
            Summary::Written(edit) => Some(edit.text.trim().to_owned()).filter(|s| !s.is_empty()),
            Summary::Coming(_) | Summary::Failed(_) => None,
        }
    }
}

/// Whether a summary can be written of the turns from this message on.
pub(super) fn offered(row: &Row) -> bool {
    (row.value().pointer("/back/note").and_then(Value::as_bool)).unwrap_or(false)
}

fn ask(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    let request = state.next_request_id();
    let Some(staged) = &mut talk_of(state, session).staged else {
        return;
    };
    staged.summary = Some(Summary::Coming(request.clone()));
    let message = ChatNoteMessage {
        request_id: request.clone(),
        session_id: session.to_owned(),
        back_to: staged.point().entry(),
        ..ChatNoteMessage::new()
    };
    talk::changed(state);
    tx.focus(composer_key(pane), false);
    let (asked_in, asked) = (session.to_owned(), request.clone());
    state.ask_as(
        request,
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let summary = match answer.outcome() {
                Ok(reply) => match reply.parse::<ChatResultMessage>().and_then(|r| r.note) {
                    Some(note) => Summary::written(note),
                    None => Summary::Failed("the answer was empty".to_owned()),
                },
                Err(why) => Summary::Failed(why),
            };
            let staged = talk_of(state, &asked_in).staged.as_mut();
            let waits = staged.filter(|staged| {
                matches!(&staged.summary, Some(Summary::Coming(request)) if *request == asked)
            });
            if let Some(staged) = waits {
                staged.summary = Some(summary);
                talk::changed(state);
                state.tick(tx);
            }
        },
        tx,
    );
    state.tick(tx);
}

fn remove(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    if let Some(staged) = &mut talk_of(state, session).staged {
        staged.summary = None;
        talk::changed(state);
        tx.focus(composer_key(pane), false);
        state.tick(tx);
    }
}

fn writer(state: &State, session: &str) -> Option<String> {
    let chat = state.facts.chats.get(session)?;
    let harness = chat.state()?.get("model")?.get("harness")?.as_str()?;
    let known = crate::harness::catalog::by_id(&state.facts.harnesses, harness)?;
    Some(known.name.clone())
}

/// `writer` as the first words of a sentence.
fn as_subject(writer: Option<String>) -> String {
    writer.unwrap_or_else(|| "The agent".to_owned())
}

/// The button that asks for a summary of the staged turns, unless there is one.
pub(super) fn button(state: &State, (pane, session): (&str, &str), t: &Tokens) -> Option<El> {
    let staged = state
        .window
        .desk
        .chats
        .talks
        .get(session)?
        .staged
        .as_ref()?;
    let there = staged.summary.as_ref().is_some_and(Summary::is_kept);
    if there || !staged.point().offers_summary() {
        return None;
    }
    let button = Button::new("Keep a summary").leading(attn_ui::system::icon(
        &icon::PENCIL,
        IconSize::Small,
        t.text_secondary,
    ));
    let button = match (state.facts.chats.get(session)).is_some_and(|chat| working(chat)) {
        true => button.unavailable("A summary can be written once the agent stops working"),
        false => {
            let at = (pane.to_owned(), session.to_owned());
            button
                .help(format!(
                    "{} writes what these messages were about, to go with your new one",
                    as_subject(writer(state, session))
                ))
                .on_press(move |state: &mut State, tx: &mut Tx| ask(state, (&at.0, &at.1), tx))
        }
    };
    let button = El::from(button.build(t)).help_above();
    Some(button.key(format!("tile.{pane}.chat.summary.ask")))
}

/// The summary of the staged turns: on its way, to edit, or why there is none.
pub(super) fn staged(state: &State, (pane, session): (&str, &str), t: &Tokens) -> Option<El> {
    let talk = state.window.desk.chats.talks.get(session)?;
    let key = format!("tile.{pane}.chat.summary");
    let drop = || {
        let at = (pane.to_owned(), session.to_owned());
        let button = Button::new("Remove")
            .look(Look::Quiet)
            .size(Size::Compact)
            .help("Remove the summary")
            .on_press(move |state: &mut State, tx: &mut Tx| remove(state, (&at.0, &at.1), tx))
            .build(t);
        El::from(button).key(format!("{key}.remove"))
    };
    let agent = || writer(state, session);
    Some(match talk.staged.as_ref()?.summary.as_ref()? {
        Summary::Coming(_) => {
            let title = SummaryTitle::Runs(format!("{} writes a summary…", as_subject(agent())));
            chat_turn_summary(&key, title, Some(drop()), Vec::new(), t).role("status")
        }
        Summary::Written(edit) => {
            let title = SummaryTitle::Rests(format!(
                "Summary for {}, you can edit it",
                agent().as_deref().unwrap_or("the agent")
            ));
            let field = field((pane, session), edit, t);
            chat_turn_summary(&key, title, Some(drop()), vec![field], t)
        }
        Summary::Failed(why) => {
            chat_card_notice(format!("Could not write a summary: {why}"), t).key(key)
        }
    })
}

fn field((pane, session): (&str, &str), edit: &TextEdit, t: &Tokens) -> El {
    let (edited, focused) = (session.to_owned(), session.to_owned());
    let at = (pane.to_owned(), session.to_owned());
    chat_summary_field(edit, t)
        .key(format!("tile.{pane}.chat.summary.words"))
        .label("Summary, you can edit it")
        .return_inserts_newline(true)
        .on_edit(move |state: &mut State| edited_words(state, &edited))
        .on_input_change(|state: &mut State, _: &mut Tx| talk::changed(state))
        .on_focus_change(move |state: &mut State, gained, _: &mut Tx| {
            if let Some(edit) = written(state, &focused) {
                edit.focused = gained;
            }
            if gained {
                super::stop_reading(state);
            }
            talk::changed(state);
        })
        .on_input_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            let plain = !(ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift);
            let cancels = plain && ev.key == Key::Escape;
            if cancels {
                go_back::cancel(state, (&at.0, &at.1), tx);
                tx.focus(composer_key(&at.0), false);
            }
            cancels
        })
}

fn written<'a>(state: &'a mut State, session: &str) -> Option<&'a mut TextEdit> {
    match talk_of(state, session).staged.as_mut()?.summary.as_mut()? {
        Summary::Written(edit) => Some(edit),
        Summary::Coming(_) | Summary::Failed(_) => None,
    }
}

/// The words the summary's field edits. A covered window keeps the field after the chat dropped the
/// go-back, until it draws again: the composer, which gets the keyboard then, stands in.
fn edited_words<'a>(state: &'a mut State, session: &str) -> &'a mut TextEdit {
    match written(state, session).is_some() {
        true => written(state, session).expect("checked above"),
        false => &mut talk_of(state, session).draft,
    }
}

/// What the agent got with the message that went back, when it got a summary.
pub(super) fn sent(row: &Row) -> Option<&str> {
    row.value().get("note").and_then(Value::as_str)
}

/// Names the summary of the go-back keyed `key` among what is tall and what is shown whole.
pub(super) fn fold_key(key: &str) -> String {
    format!("{key}/summary")
}

/// Who got the summary of the go-back `row`, as the title of its card. The agent has no name there
/// once the chat may have changed it.
pub(super) fn told(state: &State, session: &str, chat: &Chat, row: &Row) -> String {
    let mut from = chat.rows().skip_while(|held| held.id() != row.id());
    let same = from.next().is_some()
        && from
            .filter(|row| row.kind() == Some(RowKind::Notice))
            .all(|row| row.value().get("event").and_then(Value::as_str) != Some("model"));
    let agent = same.then(|| writer(state, session)).flatten();
    format!("{} got this summary", as_subject(agent))
}

/// The summary under its go-back, with `said` its words as drawn: three lines of them, and the
/// control that shows the rest when there is `more`.
pub(super) fn got(
    (pane, session, key): (&str, &str, &str),
    id: &str,
    title: String,
    said: El,
    (more, whole): (bool, bool),
    t: &Tokens,
) -> El {
    let base = format!("tile.{pane}.chat.summary.{id}");
    let (pane, session, key) = (pane.to_owned(), session.to_owned(), key.to_owned());
    let toggle = more.then(|| {
        let button = Button::new(if whole { "Show less" } else { "Show all" })
            .look(Look::Quiet)
            .size(Size::Compact)
            .expanded(whole)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                go_back::read_in_place(state, (&pane, &session), &key, tx);
                super::toggle_fold(state, &session, &fold_key(&key));
            })
            .build(t);
        chat_summary_more(El::from(button).key(format!("{base}.all")))
    });
    let words = chat_summary_words(said, !whole, more);
    let parts = [words].into_iter().chain(toggle).collect();
    chat_turn_summary(&base, SummaryTitle::Rests(title), None, parts, t)
}
