use attn_protocol::{KeptConversationForgetResult, SessionReopenAction};
use attn_ui::blocks::inspector::{aside, value};
use attn_ui::blocks::{Entry, Inline, Inspector, Prose, Stack, entry_row, entry_rows};
use attn_ui::system::{
    Button, GroupHead, ListRow, Look, Said, Size, Type, marked, shimmer_words, words,
};
use attn_ui::{Tokens, keycap};
use rune::{El, GrowthSpec, ScrollSpec, Tx, col};
use rune_kit::{Highlight, ScrollBar};

use super::super::view::{kicker_line, name_ids, status_link, verb_button};
use super::super::{Row, Verb, conversations, query};
use super::{MATCH, Message, NAMES, READER, Reading, Stage, message_key};
use crate::State;
use crate::said;

fn command() -> &'static str {
    if attn_ui::platform() == rune::KeyPlatform::Mac {
        "⌘"
    } else {
        "Ctrl"
    }
}

pub(super) const QUESTION: &str = "ledger.reader.forget";

/// What a message takes before it is laid out: its head over two lines of words.
const MESSAGE_HEIGHT: f32 = 76.0;

fn counted(count: i64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn heading(key: &str, name: &'static str) -> GroupHead {
    GroupHead::new(key, name).name(name).heading()
}

pub(in crate::ledger) fn names_head(t: &Tokens) -> El {
    heading("ledger.names", "Sessions").build(t)
}

/// The way to the sessions found by name that the conversations leave no room for.
pub(in crate::ledger) fn more_names(state: &State, t: &Tokens) -> Option<El> {
    if !super::is_searching(state) || state.window.ledger.found.all_names {
        return None;
    }
    let hidden = super::super::rows(state).len().saturating_sub(NAMES);
    let said = format!("{hidden} more by name");
    (hidden > 0).then(|| {
        status_link("ledger.names.more", said, t)
            .on_press(|state: &mut State, _: &mut Tx| super::show_all_names(state))
    })
}

/// The heading of the conversations, and what stands in their place when there are none.
pub(in crate::ledger) fn group(state: &State, first: bool, t: &Tokens) -> Vec<El> {
    if !super::is_searching(state) || state.window.ledger.window.is_none() {
        return Vec::new();
    }
    let head = heading("ledger.said", "Said in conversations");
    if super::is_elsewhere(state) {
        let why = "Message search covers only this profile.";
        return vec![
            said_head(head, first, t),
            note("ledger.said.elsewhere", why, t),
        ];
    }
    let slow = state.window.profile.said.is_slow();
    let found = super::found(state).map(|found| &found.result);
    let status = match found {
        _ if slow => Some(shimmer_words(
            "ledger.said.searching",
            "Searching…".into(),
            Type::Small,
            t.text_secondary,
            t.bg_panel,
        )),
        Some(Ok(result)) if result.total_conversations > 0 => Some(
            words(
                format!(
                    "{}, {}",
                    counted(result.total_conversations, "conversation", "conversations"),
                    counted(result.total_messages, "message", "messages")
                ),
                Type::Small,
                t.text_tertiary,
            )
            .key("ledger.said.count"),
        ),
        _ => None,
    };
    let under = match found {
        Some(Err(why)) => Some(
            ListRow::wrapped_note(
                "ledger.said.failed",
                format!("Search failed: {why}"),
                Type::Small,
                t.error,
                t,
            )
            .role("alert"),
        ),
        Some(Ok(result)) if result.total_conversations == 0 && !slow => Some(note(
            "ledger.said.none",
            "Nobody said that in these conversations.",
            t,
        )),
        Some(Ok(result)) if result.total_conversations > 0 && !result.has_every_word => Some(note(
            "ledger.said.partial",
            "No message has every word. These have the most.",
            t,
        )),
        _ => None,
    };
    let head = match status {
        Some(status) => head.aside(status.role("status")),
        None => head,
    };
    std::iter::once(said_head(head, first, t))
        .chain(under)
        .collect()
}

fn said_head(head: GroupHead, first: bool, t: &Tokens) -> El {
    ListRow::group("ledger.said.head", first).child(head.build(t))
}

fn note(key: &str, said: &str, t: &Tokens) -> El {
    ListRow::wrapped_note(key, said.to_owned(), Type::Small, t.text_secondary, t)
}

pub(in crate::ledger) fn more_conversations(state: &State, t: &Tokens) -> Option<El> {
    let result = super::found(state)?.result.as_ref().ok()?;
    let shown = i64::try_from(result.conversations.len()).unwrap_or(i64::MAX);
    (shown < result.total_conversations).then(|| {
        status_link("ledger.said.more", "Show more".into(), t)
            .on_press(|state: &mut State, tx: &mut Tx| super::show_more(state, tx))
    })
}

/// How many messages of the conversation match, and how long ago the best of them was said.
pub(in crate::ledger) fn matches(
    of: &attn_protocol::SaidConversation,
    now_ms: i64,
) -> impl Iterator<Item = (String, bool)> {
    let at_ms = crate::sidebar::queue::epoch_ms(&of.best.at).unwrap_or_default();
    let count = (of.matches > 1).then(|| format!("{} matches", of.matches));
    let age = query::relative_stamp(at_ms, now_ms);
    count.into_iter().chain([age]).map(|part| (part, false))
}

/// The best message of a conversation, in two lines under its name.
pub(in crate::ledger) fn excerpt(
    key: &str,
    meta: El,
    of: &attn_protocol::SaidConversation,
    t: &Tokens,
) -> El {
    let speaker = said::speaker(&of.best.who, &of.opening);
    let label = format!("{}  ", speaker.label());
    let said = said::excerpt(&of.best);
    let marks: Vec<(usize, usize)> = said
        .marks
        .iter()
        .map(|(from, to)| (from + label.len(), to + label.len()))
        .collect();
    let line = format!("{label}{}", said.text);
    Stack::tight().w_full().min_w(0.0).child(meta).child(
        marked(&line, &marks, Type::Small, t.text_secondary, t.brand)
            .key(format!("{key}.excerpt"))
            .wrap()
            .max_lines(2)
            .w_full(),
    )
}

/// What the keys do on the chosen row.
pub(in crate::ledger) fn footer(row: Option<&Row<'_>>) -> Vec<(String, String)> {
    let Some(row) = row else {
        return Vec::new();
    };
    let go = row.verbs.first().map(|verb| match row.said {
        Some(_) => go_label(verb).to_lowercase(),
        None => verb.label().to_lowercase(),
    });
    let enter = match row.said {
        Some(_) => Some("next match".to_owned()),
        None => go.clone(),
    };
    let keys = [
        ("↵".to_owned(), enter),
        (
            format!("{} ↵", command()),
            go.filter(|_| row.said.is_some()),
        ),
    ];
    keys.into_iter()
        .filter_map(|(key, does)| Some((key, does?)))
        .collect()
}

pub(in crate::ledger) fn go_label(verb: &Verb) -> String {
    match verb {
        Verb::Focus => "Go to agent".into(),
        Verb::Reopen(SessionReopenAction::Reopen) => "Resume".into(),
        other => other.label(),
    }
}

fn keyed_button(key: &str, said: &str, keys: &[&str], look: Look, on: bool, t: &Tokens) -> El {
    Button::new(said.to_owned())
        .size(Size::Compact)
        .look(look)
        .disabled(!on)
        .trailing(keycap::Keys::ledged(keys).build(t))
        .build(t)
        .key(key.to_owned())
        .label(said.to_owned())
        .into()
}

/// The conversation of `row` with its matches, drawn from what attn saved of it.
pub(in crate::ledger) fn reader(
    state: &State,
    row: &Row<'_>,
    (mark, meta): (super::super::mark::Glyph, String),
    t: &Tokens,
) -> El {
    let reader = state.window.ledger.found.reader.as_ref();
    let reader = reader.filter(|reader| reader.session == row.entry.id);
    let read = reader.and_then(|reader| reader.read.as_ref());
    let mut shown = Inspector::new("ledger.inspector", row.title.clone())
        .wide(true)
        .kicker(kicker_line(mark, &meta, t))
        .push(actions(
            state,
            row,
            read.and_then(|read| read.as_ref().ok()),
            t,
        ));
    for part in forget_question(state, row, t) {
        shown = shown.push(part);
    }
    let body = match read {
        Some(Ok(reading)) if reading.messages.is_empty() => told(
            "ledger.reader.empty",
            "attn has no saved messages for this conversation.",
            t,
        ),
        Some(Ok(reading)) => messages(reading, t),
        Some(Err(why)) => told(
            "ledger.reader.failed",
            format!("Reading the conversation failed: {why}"),
            t,
        )
        .role("alert"),
        None if reader.is_some_and(|reader| reader.slow) => {
            told("ledger.reader.reading", "Reading the conversation…", t)
        }
        None => col(),
    };
    shown.reading(body).build(t)
}

/// What stands where the messages would, on their line.
fn told(key: &str, said: impl Into<Said>, t: &Tokens) -> El {
    entry_rows(format!("{key}.room")).child(Prose::empty(key, said).el(t))
}

fn actions(state: &State, row: &Row<'_>, reading: Option<&Reading>, t: &Tokens) -> El {
    let (at, of) = reading.map_or((0, 0), |r| (r.at, r.matches.len()));
    let previous = keyed_button(
        "ledger.reader.previous",
        "Previous",
        &["⇧", "↵"],
        Look::Plain,
        at > 0,
        t,
    )
    .on_press(super::previous_match);
    let next = keyed_button(
        "ledger.reader.next",
        "Next",
        &["↵"],
        Look::Plain,
        at + 1 < of,
        t,
    )
    .on_press(super::next_match);
    let place = (of > 0).then(|| {
        words(format!("{} of {of}", at + 1), Type::Small, t.text_secondary)
            .key("ledger.reader.place")
    });
    let go = row.verbs.first().map(|verb| {
        let (key, verb) = (row.chosen().key(), verb.clone());
        let busy = match state.window.ledger.note(row.entry) {
            Some(super::super::Note::Busy(busy)) => Some(busy.clone()),
            _ => None,
        };
        let said = busy.unwrap_or_else(|| go_label(&verb));
        keyed_button(
            "ledger.reader.go",
            &said,
            &[command(), "↵"],
            Look::Quiet,
            true,
            t,
        )
        .on_press(move |state: &mut State, tx: &mut Tx| {
            super::super::run(state, &key, verb.clone(), tx)
        })
    });
    Inline::tight()
        .flex_wrap()
        .child(previous)
        .child(next)
        .children(place)
        .children(go)
}

/// Asks before the words go, and says what goes with them.
pub(in crate::ledger) fn forget_question(state: &State, row: &Row<'_>, t: &Tokens) -> Vec<El> {
    let forgetting = state.window.ledger.found.forgetting.as_ref();
    let Some(forgetting) = forgetting.filter(|f| f.session == row.entry.id) else {
        return Vec::new();
    };
    let kept = match &forgetting.stage {
        Stage::Reading => return Vec::new(),
        Stage::Asking(kept) => kept.as_deref(),
        Stage::Sending => {
            return vec![aside("Forgetting…", t).key(QUESTION).role("status")];
        }
    };
    let words_go = format!(
        "Delete attn’s saved messages for {}? What is said from now on is still saved.",
        row.title
    );
    let mut question = vec![words_go];
    match kept {
        Some(kept) if kept.seeds.is_empty() => {
            question.extend(conversations::question(state, kept))
        }
        Some(_) => question.push(
            "An open seed keeps attn’s copy of the conversation. Only the saved messages are deleted."
                .into(),
        ),
        None => {}
    }
    let mut parts: Vec<El> = question
        .into_iter()
        .enumerate()
        .map(|(at, said)| {
            let key = if at == 0 {
                QUESTION.to_owned()
            } else {
                format!("{QUESTION}.{at}")
            };
            value(name_ids(state, &said), t).key(key)
        })
        .collect();
    let cancel = verb_button("ledger.reader.forget.cancel", "Cancel", Look::Quiet, t).on_press(
        |state: &mut State, _: &mut Tx| {
            super::keep_after_all(state);
        },
    );
    let forget = verb_button("ledger.reader.forget.now", "Forget now", Look::Danger, t)
        .on_press(super::forget);
    parts.push(Inline::tight().child(cancel).child(forget));
    parts
}

pub(super) fn forgotten(result: &KeptConversationForgetResult) -> String {
    match (
        result.deleted_messages.unwrap_or_default(),
        result.had_no_copy.unwrap_or_default(),
    ) {
        (0, true) => "No saved messages or copy to delete.".to_owned(),
        (0, false) => "Deleted attn’s copy of the conversation.".to_owned(),
        (count, true) => format!(
            "Deleted {}.",
            counted(count, "saved message", "saved messages")
        ),
        (count, false) => format!(
            "Deleted {} and attn’s copy of the conversation.",
            counted(count, "saved message", "saved messages")
        ),
    }
}

fn messages(reading: &Reading, t: &Tokens) -> El {
    let t = *t;
    let rows = entry_rows("ledger.reader.messages")
        .role("list")
        .label("Messages")
        .growth(GrowthSpec::default())
        .virtual_rows(
            reading.messages.len(),
            MESSAGE_HEIGHT,
            |_: &State, at| message_key(at).into(),
            move |state: &State, at| {
                let reader = state.window.ledger.found.reader.as_ref();
                let read = reader.and_then(|reader| Some((reader, reader.read.as_ref()?)));
                let Some((reader, Ok(reading))) = read else {
                    return col();
                };
                let Some(message) = reading.messages.get(at) else {
                    return col();
                };
                let chosen = reading.current() == Some(at);
                let place = (reader.session.as_str(), reading.nth, at);
                entry_row(entry(state, place, message, chosen, &t))
            },
        );
    col()
        .key(READER)
        .role("document")
        .label("Conversation")
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(rows)
        .scroll_bar_styled(attn_ui::scroll_bar(&t))
}

fn entry(
    state: &State,
    (session, nth, at): (&str, u64, usize),
    message: &Message,
    chosen: bool,
    t: &Tokens,
) -> El {
    let view = format!("{READER}/{session}/{at}");
    let kept = state.readings.kept(&view);
    let document = crate::markdown::Document {
        path: String::new(),
        session: None,
        host: None,
        away: crate::machine::Machines::of(&state.facts).away(None),
        view,
        opens_seed: None,
        seed: None,
        part: None,
        ids: kept.ids.clone(),
        ask: None,
        placed: Vec::new(),
        notebook_root: None,
        from: crate::markdown::From::Desktop,
    };
    let key = message_key(at);
    let t = *t;
    let body = crate::markdown::memo_reading(
        format!("{key}.body"),
        &document,
        (nth, chosen, kept.clone(), t),
        |document| {
            let marks = message.marks.iter().enumerate();
            let washes = marks.map(|(nth, range)| {
                let wash = match (chosen, nth) {
                    (true, 0) => Highlight::current().key(MATCH),
                    (true, _) => Highlight::current(),
                    (false, _) => Highlight::new(),
                };
                (vec![range.clone()], wash)
            });
            let marking = crate::markdown::Marking::washes(washes.collect());
            crate::markdown::reader(
                &message.text,
                document.clone(),
                std::rc::Rc::default(),
                kept,
                Some(marking),
                attn_ui::system::laid_across(attn_ui::system::note_style(t.text_primary, &t)),
                &t,
            )
        },
    );
    Entry::new(
        key,
        message.speaker.label(),
        query::full_stamp(message.at_ms),
    )
    .accent(chosen)
    .body(body)
    .build(&t)
}
