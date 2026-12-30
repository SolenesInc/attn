use std::collections::HashSet;

use attn_client::{Chat, Row, RowKind};
use attn_ui::blocks::{
    chat_place_line, chat_place_panel, chat_place_words, chat_under_said, chat_version,
    chat_went_on,
};
use attn_ui::system::{Button, IconSize, Look, Size, icon_button};
use attn_ui::{Tokens, icon};
use rune::{El, TextEdit, Tx};
use serde_json::Value;

use super::restore::{self, Files};
use super::summary::{self, Summary};
use super::talk::{self, Message, Talk, composer_key, give_back, talk_of};
use super::{Tile, Tiles, sheet, tree};
use crate::State;

/// How far apart two presses of Esc open the tree, from the prototype on s-t0xqm1.
const ESC_TWICE_MS: i64 = 900;

pub(super) fn state_number(chat: &Chat, field: &str) -> Option<i64> {
    chat.state()?.get(field)?.as_i64()
}

/// The place where the agent is, when the chat keeps its branches: 0 for the start.
pub(super) fn latest(chat: &Chat) -> Option<i64> {
    state_number(chat, "place")
}

/// The message that a new version takes the place of.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Edited {
    said: String,
    pictures: Vec<String>,
}

/// Where a message goes on from, and what goes with it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Start {
    place: i64,
    edited: Option<Edited>,
    pub(super) summary: Option<String>,
    pub(super) restores: bool,
}

impl Start {
    pub(super) fn place(&self) -> i64 {
        self.place
    }

    pub(super) fn is_edit(&self) -> bool {
        self.edited.is_some()
    }

    pub(super) fn holds_picture(&self, id: &str) -> bool {
        (self.edited.iter()).any(|edited| edited.pictures.iter().any(|held| held == id))
    }
}

/// A message of the chat in the composer, for a new version of it.
struct Edit {
    of: Edited,
    /// The composer's words as the message filled it, unless they were edited before.
    untouched: Option<String>,
    /// The draft that was there, which comes back.
    before: TextEdit,
}

/// The place that the screen shows in place of the chat's latest, and what a send from there
/// takes along.
pub(super) struct Away {
    place: i64,
    edit: Option<Edit>,
    pub(super) files: Option<Files>,
    /// The person chose that the files go back too.
    pub(super) restores: bool,
    pub(super) summary: Option<Summary>,
}

impl Away {
    fn at(place: i64) -> Away {
        Away {
            place,
            edit: None,
            files: None,
            restores: false,
            summary: None,
        }
    }

    pub(super) fn place(&self) -> i64 {
        self.place
    }

    /// Lets go of the answers that the window which asked for them gets.
    pub(super) fn handed_over(&mut self) {
        self.files = None;
        if self.summary.as_ref().is_some_and(Summary::is_coming) {
            let why = "the chat moved to another window";
            self.summary = Some(Summary::Failed(why.to_owned()));
        }
    }
}

/// A message on its way from a place. The screen stays there until the chat goes on from it.
pub(super) struct Sent {
    pub(super) start: Start,
    pub(super) conversation: Option<String>,
}

impl Talk {
    /// The place that the screen shows, unless it is the chat's latest.
    pub(super) fn showing(&self) -> Option<i64> {
        let away = self.away.as_ref().map(|away| away.place);
        away.or(self.sent.as_ref().map(|sent| sent.start.place))
    }

    pub(super) fn is_edit(&self) -> bool {
        self.away.as_ref().is_some_and(|away| away.edit.is_some())
    }

    /// Where a message sent now goes on from, unless that is the chat's latest place.
    pub(super) fn start(&self) -> Option<Start> {
        self.away.as_ref().map(|away| Start {
            place: away.place,
            edited: away.edit.as_ref().map(|edit| edit.of.clone()),
            summary: away.summary.as_ref().and_then(Summary::said),
            restores: away.restores && !away.files.as_ref().is_some_and(Files::stay),
        })
    }

    /// Whether the composer holds the edited message as the chat has it.
    fn untouched(&self) -> bool {
        let edit = self.away.as_ref().and_then(|away| away.edit.as_ref());
        let draft = &self.draft;
        edit.is_some_and(|edit| edit.untouched.as_deref() == Some(draft.text.as_str()))
            && draft
                .blocks()
                .iter()
                .all(|block| *block == rune::Block::Paragraph)
            && draft.marks().iter().all(|m| m.mark.pill_id().is_some())
    }

    /// Goes to `start` with `message` in the composer, as a send from there would take it.
    pub(super) fn start_from(&mut self, start: Start, message: Message) {
        self.leave_place();
        self.sent = None;
        let edit = match start.edited {
            Some(of) => {
                let before = self.draft.clone();
                self.draft.clear();
                self.compose([message]);
                Some(Edit {
                    of,
                    untouched: None,
                    before,
                })
            }
            None => {
                let composed = self.composed();
                self.compose([message, composed]);
                None
            }
        };
        self.forget_typing();
        self.away = Some(Away {
            edit,
            restores: start.restores,
            summary: start.summary.map(Summary::written),
            ..Away::at(start.place)
        });
    }

    /// The pictures that outlive the words of an edit: its message's in the chat, and those of the
    /// draft that comes back.
    pub(super) fn pictures_of_the_edit(&self) -> HashSet<String> {
        let Some(edit) = self.away.as_ref().and_then(|away| away.edit.as_ref()) else {
            return HashSet::new();
        };
        let before = self.with_draft(edit.before.clone()).attached();
        (edit.of.pictures.iter().cloned())
            .chain(before.into_iter().map(|at| at.held.picture.id))
            .collect()
    }

    /// Goes back to the chat's latest place without the composer's words, and puts the draft that
    /// was there before an edit back.
    pub(super) fn take_place(&mut self) {
        let edit = self.away.take().and_then(|away| away.edit);
        if let Some(edit) = edit {
            let focused = self.draft.focused;
            self.draft = edit.before;
            self.draft.focused = focused;
            self.forget_typing();
        }
    }

    /// Leaves the place that the screen shows. Words written for an edit stay in the composer.
    /// Answers whether there was one.
    pub(super) fn leave_place(&mut self) -> bool {
        let Some(away) = &self.away else {
            return false;
        };
        let written = (away.edit.is_some() && !self.untouched()).then(|| self.composed());
        let start = self.start();
        self.take_place();
        let draft: HashSet<String> = self.draft.pills().map(|(_, id)| id.to_owned()).collect();
        self.pictures.retain(|at| {
            let id = &at.held.picture.id;
            draft.contains(id) || (start.as_ref()).is_none_or(|start| !start.holds_picture(id))
        });
        give_back(self, written);
        true
    }

    pub(super) fn follow_place(&mut self, chat: &Chat) {
        if !chat.held() {
            return;
        }
        (self.sent).take_if(|sent| sent.conversation.as_deref() != chat.conversation());
        let latest = latest(chat);
        if latest.is_none() || (!self.is_edit() && self.away.as_ref().map(Away::place) == latest) {
            self.leave_place();
        }
        if let Some(away) = &mut self.away
            && !talk::idle(chat)
        {
            away.files = None;
        }
    }

    /// The composer to keep as a draft during an edit: what comes back when it is left, after the
    /// words written for it.
    pub(super) fn composer_to_keep(&self) -> Option<Talk> {
        let edit = self.away.as_ref()?.edit.as_ref()?;
        let mut kept = self.with_draft(edit.before.clone());
        if !self.untouched() {
            give_back(&mut kept, [self.composed()]);
        }
        Some(kept)
    }

    /// Runs `change` on the draft that comes back rather than on the words of an edit.
    pub(super) fn with_own_draft(&mut self, change: impl FnOnce(&mut Talk)) {
        let mut away = self.away.take();
        let mut edit = away.as_mut().and_then(|away| away.edit.as_mut());
        if let Some(edit) = &mut edit {
            std::mem::swap(&mut self.draft, &mut edit.before);
        }
        change(self);
        if let Some(edit) = &mut edit {
            std::mem::swap(&mut self.draft, &mut edit.before);
        }
        self.away = away;
    }
}

/// The place that the screen shows of the chat of `session`.
pub(super) fn shown(state: &State, session: &str) -> Option<i64> {
    let latest = latest(state.facts.chats.get(session)?)?;
    let talk = state.window.desk.chats.talks.get(session);
    Some(talk.and_then(Talk::showing).unwrap_or(latest))
}

pub(super) fn show(state: &mut State, session: &str, tx: &mut Tx) {
    let place = talk_of(state, session).showing();
    state.daemon.look_at(session, place);
    talk::changed(state);
    restore::ask(state, session, tx);
    state.tick(tx);
}

/// Shows the chat as it is at `place`. Nothing goes on from there until a message is sent.
pub(super) fn look(state: &mut State, (_, session): (&str, &str), place: i64, tx: &mut Tx) {
    let latest = state.facts.chats.get(session).and_then(|chat| latest(chat));
    let talk = talk_of(state, session);
    let there = !talk.is_edit() && talk.away.as_ref().map(Away::place) == Some(place);
    if talk.sent.is_some() || there || latest.is_none() {
        return;
    }
    talk.leave_place();
    talk.away = (latest != Some(place)).then(|| Away::at(place));
    show(state, session, tx);
}

/// Shows the chat's latest place again. Answers whether the screen showed another.
pub(super) fn back_to_latest(state: &mut State, (_, session): (&str, &str), tx: &mut Tx) -> bool {
    if !talk_of(state, session).leave_place() {
        return false;
    }
    super::talk::clear_refused(state, session);
    show(state, session, tx);
    true
}

/// The place that a new version of the message `entry` goes on from, when it can.
fn before(tile: &Tile, entry: i64) -> Option<i64> {
    let tree = tile.tree()?;
    let after = tree.place(entry)?.after;
    (tree.place(after).is_none_or(|place| place.goes_on)).then_some(after)
}

fn edit(state: &mut State, (pane, session): (&str, &str), entry: i64, tx: &mut Tx) -> bool {
    let tile = state.window.desk.chats.tiles.get(session);
    let Some(place) = tile.and_then(|tile| before(tile, entry)) else {
        return false;
    };
    let chat = state.facts.chats.get(session);
    let row = chat.and_then(|chat| {
        chat.shown()
            .find(|row| said_at(row) == Some(entry))
            .cloned()
    });
    let Some(row) = row else {
        return false;
    };
    let talk = talk_of(state, session);
    if talk.sent.is_some() {
        return false;
    }
    let edited = Edited {
        said: super::minimap::said_in_short(row.value()),
        pictures: (super::pictures::of(row.value()).into_iter())
            .map(|picture| picture.id)
            .collect(),
    };
    let start = Start {
        place,
        edited: Some(edited),
        summary: None,
        restores: false,
    };
    talk.start_from(start, Message::said_in(row.value()));
    let filled = talk.draft.text.clone();
    if let Some(edit) = talk.away.as_mut().and_then(|away| away.edit.as_mut()) {
        edit.untouched = Some(filled);
    }
    show(state, session, tx);
    tx.focus_and_reveal(composer_key(pane), false);
    true
}

fn said_at(row: &Row) -> Option<i64> {
    (row.kind() == Some(RowKind::User))
        .then(|| row.value().get("entry")?.as_i64())
        .flatten()
}

/// Puts the newest message on the screen that can have a new version into the composer.
pub(super) fn edit_last(state: &mut State, at: (&str, &str), tx: &mut Tx) -> bool {
    let tile = state.window.desk.chats.tiles.get(at.1);
    let chat = state.facts.chats.get(at.1);
    let last = tile.zip(chat).and_then(|(tile, chat)| {
        (chat.shown().rev())
            .filter_map(|row| said_at(row))
            .find(|entry| before(tile, *entry).is_some())
    });
    last.is_some_and(|entry| edit(state, at, entry, tx))
}

/// A press of Esc that has nothing else to do. The second in a row opens the tree, or edits the
/// last message where there is no other branch.
pub(super) fn escaped(state: &mut State, at: (&str, &str), again: bool, tx: &mut Tx) -> bool {
    if again {
        let branches = (state.facts.chats.get(at.1)).is_some_and(|chat| tree::has_branches(chat));
        if branches {
            tree::open(state, at, tx);
            return true;
        }
        if edit_last(state, at, tx) {
            return true;
        }
    }
    let now = state.wall_ms();
    talk_of(state, at.1).escaped_at = Some(now);
    false
}

/// Whether the key before this one was an Esc that had nothing to do, just now.
pub(super) fn escaped_before(state: &mut State, session: &str) -> bool {
    let now = state.wall_ms();
    let before = talk_of(state, session).escaped_at.take();
    before.is_some_and(|at| now - at < ESC_TWICE_MS)
}

/// Why the branch to the place that the screen shows can only be read.
fn only_read(tile: Option<&Tile>, away: &Away) -> Option<String> {
    let place = tile?.tree()?.place(away.place)?;
    (!place.goes_on).then(|| {
        (place.why_not.clone()).unwrap_or_else(|| "You can only read this branch.".to_owned())
    })
}

/// Why the composer's words cannot go on from the place that the screen shows.
pub(super) fn cannot_send(chat: &Chat, talk: &Talk, tile: Option<&Tile>) -> Option<String> {
    let away = talk.away.as_ref()?;
    if let Some(why) = only_read(tile, away) {
        return Some(why);
    }
    if away.summary.as_ref().is_some_and(Summary::is_coming) {
        return Some("Send once the summary is written, or cancel it".to_owned());
    }
    (!talk::idle(chat)).then(|| "Send from here once the agent is done, or stop it".to_owned())
}

pub(super) fn counted(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    }
}

pub(super) fn act(
    key: String,
    label: impl Into<String>,
    look: Look,
    t: &Tokens,
    press: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let button = Button::new(label.into())
        .look(look)
        .size(Size::Compact)
        .on_press(press)
        .build(t);
    El::from(button).key(key)
}

/// What a send does from the place that the screen shows, at the top of the composer.
pub(super) fn panel(
    facts: &attn_client::Facts,
    tiles: &Tiles,
    (pane, session): (&str, &str),
    chat: &Chat,
    talk: &Talk,
    t: &Tokens,
) -> Option<El> {
    let away = talk.away.as_ref()?;
    let tile = tiles.tiles.get(session);
    let tree = tile.and_then(Tile::tree);
    let at = || (pane.to_owned(), session.to_owned());
    let read_only = only_read(tile, away);
    let followed = away.place == 0 || tree.is_some_and(|tree| tree.is_followed(away.place));
    let said = match (&read_only, &away.edit) {
        (Some(_), _) => "Can’t go on from here".to_owned(),
        (None, Some(edit)) => format!("New version of “{}”", edit.of.said),
        (None, None) if followed => "New branch from here".to_owned(),
        (None, None) => "Go on in this branch".to_owned(),
    };
    let key = format!("tile.{pane}.chat.place");
    let back = {
        let at = at();
        act(
            format!("{key}.latest"),
            "Back to latest",
            Look::Quiet,
            t,
            move |state, tx| {
                back_to_latest(state, (&at.0, &at.1), tx);
                tx.focus_and_reveal(composer_key(&at.0), false);
            },
        )
    };
    let files = || restore::line(facts, (pane, session), away, t);
    let left = tree
        .zip(latest(chat))
        .map_or(0, |(tree, latest)| tree.left_behind(latest, away.place));
    let memory = || (left > 0).then(|| summary::line((pane, session), chat, away, left, t));
    let lines = match read_only {
        Some(why) => vec![chat_place_line(
            format!("{key}.why"),
            &icon::ALERT_NOTE,
            chat_place_words(None, why, t),
            Vec::new(),
            t,
        )],
        None => files().into_iter().chain(memory()).collect(),
    };
    Some(chat_place_panel(key, said, back, lines, t))
}

/// What the tree tells about a message on the screen.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Standing {
    entry: i64,
    edits: bool,
    /// Which of its versions it is, and how many there are.
    version: Option<(usize, usize)>,
    went: Option<Went>,
}

/// How a message went on from another place.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Went {
    begins_branch: bool,
    files: usize,
    summary: bool,
}

pub(super) fn standing(tile: &Tile, row: &Row) -> Option<Standing> {
    let entry = said_at(row)?;
    let tree = tile.tree().filter(|tree| tree.place(entry).is_some())?;
    let value = row.value();
    let versions: Vec<i64> = (value.get("versions").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    let went = Went {
        begins_branch: tree.begins_branch(entry),
        files: (value.pointer("/restored/changes").and_then(Value::as_u64)).unwrap_or(0) as usize,
        summary: value.get("note").is_some(),
    };
    Some(Standing {
        entry,
        edits: before(tile, entry).is_some(),
        version: (versions.iter().position(|version| *version == entry))
            .map(|at| (at, versions.len())),
        went: (went.begins_branch || went.files > 0 || went.summary).then_some(went),
    })
}

/// The line above a message that went on from another place.
pub(super) fn went((pane, session): (&str, &str), standing: &Standing, t: &Tokens) -> Option<El> {
    let went = standing.went.as_ref()?;
    let entry = standing.entry;
    let key = format!("tile.{pane}.chat.went.{entry}");
    let at = || (pane.to_owned(), session.to_owned());
    let files = (went.files > 0).then(|| {
        let (at, said) = (at(), format!("{} went back", counted(went.files, "file")));
        act(
            format!("{key}.files"),
            said,
            Look::Quiet,
            t,
            move |state, tx| sheet::show_restored(state, (&at.0, &at.1), entry, tx),
        )
    });
    let summary = went.summary.then(|| {
        let at = at();
        act(
            format!("{key}.summary"),
            "The agent got a summary",
            Look::Quiet,
            t,
            move |state, tx| sheet::show_sent_summary(state, (&at.0, &at.1), entry, tx),
        )
    });
    let said = match went.begins_branch {
        true => "New branch",
        false => "Back in this branch",
    };
    Some(chat_went_on(
        key,
        &icon::CHAT_TREE,
        said.to_owned(),
        files.into_iter().chain(summary).collect(),
        t,
    ))
}

/// What stands under a message: its edit, and its versions when it has more than one.
pub(super) fn under((pane, session): (&str, &str), standing: &Standing, t: &Tokens) -> El {
    let entry = standing.entry;
    let at = || (pane.to_owned(), session.to_owned());
    let edits = standing.edits.then(|| {
        let at = at();
        let button = Button::new("Edit")
            .look(Look::Quiet)
            .size(Size::Compact)
            .leading(attn_ui::system::icon(
                &icon::PENCIL,
                IconSize::Small,
                t.text_tertiary,
            ))
            .help("Edit: makes a new version")
            .on_press(move |state: &mut State, tx: &mut Tx| {
                edit(state, (&at.0, &at.1), entry, tx);
            })
            .build(t);
        El::from(button)
            .key(format!("tile.{pane}.chat.edit.{entry}"))
            .group_opacity(0.0, 1.0)
    });
    let version = standing.version.map(|(at_version, count)| {
        let step = |key: &str, label: &'static str, mark, by: usize| {
            let at = at();
            let button = icon_button(
                format!("tile.{pane}.chat.version.{key}.{entry}"),
                label,
                mark,
                IconSize::Small,
            )
            .on_press(move |state: &mut State, tx: &mut Tx| {
                show_version(state, (&at.0, &at.1), entry, by, tx)
            })
            .build(t);
            El::from(button)
        };
        chat_version(
            step("before", "Version before", &icon::BACK, count - 1),
            format!("{} / {count}", at_version + 1),
            step("next", "Next version", &icon::FORWARD, 1),
            t,
        )
    });
    chat_under_said(edits.into_iter().chain(version).collect())
}

/// Shows the version `by` after that of the message `entry`, up to the newest message after it.
fn show_version(state: &mut State, at: (&str, &str), entry: i64, by: usize, tx: &mut Tx) {
    let row = (state.facts.chats.get(at.1)).and_then(|chat| {
        chat.shown()
            .find(|row| said_at(row) == Some(entry))
            .cloned()
    });
    let tile = state.window.desk.chats.tiles.get(at.1);
    let to = row.zip(tile.and_then(Tile::tree)).and_then(|(row, tree)| {
        let versions = row.value().get("versions")?.as_array()?;
        let now = versions.iter().position(|v| v.as_i64() == Some(entry))?;
        let version = versions[(now + by) % versions.len()].as_i64()?;
        Some(tree.end_from(version))
    });
    if let Some(to) = to {
        look(state, at, to, tx);
    }
}
