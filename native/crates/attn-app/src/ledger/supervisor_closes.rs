//! The way back from a close the attention supervisor made: a notice that names the agent and
//! offers Resume, and the Resume of its item in the notifications panel.

use attn_protocol::SessionLedgerEntry;
use rune::Tx;

use super::reopen::{self, Reopened};
use crate::State;
use crate::action::Action;

const SUPERVISOR: &str = "supervisor";

/// Offers Resume for the newest close the supervisor made in the selected profile since the last
/// one this took in.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let closes = &state.facts.closes;
    let seen = std::mem::replace(&mut state.window.told_closes, closes.seq);
    let profile = &state.facts.profiles.selected;
    let Some(entry) = closes
        .since(seen)
        .unwrap_or(&closes.recent)
        .iter()
        .rev()
        .find(|e| e.closed_by.as_deref() == Some(SUPERVISOR) && &e.profile_id == profile)
    else {
        return;
    };
    let text = format!("attn closed {}", super::title(&state.facts, entry));
    let action = Action::ResumeSession {
        session: entry.id.clone(),
    };
    state.window.notify_offering_for(
        text,
        "Resume",
        action,
        crate::shell::REOPEN_NOTICE_SECONDS,
        tx,
    );
}

/// Resumes `session`, which the supervisor closed, onto a desktop, also when this app never heard
/// of the close, as after a restart.
pub(crate) fn reopen(state: &mut State, session: &str, tx: &mut Tx) {
    let entry: Option<SessionLedgerEntry> = state
        .facts
        .closes
        .recent
        .iter()
        .rev()
        .find(|e| e.id == session)
        .cloned();
    let Some(entry) = entry else {
        reopen::ask(
            state,
            session.to_owned(),
            "reopen".into(),
            |state, answer, tx| match answer {
                Reopened::Shown(session) => {
                    crate::dispatch(state, Action::OpenAgent { session }, tx);
                }
                Reopened::Refused { why, .. } => state.window.notify(why, tx),
            },
            tx,
        );
        return;
    };
    super::resume(state, entry, "reopen".into(), tx);
}
