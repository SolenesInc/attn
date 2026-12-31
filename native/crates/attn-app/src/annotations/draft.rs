use attn_client::Connection;
use attn_protocol::{
    SessionAnnotationsSubmitMessage, SessionAnnotationsSubmitResultMessage,
    SessionMessagesGetMessage, SessionMessagesGetResultMessage,
};
use attn_ui::system::LongText;
use rune::Tx;

use crate::State;
use crate::draft_keeping::{Kept, follow as follow_draft, save_due, take_daemons};
use crate::terminal::{Anchor, Annotation, Miss, Notice, Outcome, Popup, Transcript, Written};

/// How long a drag that marked nothing says why.
const NOTICE_SECONDS: f64 = 5.0;
/// How long the panel says the marks went before it closes.
const SENT_SECONDS: f64 = 2.2;

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    if state.facts.connection != Connection::Connected {
        return;
    }
    for (id, session) in state.terminals.markings_wanting() {
        fetch_messages(state, &id, &session, tx);
    }
}

/// Follows what is written about each session's messages. Answers whether one changed.
pub(crate) fn keep_drafts(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let (facts, shared) = (state.facts.clone(), state.shared.clone());
    let Some(root) = shared.draft_copies() else {
        return false;
    };
    let mut changed = false;
    let mut due = Vec::new();
    for (session, written) in state.terminals.all_written() {
        if let Some(followed) = follow_draft(written, session, (&facts, root), None, now) {
            changed |= followed.changed;
            due.push((session.to_owned(), followed.due));
        }
    }
    save_due::<Written>(state, due, tx);
    state.terminals.forget_saved();
    if changed {
        state.terminals.redraw();
    }
    changed
}

fn fetch_messages(state: &mut State, id: &str, session: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.wants_messages = false;
    marking.messages_asked += 1;
    let asked = marking.messages_asked;
    let (id, session) = (id.to_owned(), session.to_owned());
    let session_id = attn_protocol::SessionID::new(&session);
    state.ask(
        move |request_id| SessionMessagesGetMessage {
            request_id,
            session_id,
            ..SessionMessagesGetMessage::new()
        },
        move |state, answer, _| {
            let Some(result) = answer.parse::<SessionMessagesGetResultMessage>() else {
                return;
            };
            let Some(marking) = state
                .terminals
                .marking_mut(&id)
                .filter(|m| m.session == session && m.messages_asked == asked)
            else {
                return;
            };
            let transcript = match (result.success, result.status.as_str()) {
                (true, "discovering") => Some(Transcript::Discovering),
                (true, "ready") => Some(Transcript::Ready),
                (true, "unavailable") => Some(Transcript::Unavailable(result.detail.clone())),
                _ => None,
            };
            let Some(transcript) = transcript else {
                let why = result
                    .error
                    .unwrap_or_else(|| format!("an unknown status: {}", result.status));
                eprintln!("attn-app: {session}: message window unavailable: {why}");
                marking.transcript = Transcript::Unreadable(why);
                return;
            };
            marking.transcript = transcript;
            marking.set_messages(result.messages);
        },
        tx,
    );
}

pub(crate) fn comment_field_key(id: &str) -> String {
    format!("terminal.{id}.annotation.field")
}

fn holds_writing(state: &mut State, id: &str, tx: &mut Tx) -> bool {
    let writing = state
        .terminals
        .marking(id)
        .and_then(|m| m.popup.as_ref())
        .is_some_and(|p| p.writing);
    if writing {
        tx.focus_and_reveal(comment_field_key(id), false);
    }
    writing
}

fn open_popup(state: &mut State, id: &str, popup: Popup, tx: &mut Tx) {
    let writing = popup.writing;
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.popup = Some(popup);
    marking.notice = None;
    if writing {
        tx.focus_and_reveal(comment_field_key(id), false);
    }
}

pub(crate) fn anchored(state: &mut State, id: &str, anchor: &Anchor, at: (f32, f32), tx: &mut Tx) {
    if holds_writing(state, id, tx) {
        return;
    }
    let Some(mark) = state
        .terminals
        .marking_mut(id)
        .and_then(|m| m.add(anchor))
        .map(|m| m.id.clone())
    else {
        return;
    };
    open_popup(state, id, Popup::new(mark, at, false, ""), tx);
}

pub(crate) fn opened(state: &mut State, id: &str, mark: &str, at: (f32, f32), tx: &mut Tx) {
    if holds_writing(state, id, tx) {
        return;
    }
    let Some(comment) = state
        .terminals
        .marking(id)
        .and_then(|m| m.mark(mark))
        .map(|m| m.comment.clone())
    else {
        return;
    };
    let writing = !comment.is_empty();
    open_popup(
        state,
        id,
        Popup::new(mark.to_owned(), at, writing, &comment),
        tx,
    );
}

pub(crate) fn missed(state: &mut State, id: &str, miss: Miss, at: (f32, f32), tx: &mut Tx) {
    let until = tx.clock() + NOTICE_SECONDS;
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    let text = match (miss, &marking.transcript) {
        (Miss::OutsideMessages, _) => "Only what the agent wrote can be annotated. This text is the TUI’s own, your own, or from a turn that has scrolled out of the window.".to_owned(),
        (Miss::NoMessages, Transcript::Unreadable(_)) => "No transcript could be read for this session, so there is nothing to annotate. The daemon log names the lookup that failed.".to_owned(),
        (Miss::NoMessages, Transcript::Discovering) => "The agent’s first completed message is still being recorded. Try again in a moment.".to_owned(),
        (Miss::NoMessages, Transcript::Unavailable(detail)) => detail
            .clone()
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "No exact transcript is available for this session.".to_owned()),
        (Miss::NoMessages, Transcript::Ready) => "The agent has not written a message to annotate yet.".to_owned(),
    };
    marking.notice = Some(Notice { text, at, until });
    tx.wake_at(until);
}

pub(crate) fn expire(state: &mut State, now: f64) -> bool {
    state.terminals.expire_notices(now) | state.terminals.expire_outcomes(now)
}

fn close(state: &mut State, id: &str, tx: &mut Tx) {
    if let Some(marking) = state.terminals.marking_mut(id) {
        marking.popup = None;
    }
    tx.blur();
}

pub(crate) fn dismiss(state: &mut State, id: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    let Some(popup) = marking.popup.as_ref() else {
        return;
    };
    let (mark, before) = (popup.mark.clone(), popup.before.clone());
    let Some(annotation) = marking.mark_mut(&mark) else {
        close(state, id, tx);
        return;
    };
    annotation.comment = before;
    if annotation.label.is_empty() && annotation.comment.is_empty() {
        marking.remove(&mark);
    }
    close(state, id, tx);
}

pub(crate) fn pressed_anywhere(state: &mut State, tx: &mut Tx) {
    for id in state.terminals.popups() {
        let Some(popup) = state
            .terminals
            .marking_mut(&id)
            .and_then(|m| m.popup.as_mut())
        else {
            continue;
        };
        if popup.picking {
            popup.picking = false;
            popup.hint = None;
        } else if !popup.writing {
            dismiss(state, &id, tx);
        }
    }
}

pub(crate) fn escape(state: &mut State, tx: &mut Tx) -> bool {
    let Some(id) = state.window.keyboard_terminal(&state.facts) else {
        return false;
    };
    let Some(popup) = state
        .terminals
        .marking_mut(&id)
        .and_then(|m| m.popup.as_mut())
    else {
        return false;
    };
    if popup.picking {
        popup.picking = false;
        popup.hint = None;
        return true;
    }
    dismiss(state, &id, tx);
    true
}

pub(crate) fn pick_label(state: &mut State, id: &str, label: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    let Some(popup) = marking.popup.as_mut() else {
        return;
    };
    popup.picking = false;
    popup.hint = None;
    let (mark, writing) = (popup.mark.clone(), popup.writing);
    let Some(annotation) = marking.mark_mut(&mark) else {
        return;
    };
    annotation.label = if annotation.label == label {
        String::new()
    } else {
        label.to_owned()
    };
    let (bare, uncommented) = (annotation.label.is_empty(), annotation.comment.is_empty());
    if bare && uncommented && !writing {
        marking.remove(&mark);
    }
    if uncommented && !writing {
        close(state, id, tx);
    }
}

pub(crate) fn write(state: &mut State, id: &str, tx: &mut Tx) {
    if let Some(popup) = state
        .terminals
        .marking_mut(id)
        .and_then(|m| m.popup.as_mut())
    {
        popup.writing = true;
        tx.focus_and_reveal(comment_field_key(id), false);
    }
}

pub(crate) fn save_comment(state: &mut State, id: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    let Some(popup) = marking.popup.as_ref() else {
        return;
    };
    let (mark, comment) = (popup.mark.clone(), popup.comment.text.trim().to_owned());
    if let Some(annotation) = marking.mark_mut(&mark) {
        annotation.comment = comment;
        if annotation.comment.is_empty() && annotation.label.is_empty() {
            marking.remove(&mark);
        }
    }
    close(state, id, tx);
}

pub(crate) fn remove(state: &mut State, id: &str, mark: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.remove(mark);
    let shown = marking.popup.as_ref().is_some_and(|p| p.mark == mark);
    if shown {
        close(state, id, tx);
    }
}

pub(crate) fn measured(state: &mut State, id: &str, size: (f32, f32)) -> bool {
    let Some(popup) = state
        .terminals
        .marking_mut(id)
        .and_then(|m| m.popup.as_mut())
    else {
        return false;
    };
    popup.size.replace(size) != Some(size)
}

pub(crate) fn panel_measured(state: &mut State, id: &str, size: (f32, f32)) -> bool {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return false;
    };
    marking.panel_size.replace(size) != Some(size)
}

pub(crate) fn digit(state: &mut State, digit: u32, tx: &mut Tx) -> bool {
    let Some(id) = state.window.keyboard_terminal(&state.facts) else {
        return false;
    };
    let picking = state
        .terminals
        .marking(&id)
        .and_then(|m| m.popup.as_ref())
        .is_some_and(|p| p.picking);
    if !picking {
        return false;
    }
    let index = if digit == 0 { 9 } else { digit as usize - 1 };
    let labels: Vec<_> = crate::annotations::picker_groups()
        .into_iter()
        .flatten()
        .collect();
    if let Some(label) = labels.get(index) {
        pick_label(state, &id, label.id, tx);
    }
    true
}

pub(crate) fn toggle_picker(state: &mut State, id: &str) {
    if let Some(popup) = state
        .terminals
        .marking_mut(id)
        .and_then(|m| m.popup.as_mut())
    {
        popup.picking = !popup.picking;
    }
}

pub(crate) fn hint(state: &mut State, id: &str, hint: Option<&str>) {
    if let Some(popup) = state
        .terminals
        .marking_mut(id)
        .and_then(|m| m.popup.as_mut())
    {
        match hint {
            Some(hint) => popup.hint = Some(hint.to_owned()),
            None => popup.hint = None,
        }
    }
}

impl Popup {
    fn new(mark: String, at: (f32, f32), writing: bool, comment: &str) -> Popup {
        let comment_before = comment.to_owned();
        let mut comment = LongText::new(comment);
        let end = comment.text.len();
        comment.set_caret(end);
        Popup {
            mark,
            at,
            writing,
            comment,
            before: comment_before,
            picking: false,
            hint: None,
            size: None,
            moved: None,
        }
    }
}

pub(crate) fn comment_edited(state: &mut State, id: &str) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    let Some(popup) = marking.popup.as_ref() else {
        return;
    };
    let (mark, comment) = (popup.mark.clone(), popup.comment.text.trim().to_owned());
    if let Some(annotation) = marking.mark_mut(&mark) {
        annotation.comment = comment;
    }
}

pub(crate) fn send_key(state: &mut State, tx: &mut Tx) {
    let Some(id) = state.window.keyboard_terminal(&state.facts) else {
        return;
    };
    let has_marks = state
        .terminals
        .marking(&id)
        .is_some_and(|m| !m.written.marks.is_empty());
    if has_marks {
        send(state, &id, tx);
    }
}

pub(crate) fn send(state: &mut State, id: &str, tx: &mut Tx) {
    let sending_now = state
        .terminals
        .marking(id)
        .is_none_or(|m| m.written.marks.is_empty() || m.outcome == Some(Outcome::Sending));
    let unreachable = state
        .terminals
        .marking(id)
        .is_some_and(|m| crate::outpost::unreachable(state, &m.session).is_some());
    if sending_now || unreachable {
        return;
    }
    let marking = state.terminals.marking_mut(id).expect("checked above");
    if let Some(popup) = marking.popup.take().filter(|p| p.writing) {
        let comment = popup.comment.text.trim().to_owned();
        if let Some(mark) = marking.mark_mut(&popup.mark) {
            mark.comment = comment;
            if mark.comment.is_empty() && mark.label.is_empty() {
                marking.remove(&popup.mark);
            }
        }
    }
    tx.blur();
    let marking = state.terminals.marking_mut(id).expect("checked above");
    let sending = marking.written.marks.clone();
    if sending.is_empty() {
        return;
    }
    let note = marking.written.note.text.trim().to_owned();
    let quoted: Vec<crate::annotations::Quoted> = sending
        .iter()
        .map(|m| crate::annotations::Quoted {
            quote: &m.quote,
            label: &m.label,
            comment: &m.comment,
            start: m.start,
        })
        .collect();
    let text = match crate::annotations::terminal_payload(&quoted, &note) {
        Ok(text) => text,
        Err(why) => {
            marking.outcome = Some(Outcome::Failed(why));
            return;
        }
    };
    marking.outcome = Some(Outcome::Sending);
    let session = marking.session.clone();
    let (id, session_id) = (id.to_owned(), attn_protocol::SessionID::new(&session));
    state.ask(
        move |request_id| SessionAnnotationsSubmitMessage {
            request_id,
            session_id,
            text,
            ..SessionAnnotationsSubmitMessage::new()
        },
        move |state, answer, tx| {
            let result = answer.parse::<SessionAnnotationsSubmitResultMessage>();
            sent(state, &id, &session, result, &sending, &note, tx);
        },
        tx,
    );
}

fn sent(
    state: &mut State,
    id: &str,
    session: &str,
    result: Option<SessionAnnotationsSubmitResultMessage>,
    sending: &[Annotation],
    note: &str,
    tx: &mut Tx,
) {
    let outcome = match &result {
        None => Some(Outcome::Failed("Send failed".into())),
        Some(r) if !r.success && r.status == "skipped_pending_approval" => Some(Outcome::Skipped),
        Some(r) if !r.success => Some(Outcome::Failed(
            r.error
                .clone()
                .unwrap_or_else(|| "Session annotation send failed".into()),
        )),
        Some(r) if r.status != "delivered" => Some(Outcome::Failed(
            "The session did not take the feedback. Nothing was sent.".into(),
        )),
        Some(_) => None,
    };
    let delivered = outcome.is_none();
    if delivered {
        let stored = (state.facts.drafts).get(&Written::KIND, session).cloned();
        let written = state.terminals.written_or_parted(session);
        take_daemons(written, stored.as_deref());
        written.spend(sending, note);
    }
    let Some(marking) = state
        .terminals
        .marking_mut(id)
        .filter(|m| m.session == session)
    else {
        return;
    };
    if let Some(outcome) = outcome {
        marking.outcome = Some(outcome);
        return;
    }
    let until = tx.clock() + SENT_SECONDS;
    marking.outcome = Some(Outcome::Sent {
        count: sending.len(),
        kept: marking.written.marks.len(),
        until,
    });
    tx.wake_at(until);
}

impl Written {
    /// Lets go of what a send delivered, and keeps what was changed since.
    fn spend(&mut self, sent: &[Annotation], note: &str) {
        self.marks.retain(|mark| {
            !(sent.iter())
                .any(|s| s.id == mark.id && s.label == mark.label && s.comment == mark.comment)
        });
        if !note.is_empty() && self.note.text.trim() == note {
            self.note = LongText::default();
        }
    }
}

pub(crate) fn open_card(state: &mut State, id: &str, mark: &str, at: (f32, f32), tx: &mut Tx) {
    if holds_writing(state, id, tx) {
        return;
    }
    let Some(comment) = state
        .terminals
        .marking(id)
        .and_then(|m| m.mark(mark))
        .map(|m| m.comment.clone())
    else {
        return;
    };
    open_popup(
        state,
        id,
        Popup::new(mark.to_owned(), at, true, &comment),
        tx,
    );
}

pub(crate) fn remove_card(state: &mut State, id: &str, mark: &str) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.remove(mark);
    if marking.popup.as_ref().is_some_and(|p| p.mark == mark) {
        marking.popup = None;
    }
}
