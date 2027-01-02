//! The context cap prompt: the token budget an agent compacts at, which
//! the daemon applies by reloading the agent.

use attn_protocol::{
    Session, SessionContextWindowCapResultMessage, SessionID, SetSessionContextWindowCapMessage,
};
use attn_tile::Data;
use rune::Tx;

use crate::State;
use crate::dialog::{self, Check, Dialog, Ticket};
use crate::focus::FocusReturn;
use crate::sidebar::model::display_name;

pub(crate) fn open(state: &mut State, session: &SessionID, tx: &mut Tx) {
    let Some(current) = found(state, session).map(cap_of) else {
        return;
    };
    let (asked, capped) = (session.clone(), session.clone());
    dialog::open_checked(
        state,
        FocusReturn::from_tx(tx),
        move |state| asks(state, &asked, current),
        move |state, ticket, answer, tx| {
            let cap = answer.value().as_f64().unwrap_or(0.0) as i64;
            save(state, ticket, capped.clone(), cap, tx)
        },
        tx,
    );
}

fn found<'a>(state: &'a State, session: &SessionID) -> Option<&'a Session> {
    state.facts.sessions.iter().find(|s| &s.id == session)
}

fn cap_of(session: &Session) -> i64 {
    session.context_window_cap.unwrap_or(0)
}

fn asks(state: &State, session: &SessionID, current: i64) -> Option<Dialog> {
    let name = display_name(found(state, session)?, &state.facts.harnesses);
    let value = match current {
        0 => String::new(),
        cap => cap.to_string(),
    };
    let text = format!(
        "Cap the context window of “{name}” so it compacts at this many tokens. Blank means no cap. \
         Saving reloads the agent to apply it: the conversation is resumed, but anything mid-turn \
         is lost."
    );
    Some(
        Dialog::confirm("Context window cap", "Save")
            .text(text)
            .busy("Saving…")
            .field([
                ("label", Data::from("Cap in tokens")),
                ("placeholder", Data::from("e.g. 800000 — blank for no cap")),
                ("value", Data::from(value)),
                ("type", Data::from("integer")),
                ("min", Data::Integer(0)),
            ]),
    )
}

fn save(state: &mut State, ticket: Ticket, session: SessionID, cap: i64, tx: &mut Tx) -> Check {
    if found(state, &session).is_some_and(|found| cap_of(found) == cap) {
        return Check::Accept;
    }
    let command = SetSessionContextWindowCapMessage {
        session_id: session.clone(),
        cap,
        ..SetSessionContextWindowCapMessage::new()
    };
    state.ask_as(
        attn_client::context_cap_id(session.as_str()),
        &command,
        move |state, answer, tx| {
            let made = match answer.parse::<SessionContextWindowCapResultMessage>() {
                Some(made) if made.success => Ok(()),
                refused => Err(refused
                    .and_then(|refused| refused.error)
                    .filter(|why| !why.is_empty())
                    .unwrap_or_else(|| "Setting the cap failed".into())),
            };
            dialog::reply(state, ticket, made, tx);
        },
        tx,
    );
    Check::Wait
}
