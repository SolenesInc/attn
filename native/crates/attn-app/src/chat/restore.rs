use std::sync::Arc;

use attn_protocol::{ChatFileDiff, ChatFileDiffMessage, ChatPointFiles, ChatPointFilesMessage};
use attn_ui::blocks::{chat_line_counts, chat_place_line, chat_place_words};
use attn_ui::system::Look;
use attn_ui::{Tokens, icon};
use rune::{El, Tx};
use serde::de::DeserializeOwned;

use super::place::{Away, act, counted};
use super::sheet;
use super::state_line::is_live;
use super::talk::{self, talk_of};
use crate::State;
use crate::requests::{Answer, Failure};

/// What taking the files back to the place that the screen shows would do.
pub(super) enum Files {
    /// On its way as the answer to this request.
    Coming(String),
    Change(Arc<ChatPointFiles>),
    /// They cannot go back, for this reason.
    Stay(String),
}

impl Files {
    /// Whether a choice to take them back does nothing.
    pub(super) fn stay(&self) -> bool {
        match self {
            Files::Coming(_) => false,
            Files::Change(files) => files.changes == 0,
            Files::Stay(_) => true,
        }
    }

    pub(super) fn changes(&self) -> Option<&Arc<ChatPointFiles>> {
        match self {
            Files::Change(files) => Some(files),
            Files::Coming(_) | Files::Stay(_) => None,
        }
    }
}

/// Whose change of the files is read: what going on from a place would do, or what the message
/// of an entry did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Of {
    Place(i64),
    Restored(i64),
}

impl Of {
    fn named(self) -> (Option<i64>, Option<i64>) {
        match self {
            Of::Place(place) => (Some(place), None),
            Of::Restored(entry) => (None, Some(entry)),
        }
    }
}

fn paged<T: DeserializeOwned>(answer: Answer) -> Result<T, Failure> {
    let reply = answer.settled()?;
    let page = reply.body.get("page").cloned().unwrap_or_default();
    serde_json::from_value(page)
        .map_err(|why| Failure::Refused(format!("the answer could not be read: {why}")))
}

pub(super) fn read_files(
    state: &mut State,
    session: &str,
    (request, of): (String, Of),
    then: impl FnOnce(&mut State, Result<ChatPointFiles, Failure>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let (place, restored) = of.named();
    let message = ChatPointFilesMessage {
        request_id: request.clone(),
        session_id: attn_protocol::SessionID::new(session),
        place,
        restored,
        ..ChatPointFilesMessage::new()
    };
    state.ask_as(
        request,
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| then(state, paged(answer), tx),
        tx,
    );
}

pub(super) fn read_change(
    state: &mut State,
    session: &str,
    (request, of, path): (String, Of, String),
    then: impl FnOnce(&mut State, Result<ChatFileDiff, Failure>, &mut Tx) + 'static,
    tx: &mut Tx,
) {
    let (place, restored) = of.named();
    let message = ChatFileDiffMessage {
        request_id: request.clone(),
        session_id: attn_protocol::SessionID::new(session),
        place,
        restored,
        path,
        ..ChatFileDiffMessage::new()
    };
    state.ask_as(
        request,
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| then(state, paged(answer), tx),
        tx,
    );
}

/// Asks what would happen to the files at the place that the screen shows, unless that is known
/// or the agent still changes them. An answer that did not come before the chat stopped being
/// live is asked for again once it is.
pub(super) fn ask(state: &mut State, session: &str, tx: &mut Tx) {
    let chat = state.facts.chats.get(session);
    let live = chat.is_some_and(|chat| is_live(&state.facts, chat));
    let idle = chat.is_some_and(|chat| talk::idle(chat));
    let request = state.next_request_id();
    let Some(away) = talk_of(state, session).away.as_mut() else {
        return;
    };
    if !live
        && away
            .files
            .as_ref()
            .is_some_and(|files| files.changes().is_none())
    {
        away.files = None;
        talk::changed(state);
        return;
    }
    if !live || !idle || away.files.is_some() {
        return;
    }
    away.files = Some(Files::Coming(request.clone()));
    let of = Of::Place(away.place());
    let (asked_in, asked) = (session.to_owned(), request.clone());
    read_files(
        state,
        session,
        (request, of),
        move |state, read, tx| {
            let away = talk_of(state, &asked_in).away.as_mut();
            let waits = away.filter(
                |away| matches!(&away.files, Some(Files::Coming(request)) if *request == asked),
            );
            if let Some(away) = waits {
                away.files = match read {
                    Ok(files) => Some(Files::Change(Arc::new(files))),
                    Err(Failure::Refused(why)) => Some(Files::Stay(why)),
                    Err(Failure::Lost(_)) => None,
                };
                talk::changed(state);
                state.tick(tx);
            }
        },
        tx,
    );
}

/// The files by their count, or the only one by its name.
pub(super) fn named(files: &ChatPointFiles) -> String {
    match &files.files[..] {
        [file] => file
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&file.path)
            .to_owned(),
        _ => counted(files.changes as usize, "file"),
    }
}

/// What happens to the files, after their name, as they go back or stay.
pub(super) fn told(files: &ChatPointFiles, go_back: bool) -> &'static str {
    match (files.changes == 1, go_back) {
        (true, false) => "stays as it is now",
        (false, false) => "stay as they are now",
        (true, true) => "goes back to this point",
        (false, true) => "go back to this point",
    }
}

pub(super) fn toggle(state: &mut State, session: &str, tx: &mut Tx) {
    if let Some(away) = &mut talk_of(state, session).away {
        away.restores = !away.restores;
        talk::changed(state);
        state.tick(tx);
    }
}

/// The line of the panel about the files, when they differ from those at the place.
pub(super) fn line(
    facts: &attn_client::Facts,
    (pane, session): (&str, &str),
    away: &Away,
    t: &Tokens,
) -> Option<El> {
    let key = format!("tile.{pane}.chat.place.files");
    match away.files.as_ref()? {
        Files::Coming(_) => None,
        Files::Stay(why) => {
            let in_git = (facts.sessions.iter())
                .any(|held| held.id.as_str() == session && held.branch.is_some());
            in_git.then(|| {
                let said = chat_place_words(None, format!("Files stay: {why}"), t);
                chat_place_line(key, &icon::FILE, said, Vec::new(), t)
            })
        }
        Files::Change(files) if files.changes == 0 => None,
        Files::Change(files) => {
            let at = || (pane.to_owned(), session.to_owned());
            let said =
                chat_place_words(Some(named(files)), told(files, away.restores).to_owned(), t)
                    .children(
                        (away.restores)
                            .then(|| chat_line_counts(files.added, files.removed, t))
                            .flatten(),
                    );
            let (shown, turned) = (at(), at());
            let view = act(
                format!("{key}.view"),
                "View changes",
                Look::Quiet,
                t,
                move |state, tx| sheet::show_files(state, (&shown.0, &shown.1), tx),
            );
            let label = match away.restores {
                true => "Keep current files",
                false => "Restore",
            };
            let turn = act(
                format!("{key}.restore"),
                label,
                Look::Plain,
                t,
                move |state, tx| toggle(state, &turned.1, tx),
            );
            Some(chat_place_line(key, &icon::FILE, said, vec![view, turn], t))
        }
    }
}
