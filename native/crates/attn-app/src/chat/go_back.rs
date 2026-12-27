use std::collections::HashSet;
use std::rc::Rc;

use attn_client::{Chat, Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{
    DECK_CARDS, TURN_ROOM, chat_card_notice, chat_deck, chat_deck_controls, chat_deck_head,
    chat_leaving_card,
};
use attn_ui::system::{Button, IconSize, Look, Size, icon_button};
use attn_ui::{glyph, icon};
use rune::{El, TextEdit, Tx};
use serde_json::Value;

use super::point_files::{self, Files};
use super::summary::{self, Summary};
use super::talk::{self, Message, Talk, composer_key, give_back, talk_of};
use super::{Item, Tile, Tiles};
use crate::State;

/// How far apart two presses of Esc go back, from the mock on s-t0xqm1.
const ESC_TWICE_MS: i64 = 900;

/// The message that a chat goes back to: it and every turn after it leave with the next send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Point {
    row: String,
    entry: i64,
    conversation: String,
    pictures: Vec<String>,
    summary: bool,
    brings_back: bool,
}

impl Point {
    fn of(chat: &Chat, row: &Row) -> Option<Point> {
        let brings_back = brings_back(row)?;
        Some(Point {
            brings_back,
            row: row.id().to_owned(),
            entry: row.value().get("entry")?.as_i64()?,
            conversation: chat.conversation()?.to_owned(),
            pictures: (super::pictures::of(row.value()).into_iter())
                .map(|picture| picture.id)
                .collect(),
            summary: summary::offered(row),
        })
    }

    pub(super) fn offers_summary(&self) -> bool {
        self.summary
    }

    /// Whether what leaves can come back.
    pub(super) fn brings_back(&self) -> bool {
        self.brings_back
    }

    pub(super) fn entry(&self) -> i64 {
        self.entry
    }

    pub(super) fn holds_picture(&self, id: &str) -> bool {
        self.pictures.iter().any(|held| held == id)
    }

    /// Whether the chat still has the message, as far as the app holds it.
    fn stands(&self, chat: &Chat) -> bool {
        chat.conversation() == Some(self.conversation.as_str())
            && (!chat.whole() || chat.rows().any(|row| row.id() == self.row))
    }
}

/// A point that is chosen and not sent: the composer holds its message.
pub(super) struct Staged {
    point: Point,
    /// The composer's words as the message filled it, unless they were edited before.
    untouched: Option<String>,
    /// The draft that was there, which comes back.
    before: TextEdit,
    pub(super) summary: Option<Summary>,
    pub(super) files: Option<Files>,
    /// The person chose that the files go back too.
    pub(super) takes_files: bool,
}

impl Staged {
    pub(super) fn returns_files(&self) -> bool {
        self.takes_files && !self.files.as_ref().is_some_and(Files::stay)
    }

    pub(super) fn point(&self) -> &Point {
        &self.point
    }
}

/// A point on its way to the daemon, with what went with it.
pub(super) struct Sent {
    pub(super) point: Point,
    pub(super) summary: Option<String>,
    pub(super) returns_files: bool,
}

/// The turns from a point on, out of the chat until the point is sent or canceled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Fold {
    point: Point,
    sent: bool,
}

/// What a row of the chat has to do with going back.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Turn {
    #[default]
    None,
    /// A message, which flies to the card of the same name.
    Message(String),
    /// The turns that leave.
    Deck(Rc<Folded>),
    /// The turns a go-back set aside, by the names of their cards.
    Aside(Vec<String>),
}

#[derive(Debug, PartialEq, Eq, Hash)]
pub(super) struct Folded {
    cards: Vec<String>,
    said: String,
    turns: usize,
    sent: bool,
}

/// Whether the turns from this message on can come back, when the chat can go back to it.
pub(super) fn brings_back(row: &Row) -> Option<bool> {
    (row.kind() == Some(RowKind::User))
        .then(|| row.value().get("back")?.get("brings_back")?.as_bool())
        .flatten()
}

impl Talk {
    pub(super) fn fold(&self) -> Option<Fold> {
        let staged = self.staged.as_ref().map(|staged| (&staged.point, false));
        let (point, sent) = staged.or(self.sent_back.as_ref().map(|sent| (&sent.point, true)))?;
        Some(Fold {
            point: point.clone(),
            sent,
        })
    }

    pub(super) fn staged_point(&self) -> Option<&Point> {
        self.staged.as_ref().map(|staged| &staged.point)
    }

    /// Whether the composer holds the chosen message as the chat has it.
    fn untouched(&self) -> bool {
        (self.staged.as_ref())
            .is_some_and(|staged| staged.untouched.as_deref() == Some(self.draft.text.as_str()))
    }

    fn choose(&mut self, point: Point, message: Message) {
        self.unstage();
        self.stage(point, message);
        if let Some(staged) = &mut self.staged {
            staged.untouched = Some(self.draft.text.clone());
        }
    }

    /// Fills the composer with `message`, to replace the one at `point`.
    pub(super) fn stage(&mut self, point: Point, mut message: Message) {
        let before = self.draft.clone();
        let summary = message.summary.take().map(Summary::written);
        let takes_files = message.returns_files;
        self.draft.clear();
        self.compose([message]);
        self.forget_typing();
        self.sent_back = None;
        self.staged = Some(Staged {
            point,
            untouched: None,
            before,
            summary,
            files: None,
            takes_files,
        });
    }

    /// The pictures that outlive the words for the chosen point: its message's in the chat, and
    /// those of the draft that comes back.
    pub(super) fn pictures_of_the_go_back(&self) -> HashSet<String> {
        let Some(staged) = &self.staged else {
            return HashSet::new();
        };
        let before = self.with_draft(staged.before.clone()).attached();
        (staged.point.pictures.iter().cloned())
            .chain(before.into_iter().map(|at| at.held.picture.id))
            .collect()
    }

    fn unstage(&mut self) -> bool {
        let Some(point) = self.take_point() else {
            return false;
        };
        (self.pictures).retain(|at| !point.holds_picture(&at.held.picture.id));
        true
    }

    /// Takes the chosen point and puts the draft that was there before it back.
    pub(super) fn take_point(&mut self) -> Option<Point> {
        let staged = self.staged.take()?;
        let focused = self.draft.focused;
        self.draft = staged.before;
        self.draft.focused = focused;
        self.forget_typing();
        Some(staged.point)
    }

    /// Lets go of a point that cannot be sent any more. Words written for it stay in the composer.
    pub(super) fn lose_point(&mut self) {
        let written = (!self.untouched()).then(|| self.composed());
        if self.unstage() {
            give_back(self, written);
        }
    }

    pub(super) fn follow_point(&mut self, chat: &Chat) {
        self.sent_back.take_if(|sent| !sent.point.stands(chat));
        if (self.staged_point()).is_some_and(|point| !point.stands(chat)) {
            self.lose_point();
        }
    }

    /// The composer to keep as a draft while a point is chosen: what comes back when it is
    /// canceled, after the words written for it.
    pub(super) fn composer_to_keep(&self) -> Option<Talk> {
        let staged = self.staged.as_ref()?;
        let mut kept = self.with_draft(staged.before.clone());
        if !self.untouched() {
            give_back(&mut kept, [self.composed()]);
        }
        Some(kept)
    }

    /// Runs `change` on the draft that comes back rather than on the words for the point.
    pub(super) fn with_own_draft(&mut self, change: impl FnOnce(&mut Talk)) {
        let mut staged = self.staged.take();
        if let Some(staged) = &mut staged {
            std::mem::swap(&mut self.draft, &mut staged.before);
        }
        change(self);
        if let Some(staged) = &mut staged {
            std::mem::swap(&mut self.draft, &mut staged.before);
        }
        self.staged = staged;
    }
}

impl Fold {
    pub(super) fn starts_at(&self, row: &Row) -> bool {
        self.point.row == row.id()
    }
}

impl Tile {
    pub(super) fn flight(&self, session: &str, row: &str) -> String {
        (self.flights.get(row).cloned()).unwrap_or_else(|| format!("chat.{session}.{row}.turn"))
    }

    pub(super) fn deck_of<'a>(
        &self,
        session: &str,
        rows: impl Iterator<Item = &'a Row>,
        fold: &Fold,
    ) -> Folded {
        let leave: Vec<&Row> = rows
            .filter(|row| row.kind() == Some(RowKind::User))
            .collect();
        Folded {
            cards: (leave.iter().take(DECK_CARDS))
                .map(|row| self.flight(session, row.id()))
                .collect(),
            said: (leave.first())
                .map(|row| super::minimap::said_in_short(row.value()))
                .unwrap_or_default(),
            turns: leave.len(),
            sent: fold.sent,
        }
    }

    /// Follows which messages left the chat for a deck and which came out of it, so that each flies
    /// from where it was. A deck whose turns were swapped closes.
    pub(super) fn follow_turns(&mut self, session: &str, chat: &Chat) {
        let said = || (chat.rows()).filter(|row| row.kind() == Some(RowKind::User));
        let decks: Vec<&Row> = (chat.rows())
            .filter(|row| row.kind() == Some(RowKind::WentBack))
            .map(|row| &**row)
            .collect();
        let same = said()
            .map(|row| row.id())
            .eq(self.said.iter().map(String::as_str))
            && decks.len() == self.decks.len()
            && decks.iter().all(|deck| self.decks.contains_key(deck.id()));
        if same {
            return;
        }
        let now: HashSet<&str> = said().map(|row| row.id()).collect();
        let left: Vec<String> = (self.said.iter())
            .filter(|id| !now.contains(id.as_str()))
            .map(|id| self.flight(session, id))
            .collect();
        let known: HashSet<&str> = self.said.iter().map(String::as_str).collect();
        let mut came = Vec::new();
        let mut came_after = None;
        let mut above = None;
        for row in chat.rows() {
            match row.kind() {
                Some(RowKind::WentBack) => above = Some(row.id()),
                Some(RowKind::User) if !known.contains(row.id()) => {
                    if came.is_empty() {
                        came_after = above;
                    }
                    came.push(row.id().to_owned());
                }
                _ => {}
            }
        }
        let made =
            (decks.iter().rev().map(|deck| deck.id())).find(|deck| !self.decks.contains_key(*deck));
        let changed = made.or(came_after).filter(|_| !left.is_empty());
        self.turns_moved |= changed.is_some();
        for deck in &decks {
            let id = deck.id();
            let swapped = changed == Some(id);
            if !swapped && self.decks.contains_key(id) {
                continue;
            }
            if let Some(out) = self.decks.remove(id) {
                self.flights.extend(came.iter().cloned().zip(out));
                self.open.remove(&format!("chat.{session}.{id}"));
            }
            let turns = (deck.value().get("turns").and_then(Value::as_u64)).unwrap_or(1);
            let cards = (turns as usize).clamp(1, DECK_CARDS);
            let own = (0..cards).map(|i| {
                let conversation = chat.conversation().unwrap_or_default();
                format!("chat.{session}.{id}.{conversation}.{i}")
            });
            let flown = left.iter().filter(|_| swapped).cloned();
            let named: Vec<String> = flown.take(cards).collect();
            let rest = own.skip(named.len());
            self.decks
                .insert(id.to_owned(), named.iter().cloned().chain(rest).collect());
        }
        self.flights.retain(|row, _| now.contains(row.as_str()));
        self.decks
            .retain(|id, _| decks.iter().any(|deck| deck.id() == id));
        self.said = said().map(|row| row.id().to_owned()).collect();
    }
}

impl Item {
    /// Whether the row is a message of the chat as it stands, not one set aside or leaving.
    pub(super) fn starts_turn(&self) -> bool {
        matches!(self.turn, Turn::Message(_))
    }
}

/// Takes the turns that leave out of the rows of each chat, and puts back those that stay.
pub(super) fn refold(chats: &mut Tiles) {
    for (session, tile) in &mut chats.tiles {
        let fold = chats.talks.get(session).and_then(Talk::fold);
        if tile.fold == fold {
            continue;
        }
        tile.fold = fold;
        tile.read(session);
        if tile.row().is_some_and(|on| tile.at(on).is_none()) {
            tile.on = None;
        }
    }
}

/// The key of the row that holds the turns that leave.
pub(super) fn fold_key(session: &str) -> String {
    format!("chat.{session}.fold")
}

fn choose(state: &mut State, (pane, session): (&str, &str), row: &str, tx: &mut Tx) -> bool {
    let Some(chat) = state.facts.chats.get(session) else {
        return false;
    };
    let Some(row) = chat.rows().find(|held| held.id() == row).cloned() else {
        return false;
    };
    let Some(point) = Point::of(chat, &row) else {
        return false;
    };
    let talk = talk_of(state, session);
    if talk.sent_back.is_some() {
        return false;
    }
    let leaving = format!("chat.{session}.{}", row.id());
    talk.choose(point, Message::said_in(row.value()));
    talk::changed(state);
    point_files::ask(state, session, tx);
    crate::scroll::to_end_as_rows_fold(
        super::view_key(pane),
        (leaving, fold_key(session)),
        TURN_ROOM,
        tx,
    );
    super::set_at_bottom(state, session, true);
    tx.focus(composer_key(pane), false);
    state.tick(tx);
    true
}

impl Tile {
    /// Whether turns can leave the chat or come back to it.
    pub(super) fn turns_can_move(&self) -> bool {
        !self.points.is_empty() || !self.decks.is_empty()
    }

    /// The newest message that the chat can go back to, unless it goes back already.
    pub(super) fn last_point(&self) -> Option<&(String, bool)> {
        self.points.last().filter(|_| self.fold.is_none())
    }
}

pub(super) fn choose_last(state: &mut State, at: (&str, &str), tx: &mut Tx) -> bool {
    let tile = state.window.desk.chats.tiles.get(at.1);
    let last = tile.and_then(Tile::last_point).map(|(row, _)| row.clone());
    last.is_some_and(|row| choose(state, at, &row, tx))
}

/// Moves the chosen point `by` messages while its message is as the chat has it and no summary is
/// kept. Answers whether the key was for that.
pub(super) fn step(state: &mut State, at: (&str, &str), by: isize, tx: &mut Tx) -> bool {
    let chats = &state.window.desk.chats;
    let (Some(talk), Some(tile)) = (chats.talks.get(at.1), chats.tiles.get(at.1)) else {
        return false;
    };
    let kept = (talk.staged.as_ref())
        .and_then(|staged| staged.summary.as_ref())
        .is_some_and(Summary::is_kept);
    let Some(point) = talk.staged_point().filter(|_| !kept && talk.untouched()) else {
        return false;
    };
    let points = &tile.points;
    let next = (points.iter().position(|(row, _)| *row == point.row))
        .and_then(|now| points.get(now.checked_add_signed(by)?))
        .map(|(row, _)| row.clone());
    if let Some(row) = next {
        choose(state, at, &row, tx);
    }
    true
}

/// Puts the turns and the draft back. Answers whether a point was chosen.
pub(super) fn cancel(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) -> bool {
    let talk = talk_of(state, session);
    if !talk.unstage() {
        return false;
    }
    talk::changed(state);
    tx.release_stick_bottom(super::view_key(pane));
    state.tick(tx);
    true
}

/// A press of Esc that has nothing else to do. The second in a row goes back to the last message.
pub(super) fn escaped(state: &mut State, at: (&str, &str), again: bool, tx: &mut Tx) -> bool {
    if again && choose_last(state, at, tx) {
        return true;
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

/// Keeps an opened deck where it is while its turns arrive under it, also at the chat's end.
pub(super) fn read_in_place(state: &State, (pane, session): (&str, &str), key: &str, tx: &mut Tx) {
    let tile = state.window.desk.chats.tiles.get(session);
    let row = tile.and_then(|tile| Some(&tile.items.get(tile.at(key)?)?.row));
    if row.is_some_and(|row| row.kind() == Some(RowKind::WentBack)) {
        tx.release_stick_bottom(super::view_key(pane));
    }
}

pub(super) fn control(
    (pane, session): (&str, &str),
    row: &str,
    brings_back: bool,
    t: &Tokens,
) -> El {
    let help = match brings_back {
        true => "Go back to here",
        false => "Go back to here. This is final",
    };
    let (at, chosen) = ((pane.to_owned(), session.to_owned()), row.to_owned());
    let button = icon_button(
        format!("tile.{pane}.chat.back.{row}"),
        help,
        &icon::GO_BACK,
        IconSize::Regular,
    )
    .help(help)
    .on_press(move |state: &mut State, tx: &mut Tx| {
        choose(state, (&at.0, &at.1), &chosen, tx);
    })
    .build(t);
    El::from(button).group_opacity(0.0, 1.0)
}

fn counted(turns: usize) -> String {
    match turns {
        1 => "1 message".to_owned(),
        turns => format!("{turns} messages"),
    }
}

/// The card of the turns that leave with the next message.
pub(super) fn deck(
    state: &State,
    (pane, session): (&str, &str),
    folded: &Folded,
    [narrow, short_of_wide]: [bool; 2],
    t: &Tokens,
) -> El {
    let key = format!("tile.{pane}.chat.deck");
    let head = |controls: Vec<El>| {
        chat_deck_head(
            chat_deck(&key, folded.cards.clone(), t),
            format!("{} will leave", counted(folded.turns)),
            Some(folded.said.clone()),
            controls,
            t,
        )
    };
    if folded.sent {
        return chat_leaving_card(&key, vec![head(Vec::new())], t);
    }
    let at = (pane.to_owned(), session.to_owned());
    let close = icon_button(
        format!("{key}.cancel"),
        "Cancel",
        glyph::TIMES,
        IconSize::Regular,
    )
    .help("Cancel (Esc)")
    .on_press(move |state: &mut State, tx: &mut Tx| {
        cancel(state, (&at.0, &at.1), tx);
    })
    .build(t);
    let choices: Vec<El> = (point_files::button(state, (pane, session), t).into_iter())
        .chain(summary::button(state, (pane, session), t))
        .collect();
    let (beside, below) = match narrow || (short_of_wide && choices.len() > 1) {
        true => (Vec::new(), choices),
        false => (choices, Vec::new()),
    };
    let head = head(beside.into_iter().chain([close.into()]).collect());
    let below = (!below.is_empty()).then(|| chat_deck_controls(below));
    let summary = summary::staged(state, (pane, session), t);
    let parts = [head].into_iter().chain(below).chain(summary).collect();
    chat_leaving_card(&key, parts, t)
}

/// A control of a go-back: `icon` and its `name`, or the icon alone where the chat is `narrow`.
fn head_control(
    key: String,
    (name, help): (&'static str, &str),
    icon: &'static rune::Icon,
    (narrow, open): (bool, Option<bool>),
    press: impl Fn(&mut State, &mut Tx) + 'static,
    t: &Tokens,
) -> El {
    if narrow {
        let button = icon_button(key, name, icon, IconSize::Regular).help(help);
        let button = match open {
            Some(open) => button.expanded(open),
            None => button,
        };
        return button.on_press(press).build(t).into();
    }
    let button = Button::new(name)
        .look(Look::Quiet)
        .size(Size::Compact)
        .leading(attn_ui::system::icon(
            icon,
            IconSize::Small,
            t.text_secondary,
        ))
        .help(help);
    let button = match open {
        Some(open) => button.expanded(open),
        None => button,
    };
    El::from(button.on_press(press).build(t)).key(key)
}

/// A go-back in its card: the deck of the turns set aside, the controls that read them and bring
/// them back, and `summary`, what the agent got of them.
pub(super) fn set_aside(
    (pane, session, key): (&str, &str, &str),
    row: &Row,
    flights: &[String],
    (open, unread, narrow): (bool, bool, bool),
    summary: Option<El>,
    t: &Tokens,
) -> El {
    let value = row.value();
    let id = row.id();
    let turns = value.get("turns").and_then(Value::as_u64).unwrap_or(1) as usize;
    let words = match open {
        true => ("Hide", "Hide what was set aside"),
        false => ("Read", "Read what was set aside"),
    };
    let read = {
        let (pane, session, key) = (pane.to_owned(), session.to_owned(), key.to_owned());
        move |state: &mut State, tx: &mut Tx| {
            read_in_place(state, (&pane, &session), &key, tx);
            super::fold_or_unfold(state, &session, &key);
        }
    };
    let read = head_control(
        format!("tile.{pane}.chat.aside.{id}"),
        words,
        &icon::EYE,
        (narrow, Some(open)),
        read,
        t,
    );
    let returns = value.get("brings_back").and_then(Value::as_bool) == Some(true);
    let files = value.get("files").and_then(Value::as_i64).unwrap_or(0);
    let with_files = match files {
        0 => String::new(),
        files => format!(" and {}", point_files::counted(files)),
    };
    let swap = row.went_back().filter(|_| returns).map(|go_back| {
        let help = format!("Bring {}{with_files} back", counted(turns));
        let (pane_p, session) = (pane.to_owned(), session.to_owned());
        head_control(
            format!("tile.{pane}.chat.bring_back.{id}"),
            ("Bring back", &help),
            &icon::SWAP,
            (narrow, None),
            move |state: &mut State, tx: &mut Tx| {
                tx.release_stick_bottom(super::view_key(&pane_p));
                talk::bring_back(state, &session, go_back, tx)
            },
            t,
        )
    });
    let said = (value.get("said").and_then(Value::as_str))
        .map(super::minimap::words_in_short)
        .filter(|said| !said.is_empty());
    let head = chat_deck_head(
        chat_deck(
            &format!("tile.{pane}.chat.aside.{id}.deck"),
            flights.to_vec(),
            t,
        ),
        format!("{}{with_files} set aside", counted(turns)),
        said,
        [read].into_iter().chain(swap).collect(),
        t,
    );
    let unread = (open && unread).then(|| chat_card_notice("Couldn't read what was set aside", t));
    rune::col()
        .w_full()
        .child(head)
        .children(summary)
        .children(unread)
}
