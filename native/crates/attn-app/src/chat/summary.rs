use attn_client::Chat;
use attn_protocol::{ChatNoteMessage, ChatResultMessage};
use attn_ui::blocks::{chat_place_line, chat_place_words};
use attn_ui::system::{Button, Look, Size};
use attn_ui::{Tokens, icon};
use rune::{El, TextEdit, Tx};

use super::place::{Away, act, counted};
use super::sheet;
use super::talk::{self, composer_key, talk_of};
use crate::State;
use crate::requests::Answer;

/// What the chat's agent writes about the messages that it forgets, for the message that goes on
/// from another place. The protocol calls it a note.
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

    /// What the agent gets of it.
    pub(super) fn said(&self) -> Option<String> {
        match self {
            Summary::Written(edit) => Some(edit.text.trim().to_owned()).filter(|s| !s.is_empty()),
            Summary::Coming(_) | Summary::Failed(_) => None,
        }
    }
}

fn ask(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    let request = state.next_request_id();
    let Some(away) = &mut talk_of(state, session).away else {
        return;
    };
    away.summary = Some(Summary::Coming(request.clone()));
    let message = ChatNoteMessage {
        request_id: request.clone(),
        session_id: attn_protocol::SessionID::new(session),
        place: away.place(),
        ..ChatNoteMessage::new()
    };
    talk::changed(state);
    tx.focus_and_reveal(composer_key(pane), false);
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
            let away = talk_of(state, &asked_in).away.as_mut();
            let waits = away.filter(
                |away| matches!(&away.summary, Some(Summary::Coming(request)) if *request == asked),
            );
            if let Some(away) = waits {
                away.summary = Some(summary);
                talk::changed(state);
                state.tick(tx);
            }
        },
        tx,
    );
    state.tick(tx);
}

pub(super) fn remove(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    if let Some(away) = &mut talk_of(state, session).away {
        away.summary = None;
        talk::changed(state);
        tx.focus_and_reveal(composer_key(pane), false);
        state.tick(tx);
    }
}

/// The line of the panel about the `left` messages that the agent forgets.
pub(super) fn line(
    (pane, session): (&str, &str),
    chat: &Chat,
    away: &Away,
    left: usize,
    t: &Tokens,
) -> El {
    let key = format!("tile.{pane}.chat.place.summary");
    let messages = counted(left, "message");
    let at = || (pane.to_owned(), session.to_owned());
    let dropped = |label: &'static str| {
        let at = at();
        act(
            format!("{key}.remove"),
            label,
            Look::Quiet,
            t,
            move |state, tx| remove(state, (&at.0, &at.1), tx),
        )
    };
    let add = || {
        let button = Button::new("Add a summary").size(Size::Compact);
        let button = match talk::idle(chat) {
            false => button.unavailable("A summary can be written once the agent is done"),
            true => {
                let at = at();
                button
                    .on_press(move |state: &mut State, tx: &mut Tx| ask(state, (&at.0, &at.1), tx))
            }
        };
        El::from(button.build(t)).key(format!("{key}.ask"))
    };
    let writes = chat.state().and_then(|s| s.get("writesNotes")?.as_bool());
    let offer = || match writes {
        Some(true) => vec![add()],
        _ => Vec::new(),
    };
    let (said, acts) = match &away.summary {
        None => {
            let said = format!("The agent forgets {messages}");
            (chat_place_words(None, said, t), offer())
        }
        Some(Summary::Failed(why)) => {
            let said = format!("No summary: {why}");
            (chat_place_words(None, said, t).role("status"), offer())
        }
        Some(Summary::Coming(_)) => {
            let said = format!("Summarizing {messages}…");
            (
                chat_place_words(None, said, t).role("status"),
                vec![dropped("Cancel")],
            )
        }
        Some(Summary::Written(edit)) => {
            let first = edit.text.trim().trim_start_matches("- ");
            let first = super::minimap::words_in_short(first);
            let at = at();
            let change = act(
                format!("{key}.edit"),
                "Edit",
                Look::Plain,
                t,
                move |state, tx| sheet::show_summary(state, (&at.0, &at.1), tx),
            );
            (
                chat_place_words(Some("Summary:".to_owned()), first, t),
                vec![dropped("Remove"), change],
            )
        }
    };
    chat_place_line(key, &icon::MESSAGE, said, acts, t)
}
