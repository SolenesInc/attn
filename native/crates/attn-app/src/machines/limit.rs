//! The dialog that gives one agent a memory limit of its own, or the normal one again.

use attn_protocol::{SessionID, SessionMemoryLimitResultMessage, SetSessionMemoryLimitMessage};
use attn_tile::Data;
use rune::Tx;

use super::processes::{self, Limit};
use crate::State;
use crate::dialog::{self, Check, Dialog, Ticket};
use crate::focus::FocusReturn;
use crate::requests::Answer;

/// Asks for the limit of the agent `session` on the machine `host`, which it has as `limit`.
pub(super) fn ask(state: &mut State, session: &str, host: &str, limit: Limit, tx: &mut Tx) {
    let own = limit.own.then_some(limit.bytes);
    let session = SessionID::new(session);
    let asked = session.clone();
    let (on, host) = (host.to_owned(), host.to_owned());
    dialog::open_checked(
        state,
        FocusReturn::from_tx(tx),
        move |state| asks(state, &asked, own, &on),
        move |state, ticket, answer, tx| {
            let given = answer.value().as_f64().map(|bytes| bytes as i64);
            if given == own {
                return Check::Accept;
            }
            set(state, ticket, session.clone(), given, host.clone(), tx);
            Check::Wait
        },
        tx,
    );
}

fn said(bytes: i64) -> String {
    attn_values::said(bytes.unsigned_abs())
}

/// The size `bytes` as text that reads back as the same size.
fn exactly(bytes: i64) -> String {
    let short = said(bytes);
    match attn_values::parse_size(&short) == Some(bytes as f64) {
        true => short,
        false => format!("{} MB", bytes as f64 / 1e6),
    }
}

fn asks(state: &State, session: &SessionID, own: Option<i64>, host: &str) -> Option<Dialog> {
    let found = state.facts.sessions.iter().find(|s| &s.id == session)?;
    let name = crate::sidebar::model::display_name(found, &state.facts.harnesses);
    let normal = match processes::normal_limit(&state.window.profile.machines, host) {
        Some(bytes) => format!("{}, the normal limit", said(bytes)),
        None => "The normal limit".to_owned(),
    };
    Some(
        Dialog::confirm("Memory limit", "Save")
            .text(format!(
                "Set how much memory “{name}” and everything it runs can use until the agent \
                 closes. Leave the field empty for the normal limit."
            ))
            .busy("Saving…")
            .field([
                ("label", Data::from("Limit")),
                ("placeholder", Data::from(normal)),
                ("value", Data::from(own.map(exactly).unwrap_or_default())),
                ("type", Data::from("size")),
            ]),
    )
}

fn set(
    state: &mut State,
    ticket: Ticket,
    session_id: SessionID,
    limit: Option<i64>,
    host: String,
    tx: &mut Tx,
) {
    state.ask(
        |request_id| SetSessionMemoryLimitMessage {
            request_id,
            session_id,
            limit: limit.map(exactly),
            ..SetSessionMemoryLimitMessage::new()
        },
        move |state, answer: Answer, tx| {
            let made = match answer.parse::<SessionMemoryLimitResultMessage>() {
                Some(made) if made.success => Ok(()),
                Some(refused) => Err(refused.error.unwrap_or_default()),
                None => answer.outcome().map(|_| ()),
            };
            processes::request_host(state, &host, tx.clock(), tx);
            dialog::reply(state, ticket, made, tx);
        },
        tx,
    );
}
