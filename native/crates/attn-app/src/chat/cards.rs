use std::collections::{BTreeMap, HashSet};
use std::ops::Range;

use attn_client::{Chat, Facts, Row, RowKind, TileKey};
use attn_ui::Tokens;
use attn_ui::blocks::chat_notice;
use rune::El;
use serde_json::Value;

use crate::State;
use crate::visibility::SurfaceVisibility;

/// Records the rows of the chat of `session` in view, and when a card comes into view or
/// leaves it, lets attn start the card's script or drop it. True when the tile draws anew: a card
/// moved, or the end of a failed run, whose bar shows while its row is out of view.
pub(super) fn seen(state: &mut State, session: &str, range: Range<usize>) -> bool {
    let Some(tile) = state.window.desk.chats.tiles.get_mut(session) else {
        return false;
    };
    if tile.seen == range {
        return false;
    }
    let moved = |shows: fn(&Row) -> bool| {
        (tile.seen.clone().chain(range.clone()))
            .filter(|i| tile.seen.contains(i) != range.contains(i))
            .any(|i| tile.items.get(i).is_some_and(|item| shows(&item.row)))
    };
    let cards_moved = moved(|row| row.kind() == Some(RowKind::Card));
    let failure_moved = moved(super::failure::ends_on_card);
    tile.seen = range;
    if failure_moved {
        state.window.desk.chats.revision += 1;
    }
    if cards_moved {
        crate::markdown::keys::follow(state);
    }
    cards_moved || failure_moved
}

/// The card `row`, the `i`th row of the chat of `session`: its module's screen while the row
/// is in view and what its subject names has arrived, else its text line.
pub(super) fn card(
    state: &State,
    pane: &str,
    session: &str,
    (i, row): (usize, &Row),
    t: &Tokens,
) -> El {
    let chats = &state.window.desk.chats;
    let in_view = (chats.tiles.get(session)).is_some_and(|tile| tile.seen.contains(&i));
    let drawn = in_view
        .then(|| {
            let drawn = chats.cards_drawn.borrow_mut().remove(&key(session, row));
            drawn.unwrap_or_else(|| screen(state, pane, session, row, t))
        })
        .flatten();
    drawn.unwrap_or_else(|| chat_notice(text(row.value(), "text"), t.text_secondary))
}

/// Draws the cards in view in the chats on screen, which their rows take when the chats build
/// them later in the same frame.
pub(crate) fn draw_cards(state: &State, t: &Tokens) {
    let vis = SurfaceVisibility::layout(state);
    let panes = vis.visible_panes(&state.facts);
    let drawn = rows_in_view(state)
        .filter_map(|(session, row)| {
            let pane = panes.iter().find(|pane| pane.session_id == session)?;
            let drawn = screen(state, &pane.pane_id, session, row, t);
            Some((key(session, row), drawn))
        })
        .collect();
    state.window.desk.chats.cards_drawn.replace(drawn);
}

fn screen(state: &State, pane: &str, session: &str, row: &Row, t: &Tokens) -> Option<El> {
    if !has_its_subject(state, row) {
        return None;
    }
    let value = row.value();
    let subject = value
        .get("subject")
        .map_or(attn_tile::Data::Nil, crate::scripts::data_of);
    crate::module::card(state, pane, &key(session, row), &named(value), subject, t)
}

fn rows_in_view(state: &State) -> impl Iterator<Item = (&str, &Row)> {
    (state.window.desk.chats.tiles.iter()).flat_map(|(session, tile)| {
        (tile.items.get(tile.seen.clone()).unwrap_or_default().iter())
            .filter(|item| item.row.kind() == Some(RowKind::Card))
            .map(move |item| (session.as_str(), &*item.row))
    })
}

fn rows_on_screen<'a>(
    state: &'a State,
    vis: &SurfaceVisibility,
) -> impl Iterator<Item = (&'a str, &'a Row)> {
    let on_screen = vis.visible_panes(&state.facts);
    rows_in_view(state)
        .filter(move |(session, _)| on_screen.iter().any(|pane| pane.session_id == *session))
}

/// The subjects of the cards in view in the chats on screen, whether they have arrived or not.
pub(crate) fn subjects_shown<'a>(
    state: &'a State,
    vis: &SurfaceVisibility,
) -> impl Iterator<Item = &'a Value> {
    rows_on_screen(state, vis).filter_map(|(_, row)| row.value().get("subject"))
}

/// The asks that the cards in the chats on screen name, in view or not.
pub(crate) fn asks_named<'a>(
    state: &'a State,
    vis: &SurfaceVisibility,
) -> impl Iterator<Item = String> + 'a {
    let on_screen: HashSet<String> = (vis.visible_panes(&state.facts).iter())
        .map(|pane| pane.session_id.clone())
        .collect();
    (state.window.desk.chats.tiles.iter())
        .filter(move |(session, _)| on_screen.contains(*session))
        .flat_map(|(_, tile)| tile.items.iter())
        .filter(|item| item.row.kind() == Some(RowKind::Card))
        .filter_map(|item| Some(ask_of(&item.row)?.to_owned()))
}

pub(super) fn ask_of(row: &Row) -> Option<&str> {
    row.value().get("subject")?.get("ask")?.as_str()
}

/// The answered asks that a card of `chat` shows with their answers. `draws` keeps, for each
/// card, whether its screen drew the ask it names when it last ran: a card not drawn yet is
/// taken to draw it, so that the chat does not move as it comes into view.
pub(super) fn answers_shown(
    facts: &Facts,
    scripts: &crate::scripts::Scripts,
    session: &str,
    chat: &Chat,
    draws: &mut BTreeMap<String, bool>,
) -> HashSet<String> {
    chat.rows()
        .filter(|row| row.kind() == Some(RowKind::Card))
        .filter_map(|row| {
            let id = ask_of(row)?;
            facts.ask(id)?.reply.as_ref()?;
            let drawable = arrived(facts, row.value().get("subject")?)
                && crate::module::has_card(facts, &named(row.value()));
            if let Some(drew) = scripts.asks_named_at(&key(session, row)) {
                draws.insert(row.id().to_owned(), drew.contains(id));
            }
            let draws = draws.get(row.id()).copied().unwrap_or(true);
            (drawable && draws).then(|| id.to_owned())
        })
        .collect()
}

/// The cards in view in every chat attn holds, whose scripts attn keeps.
pub(crate) fn in_view(state: &State) -> Vec<TileKey> {
    rows_in_view(state)
        .map(|(session, row)| key(session, row))
        .collect()
}

/// The cards in view in the chats on screen whose subject has arrived, whose scripts run.
pub(crate) fn shown(state: &State, vis: &SurfaceVisibility) -> Vec<TileKey> {
    rows_on_screen(state, vis)
        .filter(|(_, row)| has_its_subject(state, row))
        .map(|(session, row)| key(session, row))
        .collect()
}

/// The module screen the card at `key` draws, as `<module>/<screen>`.
pub(crate) fn screen_at(state: &State, key: &TileKey) -> Option<String> {
    let (session, card) = key.tile.split_once('/')?;
    let tile = state.window.desk.chats.tiles.get(session)?;
    (tile.items.iter())
        .find(|item| item.row.kind() == Some(RowKind::Card) && item.row.id() == card)
        .map(|item| named(item.row.value()))
}

fn key(session: &str, row: &Row) -> TileKey {
    crate::module::card_key(session, row.id())
}

fn named(value: &Value) -> String {
    format!("{}/{}", text(value, "module"), text(value, "screen"))
}

fn text<'a>(value: &'a Value, field: &str) -> &'a str {
    value.get(field).and_then(Value::as_str).unwrap_or_default()
}

fn has_its_subject(state: &State, row: &Row) -> bool {
    (row.value().get("subject")).is_none_or(|subject| arrived(&state.facts, subject))
}

fn arrived(facts: &Facts, subject: &Value) -> bool {
    let Some(names) = subject.as_object() else {
        return true;
    };
    let automation = crate::module::automation_named(subject);
    if automation.is_some_and(|id| !facts.automation_versions.contains_key(&id)) {
        return false;
    }
    let skill_change = crate::module::skill_change_named(subject);
    if skill_change.is_some_and(|change| !facts.bot_skills.changes.contains_key(&change)) {
        return false;
    }
    names.iter().all(|(kind, id)| {
        let id = id.as_str().unwrap_or_default();
        match kind.as_str() {
            "seed" => {
                let read = facts.plots_read.get(id);
                let garden = facts.garden.of(&facts.profiles.selected);
                read.is_some_and(|read| !read.seeds.is_empty())
                    || garden.iter().any(|seed| seed.id == id)
            }
            "ask" => facts.ask(id).is_some(),
            "exchange" => facts.bot_exchanges.contains_key(id),
            "bot" => {
                facts.bots.iter().any(|bot| bot.id == id) && facts.bot_versions.contains_key(id)
            }
            _ => true,
        }
    })
}
