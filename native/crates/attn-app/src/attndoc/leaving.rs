use attn_protocol::{DocBlockCloseMessage, DocBlockOpsMessage, DocBlockRefusedMessage};

use super::session::{BlockOtSession, OnOpsOutcome};
use crate::State;

struct Leaving {
    label: String,
    session: BlockOtSession,
}

#[derive(Default)]
pub(crate) struct LeavingDocs(Vec<Leaving>);

pub(crate) fn close_remote(state: &mut State, doc: String, client: String) {
    let _ = state.daemon.send(&DocBlockCloseMessage {
        doc,
        client,
        ..DocBlockCloseMessage::new()
    });
}

#[must_use]
pub(crate) fn close_once_answered(
    state: &mut State,
    label: String,
    mut session: BlockOtSession,
) -> bool {
    let waits = session.awaits_answer();
    if waits {
        state.leaving_docs.0.push(Leaving { label, session });
    } else if let Some((doc, client)) = session.mark_detached() {
        close_remote(state, doc, client);
    }
    waits
}

pub(crate) fn receive(state: &mut State, reply: &attn_client::Reply) -> bool {
    if reply.request_id != attn_client::LIVE_DOC_ID {
        return false;
    }
    match reply.event.as_str() {
        "doc_block_ops" => reply
            .parse::<DocBlockOpsMessage>()
            .is_some_and(|msg| on_ops(state, &msg)),
        "doc_block_refused" => reply
            .parse::<DocBlockRefusedMessage>()
            .is_some_and(|msg| on_refused(state, &msg)),
        _ => false,
    }
}

pub(crate) fn disconnected(state: &mut State) {
    for left in std::mem::take(&mut state.leaving_docs.0) {
        say_unkept(state, &left, "the connection was lost");
    }
}

fn position(state: &State, doc: &str, client: &str) -> Option<usize> {
    state
        .leaving_docs
        .0
        .iter()
        .position(|left| left.session.matches(doc, client))
}

fn on_ops(state: &mut State, msg: &DocBlockOpsMessage) -> bool {
    let Some(at) = position(state, &msg.doc, &msg.client) else {
        return false;
    };
    let session = &mut state.leaving_docs.0[at].session;
    if matches!(session.on_ops(msg), OnOpsOutcome::NeedsReattach) {
        stop(state, at, "the document changed meanwhile");
        return true;
    }
    if let Some(next) = session.next_message() {
        let _ = state.daemon.send(&next);
    } else if !session.has_pending() {
        close(state, at);
    }
    true
}

fn on_refused(state: &mut State, msg: &DocBlockRefusedMessage) -> bool {
    let Some(at) = position(state, &msg.doc, &msg.client) else {
        return false;
    };
    if state.leaving_docs.0[at].session.on_refused(msg).is_some() {
        stop(state, at, &msg.error);
    }
    true
}

fn close(state: &mut State, at: usize) -> Leaving {
    let mut left = state.leaving_docs.0.remove(at);
    if let Some((doc, client)) = left.session.mark_detached() {
        close_remote(state, doc, client);
    }
    left
}

fn stop(state: &mut State, at: usize, why: &str) {
    let left = close(state, at);
    say_unkept(state, &left, why);
}

fn say_unkept(state: &State, left: &Leaving, why: &str) {
    let said = format!("Could not keep your edit of {}: {why}", left.label);
    let mut shared = state.shared.notebook.lock().unwrap();
    shared.unkept.push(said);
    shared.revision += 1;
    drop(shared);
    state.shared.wake_main();
}
