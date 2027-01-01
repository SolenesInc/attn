use std::collections::HashMap;

use attn_client::Chat;
use attn_protocol::{ChatBackgroundMessage, ChatCallAct, ChatStopMessage, SessionID};
use attn_ui::system::{IconSize, Size, icon_button};
use attn_ui::{Tokens, icon};
use rune::{El, Tx};
use serde_json::Value;

use super::talk::{changed, clear_refused, refuse};
use crate::State;
use crate::requests::Failure;

/// What the person asked of calls, by call, until the call no longer offers it.
pub(super) type Asked = HashMap<String, ChatCallAct>;

/// What home says the person can do now with the call of a row or of a task in the background.
pub(super) fn offered(work: &Value) -> Vec<ChatCallAct> {
    let can = work.get("can").and_then(Value::as_array);
    let can = can.into_iter().flatten().filter_map(Value::as_str);
    let can: Vec<&str> = can.collect();
    [ChatCallAct::Background, ChatCallAct::Stop]
        .into_iter()
        .filter(|act| can.contains(&act.as_str()))
        .collect()
}

pub(super) fn forget_done(asked: &mut Asked, chat: &Chat) {
    let tasks = super::state_line::background_tasks(chat);
    asked.retain(|call, act| {
        let task = (tasks.iter())
            .find(|task| task.get("id").and_then(Value::as_str) == Some(call.as_str()));
        match task {
            Some(task) => offered(task).contains(act),
            None => (chat.shown().chain(chat.rows()))
                .any(|row| row.id() == call && offered(row.value()).contains(act)),
        }
    });
}

/// One button for each of `acts`. `named` says which call it is to who cannot see the row.
pub(super) fn buttons(
    (pane, session, call): (&str, &str, &str),
    place: &str,
    acts: &[ChatCallAct],
    named: &str,
    asked: bool,
    t: &Tokens,
) -> Vec<El> {
    let button = |act: &ChatCallAct| {
        let (drawn, said) = match act {
            ChatCallAct::Background => (&icon::BACKGROUND, "Move to background"),
            ChatCallAct::Stop => (&icon::STOP_SOLID, "Stop"),
            ChatCallAct::Unrecognized(_) => return None,
        };
        let (session, call, asks) = (session.to_owned(), call.to_owned(), act.clone());
        let button = icon_button(
            format!("tile.{pane}.chat.{place}.{}.{call}", act.as_str()),
            format!("{said}: {named}"),
            drawn,
            IconSize::Small,
        )
        .size(Size::Small)
        .help(said)
        .disabled(asked)
        .on_press(move |state: &mut State, tx: &mut Tx| ask(state, &session, &call, &asks, tx))
        .build(t);
        Some(El::from(button))
    };
    acts.iter().filter_map(button).collect()
}

fn ask(state: &mut State, session: &str, call: &str, act: &ChatCallAct, tx: &mut Tx) {
    let Some(tile) = state.window.desk.chats.tiles.get_mut(session) else {
        return;
    };
    if tile.asked.contains_key(call) {
        return;
    }
    tile.asked.insert(call.to_owned(), act.clone());
    changed(state);
    clear_refused(state, session);
    let (owner, of) = (session.to_owned(), call.to_owned());
    let failed = match act {
        ChatCallAct::Background => "Could not move it to the background",
        _ => "Could not stop it",
    };
    let then = move |state: &mut State, answer: crate::requests::Answer, tx: &mut Tx| {
        let Err(why) = answer.settled() else {
            return;
        };
        if let Some(tile) = state.window.desk.chats.tiles.get_mut(&owner) {
            tile.asked.remove(&of);
        }
        match why {
            Failure::Refused(why) => refuse(state, &owner, why, ""),
            Failure::Lost(why) => refuse(state, &owner, failed, why),
        }
        state.tick(tx);
    };
    let (session_id, call) = (SessionID::new(session), call.to_owned());
    match act {
        ChatCallAct::Background => state.ask(
            |request_id| ChatBackgroundMessage {
                request_id,
                session_id,
                call,
                ..ChatBackgroundMessage::new()
            },
            then,
            tx,
        ),
        _ => state.ask(
            |request_id| ChatStopMessage {
                request_id,
                session_id,
                call: Some(call),
                ..ChatStopMessage::new()
            },
            then,
            tx,
        ),
    }
}
