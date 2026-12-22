use std::ops::Range;

use attn_client::{Facts, Row, RowKind, TileKey};
use attn_ui::Tokens;
use attn_ui::blocks::chat_notice;
use rune::El;
use serde_json::Value;

use crate::State;
use crate::visibility::SurfaceVisibility;

/// Records the rows of the chat of `session` in view, and when a card comes into view or
/// leaves it, lets attn start the card's script or drop it.
pub(super) fn seen(state: &mut State, session: &str, range: Range<usize>) -> bool {
    let Some(tile) = state.window.desk.chats.tiles.get_mut(session) else {
        return false;
    };
    if tile.seen == range {
        return false;
    }
    let cards_moved = (tile.seen.clone().chain(range.clone())).any(|i| {
        tile.items
            .get(i)
            .is_some_and(|item| item.row.kind() == Some(RowKind::Card))
    });
    tile.seen = range;
    if cards_moved {
        crate::markdown::keys::follow(state);
    }
    cards_moved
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
    let value = row.value();
    let in_view =
        (state.window.desk.chats.tiles.get(session)).is_some_and(|tile| tile.seen.contains(&i));
    let drawn = (in_view && has_its_subject(state, row))
        .then(|| {
            let subject = value
                .get("subject")
                .map_or(attn_tile::Data::Nil, crate::scripts::data_of);
            crate::module::card(state, pane, &key(session, row), &named(value), subject, t)
        })
        .flatten();
    drawn.unwrap_or_else(|| chat_notice(text(value, "text"), t.text_secondary))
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
    names.iter().all(|(kind, id)| {
        let id = id.as_str().unwrap_or_default();
        match kind.as_str() {
            "seed" => facts
                .garden
                .of(&facts.profiles.selected)
                .iter()
                .any(|seed| seed.id == id),
            "ask" => facts.asks.iter().any(|ask| ask.id == id),
            "bot" => {
                facts.bots.iter().any(|bot| bot.id == id) && facts.bot_versions.contains_key(id)
            }
            _ => true,
        }
    })
}
