use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use attn_client::{Chat, Facts};
use attn_protocol::{ChatTree, ChatTreeMessage, ChatTreePlace};
use attn_ui::blocks::{
    CHAT_TREE_BESIDE, CHAT_TREE_ROW, ChatTreeLines, HeaderEnd, TreePlace, chat_tree, chat_tree_row,
};
use attn_ui::{Glyph, Tokens, icon};
use rune::{El, Key, KeyEvent, Tx, col};
use rune_kit::ScrollBar;
use serde_json::Value;

use super::place::{self, latest, state_number};
use super::state_line::is_live;
use super::talk::{self, composer_key, talk_of};
use super::{Tile, Tiles};
use crate::State;
use crate::requests::{Answer, Failure};

/// The places of a chat, in the order that the tree draws them.
#[derive(Default)]
pub(super) struct Tree {
    places: HashMap<i64, ChatTreePlace>,
    children: HashMap<i64, Vec<i64>>,
    newest: HashMap<i64, i64>,
    rows: Vec<Row>,
    at: HashMap<i64, usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Row {
    place: i64,
    depth: usize,
    /// The place after which the row's branch leaves the one around it, 0 for the chat's start.
    around: Option<i64>,
}

impl Tree {
    /// `places` come oldest first, so a place always comes after the one that it follows.
    pub(super) fn of(places: Vec<ChatTreePlace>) -> Tree {
        let mut tree = Tree::default();
        for place in &places {
            let siblings = tree.children.entry(place.after).or_default();
            siblings.push(place.entry);
        }
        for place in places.iter().rev() {
            let own = *tree.newest.entry(place.entry).or_insert(place.entry);
            let above = tree.newest.entry(place.after).or_insert(own);
            *above = own.max(*above);
        }
        tree.places = (places.into_iter())
            .map(|place| (place.entry, place))
            .collect();
        tree.rows = tree.ordered();
        tree.at = (tree.rows.iter().enumerate())
            .map(|(i, row)| (row.place, i))
            .collect();
        tree
    }

    /// The branch with the newest message stays straight, and each other branch goes one deeper
    /// under the place where it began.
    fn ordered(&self) -> Vec<Row> {
        let mut rows = Vec::with_capacity(self.places.len());
        let mut ahead = vec![Row {
            place: 0,
            depth: 0,
            around: None,
        }];
        while let Some(row) = ahead.pop() {
            if row.place != 0 {
                rows.push(row);
            }
            let Some(main) = self.newest_after(row.place) else {
                continue;
            };
            ahead.push(Row { place: main, ..row });
            let others = self.children[&row.place].iter().rev();
            ahead.extend(others.filter(|place| **place != main).map(|place| Row {
                place: *place,
                depth: row.depth + 1,
                around: Some(row.place),
            }));
        }
        rows
    }

    fn newest_after(&self, place: i64) -> Option<i64> {
        let children = self.children.get(&place)?;
        (children.iter().copied()).max_by_key(|child| self.newest.get(child))
    }

    pub(super) fn place(&self, place: i64) -> Option<&ChatTreePlace> {
        self.places.get(&place)
    }

    pub(super) fn is_followed(&self, place: i64) -> bool {
        self.children.contains_key(&place)
    }

    /// The end of the branch that goes on from `place` with the newest message.
    pub(super) fn end_from(&self, mut place: i64) -> i64 {
        while let Some(next) = self.newest_after(place) {
            place = next;
        }
        place
    }

    /// The places from `place` back to the first message of its branch.
    fn back_from(&self, place: i64) -> impl Iterator<Item = &ChatTreePlace> {
        std::iter::successors(self.place(place), |at| self.place(at.after))
    }

    /// How many messages of the branch to `latest` the branch to `place` does not have.
    pub(super) fn left_behind(&self, latest: i64, place: i64) -> usize {
        let kept: HashSet<i64> = self.back_from(place).map(|at| at.entry).collect();
        (self.back_from(latest))
            .take_while(|at| !kept.contains(&at.entry))
            .count()
    }

    /// Whether a message went on after `place` before the message `entry` did.
    pub(super) fn begins_branch(&self, entry: i64) -> bool {
        let after = self.place(entry).map(|place| place.after);
        (after.and_then(|after| self.children.get(&after)))
            .is_some_and(|siblings| siblings.first() != Some(&entry))
    }

    /// The row before or after that of `place`, or the first when the tree does not list it.
    fn beside(&self, place: i64, by: isize) -> Option<i64> {
        let to = match self.at.get(&place) {
            Some(at) => at.checked_add_signed(by)?,
            None => 0,
        };
        self.rows.get(to).map(|row| row.place)
    }

    fn deepest(&self) -> usize {
        self.rows.iter().map(|row| row.depth).max().unwrap_or(0)
    }
}

/// A tree as the screen draws it while it shows one of its places.
struct Drawn {
    tree: Rc<Tree>,
    /// The places on the way to the one shown, by the place before each.
    way: HashMap<i64, i64>,
    shown: i64,
    latest: i64,
    deepest: usize,
}

impl Drawn {
    fn of(tree: Rc<Tree>, shown: i64, latest: i64) -> Drawn {
        Drawn {
            way: (tree.back_from(shown))
                .map(|at| (at.after, at.entry))
                .collect(),
            deepest: tree.deepest(),
            tree,
            shown,
            latest,
        }
    }

    fn row(&self, i: usize) -> Option<TreePlace> {
        let row = self.tree.rows.get(i)?;
        let place = self.tree.place(row.place)?;
        let on_the_way = self.way.get(&place.after) == Some(&place.entry);
        let said = match place.pictures {
            Some(pictures) if place.said.trim().is_empty() => {
                super::pictures::counted(pictures as usize)
            }
            _ => super::minimap::words_in_short(&place.said),
        };
        Some(TreePlace {
            said,
            added: place.added.unwrap_or(0),
            removed: place.removed.unwrap_or(0),
            depth: row.depth,
            lines: ChatTreeLines {
                past: self.past(i, row),
                from: (place.after != 0).then_some(on_the_way),
                branches_off: row.around == Some(place.after),
                on: (self.tree.is_followed(place.entry))
                    .then(|| self.way.contains_key(&place.entry)),
            },
            on_the_way,
            shown: place.entry == self.shown,
            latest: place.entry == self.latest && self.shown != self.latest,
        })
    }

    /// The branches around the row `i` that go on below it.
    fn past(&self, i: usize, row: &Row) -> Vec<(usize, bool)> {
        let around = std::iter::successors(row.around, |place| {
            self.tree.rows[*self.tree.at.get(place)?].around
        });
        (around.enumerate())
            .take_while(|(_, place)| *place != 0)
            .map(|(out, place)| {
                let leads = (self.way.get(&place)).is_some_and(|next| self.tree.at[next] > i);
                (row.depth - 1 - out, leads)
            })
            .collect()
    }
}

/// What a tree was read for: another one is read when any of it changes.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ReadFor {
    place: i64,
    branches: i64,
    working: bool,
    model: Option<Value>,
}

/// A chat's tree as the app holds it.
#[derive(Default)]
pub(super) struct Reading {
    of: Option<ReadFor>,
    asked: Option<String>,
    held: Option<Rc<Tree>>,
    revision: u64,
}

impl Tile {
    pub(super) fn tree(&self) -> Option<&Rc<Tree>> {
        self.tree.held.as_ref()
    }

    /// Whether the chat is too narrow to show its tree beside it.
    pub(super) fn covered_by_its_tree(&self) -> bool {
        self.width.is_some_and(|width| width < CHAT_TREE_BESIDE)
    }
}

/// Reads the tree of the chat of `session` when it changed since the last read.
pub(super) fn follow(state: &mut State, session: &str, tx: &mut Tx) {
    let Some(chat) = state.facts.chats.get(session).filter(|chat| chat.held()) else {
        return;
    };
    let of = latest(chat).map(|place| ReadFor {
        place,
        branches: state_number(chat, "branches").unwrap_or(1),
        working: !talk::idle(chat),
        model: (chat.state()).and_then(|state| state.pointer("/model/harness").cloned()),
    });
    let live = is_live(&state.facts, chat);
    let request = state.next_request_id();
    let Some(tile) = state.window.desk.chats.tiles.get_mut(session) else {
        return;
    };
    if of.is_none() {
        tile.tree = Reading::default();
        return;
    }
    if !live {
        tile.tree.of = None;
        return;
    }
    if tile.tree.of == of {
        return;
    }
    tile.tree.of = of;
    tile.tree.asked = Some(request.clone());
    let message = ChatTreeMessage {
        request_id: request.clone(),
        session_id: attn_protocol::SessionID::new(session),
        ..ChatTreeMessage::new()
    };
    let (session, asked) = (session.to_owned(), request.clone());
    state.ask_as(
        request,
        &message,
        move |state: &mut State, answer: Answer, tx: &mut Tx| {
            let chats = &mut state.window.desk.chats;
            let Some(tile) = chats.tiles.get_mut(&session) else {
                return;
            };
            if tile.tree.asked.as_ref() != Some(&asked) {
                return;
            }
            tile.tree.asked = None;
            match answer.settled() {
                Ok(reply) => {
                    let page = reply.body.get("page").cloned().unwrap_or_default();
                    match serde_json::from_value::<ChatTree>(page) {
                        Ok(tree) => tile.tree.held = Some(Rc::new(Tree::of(tree.places))),
                        Err(why) => eprintln!("attn-app: dropped an unreadable chat tree: {why}"),
                    }
                    tile.tree.revision += 1;
                    chats.revision += 1;
                    state.tick(tx);
                }
                Err(Failure::Lost(_)) => tile.tree.of = None,
                Err(Failure::Refused(why)) => {
                    eprintln!("attn-app: could not read the tree of chat {session}: {why}");
                }
            }
        },
        tx,
    );
}

pub(super) fn has_branches(chat: &Chat) -> bool {
    latest(chat).is_some() && state_number(chat, "branches") > Some(1)
}

fn list_key(pane: &str) -> String {
    format!("tile.{pane}.chat.tree.rows")
}

fn row_key(pane: &str, place: i64) -> String {
    format!("tile.{pane}.chat.tree.{place}")
}

pub(super) fn open(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) {
    talk_of(state, session).tree_open = true;
    talk::changed(state);
    tx.focus_and_reveal(list_key(pane), false);
    if let Some(shown) = place::shown(state, session) {
        crate::scroll::row_into_view(list_key(pane), row_key(pane, shown), tx);
    }
    state.tick(tx);
}

/// Closes the tree. Answers whether it was open.
pub(super) fn close(state: &mut State, (pane, session): (&str, &str), tx: &mut Tx) -> bool {
    if !std::mem::take(&mut talk_of(state, session).tree_open) {
        return false;
    }
    talk::changed(state);
    tx.focus_and_reveal(composer_key(pane), false);
    state.tick(tx);
    true
}

fn toggle(state: &mut State, at: (&str, &str), tx: &mut Tx) {
    if !close(state, at, tx) {
        open(state, at, tx);
    }
}

fn is_open(tiles: &Tiles, chat: &Chat, session: &str) -> bool {
    has_branches(chat) && (tiles.talks.get(session)).is_some_and(|talk| talk.tree_open)
}

/// How the control that opens a chat's tree stands: whether the tree is open, and the word after
/// its icon, once the open tree covers the chat.
struct Opener {
    open: bool,
    said: Option<&'static str>,
}

fn opener(facts: &Facts, tiles: &Tiles, session: &str) -> Option<Opener> {
    let chat = facts.chats.get(session).filter(|chat| has_branches(chat))?;
    let tile = tiles.tiles.get(session)?;
    let open = is_open(tiles, chat, session);
    let said = (open && tile.covered_by_its_tree()).then_some("Close");
    Some(Opener { open, said })
}

/// How much of a header's width the control that opens the tree takes.
pub(crate) fn button_width(facts: &Facts, tiles: &Tiles, session: &str) -> f32 {
    opener(facts, tiles, session).map_or(0.0, |opener| HeaderEnd::width(opener.said))
}

/// The control that opens the tree of the chat in `pane`, once the chat has more than one branch.
pub(crate) fn button(state: &State, (pane, session): (&str, &str), t: &Tokens) -> Option<El> {
    let Opener { open, said } = opener(&state.facts, &state.window.desk.chats, session)?;
    let (label, mark) = match (open, said) {
        (false, _) => ("Show the tree", Glyph::from(&icon::CHAT_TREE)),
        (true, None) => ("Close the tree", Glyph::from(&icon::CHAT_TREE)),
        (true, Some(_)) => ("Close the tree", Glyph::from(attn_ui::glyph::TIMES)),
    };
    let at = (pane.to_owned(), session.to_owned());
    Some(
        HeaderEnd::new(format!("tile.{pane}.chat.tree.open"), label, mark, said)
            .expanded(open)
            .help("The tree of this chat (Esc Esc)")
            .on_press(move |state: &mut State, tx: &mut Tx| toggle(state, (&at.0, &at.1), tx))
            .build(t),
    )
}

/// The open tree of a chat.
pub(super) fn view(
    tiles: &Tiles,
    chat: &Chat,
    (pane, session): (&str, &str),
    t: &Tokens,
) -> Option<El> {
    if !is_open(tiles, chat, session) {
        return None;
    }
    let tile = tiles.tiles.get(session)?;
    let (tree, latest) = (tile.tree()?.clone(), latest(chat)?);
    let shown = (tiles.talks.get(session)?.showing()).unwrap_or(latest);
    let count = tree.rows.len();
    let drawn = Rc::new(Drawn::of(tree, shown, latest));
    let rows = col()
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            count,
            CHAT_TREE_ROW,
            {
                let (pane, drawn) = (pane.to_owned(), drawn.clone());
                move |_: &State, i| {
                    let row = drawn.tree.rows.get(i);
                    Cow::Owned(row.map_or(String::new(), |row| row_key(&pane, row.place)))
                }
            },
            {
                let (at, t) = ((pane.to_owned(), session.to_owned()), *t);
                move |_: &State, i| {
                    let (Some(row), Some(place)) = (drawn.tree.rows.get(i), drawn.row(i)) else {
                        return rune::el();
                    };
                    let (at, to) = (at.clone(), row.place);
                    chat_tree_row(row_key(&at.0, to), &place, drawn.deepest, &t).on_press(
                        move |state: &mut State, tx: &mut Tx| choose(state, (&at.0, &at.1), to, tx),
                    )
                }
            },
        )
        .virtual_rows_version(tile.tree.revision);
    let list = col()
        .key(list_key(pane))
        .role("tree")
        .label("The messages of this chat, by branch")
        .focusable(true)
        .active_descendant(row_key(pane, shown))
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(rows)
        .on_key({
            let at = (pane.to_owned(), session.to_owned());
            move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| key(state, (&at.0, &at.1), ev, tx)
        })
        .scroll_bar_styled(attn_ui::document_scroll_bar(t));
    Some(chat_tree(
        format!("tile.{pane}.chat.tree"),
        list,
        tile.covered_by_its_tree(),
        t,
    ))
}

fn choose(state: &mut State, at: (&str, &str), to: i64, tx: &mut Tx) {
    place::look(state, at, to, tx);
    let covers = (state.window.desk.chats.tiles.get(at.1)).is_some_and(Tile::covered_by_its_tree);
    if covers {
        close(state, at, tx);
    }
}

fn key(state: &mut State, at: (&str, &str), ev: &KeyEvent, tx: &mut Tx) -> bool {
    if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.shift {
        return false;
    }
    let by = match ev.key {
        Key::Up => -1,
        Key::Down => 1,
        Key::Enter => {
            let covers =
                (state.window.desk.chats.tiles.get(at.1)).is_some_and(Tile::covered_by_its_tree);
            if !(covers && close(state, at, tx)) {
                tx.focus_and_reveal(composer_key(at.0), false);
            }
            return true;
        }
        Key::Escape => {
            if !place::back_to_latest(state, at, tx) {
                close(state, at, tx);
            }
            return true;
        }
        _ => return false,
    };
    let tree = (state.window.desk.chats.tiles.get(at.1)).and_then(Tile::tree);
    let to = tree
        .zip(place::shown(state, at.1))
        .and_then(|(tree, shown)| tree.beside(shown, by));
    if let Some(to) = to {
        place::look(state, at, to, tx);
        crate::scroll::row_into_view(list_key(at.0), row_key(at.0, to), tx);
    }
    true
}
