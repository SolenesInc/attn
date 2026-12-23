use attn_client::Connection;
use attn_protocol::{
    SessionAnnotationsClearMessage, SessionAnnotationsClearResultMessage,
    SessionAnnotationsGetMessage, SessionAnnotationsGetResultMessage,
    SessionAnnotationsSaveMessage, SessionAnnotationsSaveResultMessage,
    SessionAnnotationsSubmitMessage, SessionAnnotationsSubmitResultMessage,
    SessionMessagesGetMessage, SessionMessagesGetResultMessage,
};
use attn_ui::system::LongText;
use rune::Tx;

use crate::State;
use crate::terminal::{Anchor, Annotation, Miss, Notice, Outcome, Popup, Transcript};

/// How long a drag that marked nothing says why.
const NOTICE_SECONDS: f64 = 5.0;
/// How long typing in the note pauses before the note is saved: measured to clear an ordinary gap
/// between keystrokes, 100 to 250 ms.
const NOTE_PAUSE: f64 = 0.4;
/// How long the panel says the marks went before it closes.
const SENT_SECONDS: f64 = 2.2;

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    if state.facts.connection != Connection::Connected {
        return;
    }
    for (id, session, messages, draft) in state.terminals.markings_wanting() {
        if messages {
            fetch_messages(state, &id, &session, tx);
        }
        if draft {
            fetch_draft(state, &id, &session, tx);
        }
    }
}

fn fetch_messages(state: &mut State, id: &str, session: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.wants_messages = false;
    marking.messages_asked += 1;
    let asked = marking.messages_asked;
    let (id, session) = (id.to_owned(), session.to_owned());
    let session_id = session.clone();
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

fn fetch_draft(state: &mut State, id: &str, session: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.wants_draft = false;
    let (id, session) = (id.to_owned(), session.to_owned());
    let session_id = session.clone();
    state.ask(
        move |request_id| SessionAnnotationsGetMessage {
            request_id,
            session_id,
            ..SessionAnnotationsGetMessage::new()
        },
        move |state, answer, _| {
            let Some(stored) = answer
                .parse::<SessionAnnotationsGetResultMessage>()
                .filter(|r| r.success)
            else {
                return;
            };
            if let Some(marking) = state
                .terminals
                .marking_mut(&id)
                .filter(|m| m.session == session)
            {
                marking.hydrate(
                    &stored.annotations,
                    stored.note.as_deref().unwrap_or(""),
                    stored.generation,
                );
            }
        },
        tx,
    );
}

pub(crate) fn persist(state: &mut State, id: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.generation += 1;
    marking.save_due = None;
    let save = SessionAnnotationsSaveMessage {
        session_id: marking.session.clone(),
        annotations: marking.marks.iter().map(|m| m.wire()).collect(),
        note: Some(marking.note.text.clone()),
        generation: marking.generation,
        ..SessionAnnotationsSaveMessage::new()
    };
    let (id, session) = (id.to_owned(), marking.session.clone());
    state.ask(
        move |request_id| SessionAnnotationsSaveMessage { request_id, ..save },
        move |state, answer, tx| {
            let stale = answer
                .parse::<SessionAnnotationsSaveResultMessage>()
                .is_some_and(|r| !r.success && r.stale == Some(true));
            if stale {
                fetch_draft(state, &id, &session, tx);
            }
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
        tx.focus(comment_field_key(id), false);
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
        tx.focus(comment_field_key(id), false);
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
    state.terminals.expire_notices(now)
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
    let restored = annotation.comment != before;
    annotation.comment = before;
    let empty = annotation.label.is_empty() && annotation.comment.is_empty();
    if empty {
        marking.remove(&mark);
    }
    if restored || empty {
        persist(state, id, tx);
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
    persist(state, id, tx);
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
        tx.focus(comment_field_key(id), false);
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
    persist(state, id, tx);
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
    persist(state, id, tx);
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

pub(crate) fn edited(state: &mut State, id: &str, tx: &mut Tx) {
    let due = tx.clock() + NOTE_PAUSE;
    if let Some(marking) = state.terminals.marking_mut(id) {
        marking.save_due = Some(due);
        tx.wake_at(due);
    }
}

pub(crate) fn comment_edited(state: &mut State, id: &str, tx: &mut Tx) {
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
    edited(state, id, tx);
}

pub(crate) fn flush(state: &mut State, id: &str, tx: &mut Tx) {
    let waiting = state
        .terminals
        .marking(id)
        .is_some_and(|m| m.save_due.is_some());
    if waiting {
        persist(state, id, tx);
    }
}

pub(crate) fn due(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    let (notes, sent) = state.terminals.annotations_due(now);
    for id in &notes {
        flush(state, id, tx);
    }
    !notes.is_empty() || sent
}

pub(crate) fn send_key(state: &mut State, tx: &mut Tx) {
    let Some(id) = state.window.keyboard_terminal(&state.facts) else {
        return;
    };
    let has_marks = state
        .terminals
        .marking(&id)
        .is_some_and(|m| !m.marks.is_empty());
    if has_marks {
        send(state, &id, tx);
    }
}

pub(crate) fn send(state: &mut State, id: &str, tx: &mut Tx) {
    let sending_now = state
        .terminals
        .marking(id)
        .is_none_or(|m| m.marks.is_empty() || m.outcome == Some(Outcome::Sending));
    let unreachable = state
        .terminals
        .marking(id)
        .is_some_and(|m| crate::outpost::unreachable(state, &m.session).is_some());
    if sending_now || unreachable {
        return;
    }
    let marking = state.terminals.marking_mut(id).expect("checked above");
    let mut edited = false;
    if let Some(popup) = marking.popup.take().filter(|p| p.writing) {
        let comment = popup.comment.text.trim().to_owned();
        if let Some(mark) = marking.mark_mut(&popup.mark) {
            edited = mark.comment != comment;
            mark.comment = comment;
            if mark.comment.is_empty() && mark.label.is_empty() {
                marking.remove(&popup.mark);
                edited = true;
            }
        }
    }
    if marking.save_due.is_some() || edited {
        persist(state, id, tx);
    }
    tx.blur();
    let marking = state.terminals.marking_mut(id).expect("checked above");
    let sending = marking.marks.clone();
    if sending.is_empty() {
        return;
    }
    let note = marking.note.text.trim().to_owned();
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
    let (id, session_id) = (id.to_owned(), session.clone());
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
    let Some(marking) = state
        .terminals
        .marking_mut(id)
        .filter(|m| m.session == session)
    else {
        if outcome.is_none() {
            keep_unsent(state, session, sending, note, tx);
        }
        return;
    };
    if let Some(outcome) = outcome {
        marking.outcome = Some(outcome);
        return;
    }
    let delivered = delivered_unchanged(&marking.marks, sending);
    marking.marks.retain(|m| !delivered.contains(&m.id));
    if !note.is_empty() && marking.note.text.trim() == note {
        marking.note = LongText::default();
    }
    let kept = marking.marks.len();
    let until = tx.clock() + SENT_SECONDS;
    marking.outcome = Some(Outcome::Sent {
        count: sending.len(),
        kept,
        until,
    });
    tx.wake_at(until);
    if kept > 0 || !marking.note.text.trim().is_empty() {
        persist(state, id, tx);
        return;
    }
    marking.generation += 1;
    let (generation, id) = (marking.generation, id.to_owned());
    let session_id = session.to_owned();
    state.ask(
        move |request_id| SessionAnnotationsClearMessage {
            request_id,
            session_id,
            generation,
            ..SessionAnnotationsClearMessage::new()
        },
        move |state, answer, _| {
            let Some(cleared) = answer.parse::<SessionAnnotationsClearResultMessage>() else {
                return;
            };
            if let Some(marking) = state.terminals.marking_mut(&id) {
                marking.generation = marking.generation.max(cleared.generation);
            }
        },
        tx,
    );
}

fn delivered_unchanged(current: &[Annotation], sent: &[Annotation]) -> Vec<String> {
    current
        .iter()
        .filter(|m| {
            sent.iter()
                .any(|s| s.id == m.id && s.label == m.label && s.comment == m.comment)
        })
        .map(|m| m.id.clone())
        .collect()
}

fn keep_unsent(state: &mut State, session: &str, sending: &[Annotation], note: &str, tx: &mut Tx) {
    let (sending, note) = (sending.to_vec(), note.to_owned());
    let (session, session_id) = (session.to_owned(), session.to_owned());
    state.ask(
        move |request_id| SessionAnnotationsGetMessage {
            request_id,
            session_id,
            ..SessionAnnotationsGetMessage::new()
        },
        move |state, answer, tx| {
            let Some(stored) = answer
                .parse::<SessionAnnotationsGetResultMessage>()
                .filter(|r| r.success)
            else {
                return;
            };
            let mut marking = crate::terminal::Marking::new(session.clone());
            let stored_note = stored.note.clone().unwrap_or_default();
            marking.hydrate(&stored.annotations, &stored_note, stored.generation);
            let delivered = delivered_unchanged(&marking.marks, &sending);
            let kept: Vec<_> = marking
                .marks
                .iter()
                .filter(|m| !delivered.contains(&m.id))
                .map(Annotation::wire)
                .collect();
            let note = if !note.is_empty() && stored_note.trim() == note {
                String::new()
            } else {
                stored_note
            };
            let save = SessionAnnotationsSaveMessage {
                session_id: session.clone(),
                annotations: kept,
                note: Some(note),
                generation: stored.generation + 1,
                ..SessionAnnotationsSaveMessage::new()
            };
            state.ask(
                move |request_id| SessionAnnotationsSaveMessage { request_id, ..save },
                |_, _, _| {},
                tx,
            );
        },
        tx,
    );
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

pub(crate) fn remove_card(state: &mut State, id: &str, mark: &str, tx: &mut Tx) {
    let Some(marking) = state.terminals.marking_mut(id) else {
        return;
    };
    marking.remove(mark);
    if marking.popup.as_ref().is_some_and(|p| p.mark == mark) {
        marking.popup = None;
    }
    persist(state, id, tx);
}
