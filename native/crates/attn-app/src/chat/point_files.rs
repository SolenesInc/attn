use attn_client::Reply;
use attn_protocol::{ChatPointFilesMessage, ChatResultMessage};
use attn_ui::blocks::chat_files_mark;
use attn_ui::system::{Button, IconSize, Size};
use attn_ui::{Tokens, icon};
use rune::{El, Tx};

use super::talk::{self, composer_key, talk_of};
use crate::State;
use crate::desktop::provenance::capitalized;
use crate::requests::Answer;

/// What taking the files back to the chosen message would do.
pub(super) enum Files {
    /// On its way as the answer to this request.
    Coming(String),
    Change {
        changes: i64,
        /// The lines written since the message, and those taken out.
        lines: (i64, i64),
        left_out: i64,
    },
    /// The agent still works, so nobody can say yet what taking them back would change.
    Moving { left_out: i64 },
    /// They cannot go back, for this reason.
    Stay(String),
}

impl Files {
    fn of(reply: &Reply, at_rest: bool) -> Option<Files> {
        let files = reply.parse::<ChatResultMessage>()?.files?;
        Some(match at_rest {
            true => Files::Change {
                changes: files.changes,
                lines: (files.removed, files.added),
                left_out: files.left_out,
            },
            false => Files::Moving {
                left_out: files.left_out,
            },
        })
    }

    pub(super) fn stay(&self) -> bool {
        matches!(self, Files::Stay(_) | Files::Change { changes: ..1, .. })
    }
}

pub(super) fn counted(files: i64) -> String {
    match files {
        1 => "1 file".to_owned(),
        files => format!("{files} files"),
    }
}

/// Asks what would happen to the files at the chosen message, unless that is known.
pub(super) fn ask(state: &mut State, session: &str, tx: &mut Tx) {
    let request = state.next_request_id();
    let staged = talk_of(state, session).staged.as_mut();
    let Some(staged) = staged.filter(|staged| staged.files.is_none()) else {
        return;
    };
    staged.files = Some(Files::Coming(request.clone()));
    let message = ChatPointFilesMessage {
        request_id: request.clone(),
        session_id: session.to_owned(),
        back_to: Some(staged.point().entry()),
        ..ChatPointFilesMessage::new()
    };
    let (asked_in, asked) = (session.to_owned(), request.clone());
    state.ask_as(
        request,
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let at_rest = (state.facts.chats.get(&asked_in)).is_some_and(|chat| talk::idle(chat));
            let files = match answer.outcome() {
                Ok(reply) => Files::of(&reply, at_rest)
                    .unwrap_or_else(|| Files::Stay("The answer said nothing about them".into())),
                Err(why) => Files::Stay(why),
            };
            let staged = talk_of(state, &asked_in).staged.as_mut();
            let waits = staged.filter(
                |staged| matches!(&staged.files, Some(Files::Coming(request)) if *request == asked),
            );
            if let Some(staged) = waits {
                staged.files = Some(files);
                talk::changed(state);
                state.tick(tx);
            }
        },
        tx,
    );
}

/// The control that says whether the files go back too, when some changed since the message or
/// something keeps them, or while the agent may still change them. A choice that was made shows
/// while the answer is on its way.
pub(super) fn button(state: &State, (pane, session): (&str, &str), t: &Tokens) -> Option<El> {
    let talks = &state.window.desk.chats.talks;
    let staged = talks.get(session)?.staged.as_ref()?;
    let back = staged.takes_files;
    let mark = |glyph| attn_ui::system::icon(glyph, IconSize::Small, t.text_secondary);
    let button = match &staged.files {
        Some(Files::Stay(why)) => Button::new("Files stay")
            .leading(mark(&icon::FILE))
            .unavailable(capitalized(why)),
        Some(Files::Change {
            changes: changes @ 1..,
            lines,
            left_out,
        }) => {
            let does = match (back, changes) {
                (false, 1) => "stays",
                (false, _) => "stay",
                (true, 1) => "goes back",
                (true, _) => "go back",
            };
            let help = match back {
                true => LEAVE.to_owned(),
                false => takes_back(*lines, *left_out, staged.point().brings_back()),
            };
            let glyph = if back { &icon::GO_BACK } else { &icon::FILE };
            choice(&format!("{} {does}", counted(*changes)), help, back)
                .leading(chat_files_mark(mark(glyph), *lines, back, t))
                .on_press(toggle(pane, session))
        }
        None | Some(Files::Coming(_) | Files::Moving { .. }) if back => {
            choice("Files go back", LEAVE.to_owned(), back)
                .leading(mark(&icon::GO_BACK))
                .on_press(toggle(pane, session))
        }
        Some(Files::Moving { left_out }) => {
            let help = takes_back((0, 0), *left_out, staged.point().brings_back());
            choice("Files stay", help, back)
                .leading(mark(&icon::FILE))
                .on_press(toggle(pane, session))
        }
        _ => return None,
    };
    let button = El::from(button.size(Size::Regular).build(t)).help_above();
    Some(button.key(format!("tile.{pane}.chat.deck.files")))
}

const LEAVE: &str = "Leave the files as they are";

fn choice(name: &str, help: String, back: bool) -> Button {
    Button::new(name.to_owned()).chosen(back).help(help)
}

fn takes_back(lines: (i64, i64), left_out: i64, brings_back: bool) -> String {
    let mut help = "Take the files back to how they were before this message".to_owned();
    if let (written, taken_out) = lines
        && lines != (0, 0)
    {
        help += &format!(" (+{written} −{taken_out} lines since)");
    }
    if left_out > 0 {
        help += &format!(". attn kept no copy of {left_out} more, which stay as they are");
    }
    if !brings_back {
        help += ". This is final";
    }
    help
}

fn toggle(pane: &str, session: &str) -> impl Fn(&mut State, &mut Tx) + 'static {
    let (pane, session) = (pane.to_owned(), session.to_owned());
    move |state, tx| {
        if let Some(staged) = &mut talk_of(state, &session).staged {
            staged.takes_files = !staged.takes_files;
            talk::changed(state);
            tx.focus(composer_key(&pane), false);
        }
    }
}
