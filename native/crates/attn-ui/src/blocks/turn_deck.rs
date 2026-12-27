use rune::{Color, El, Spring, col, row};

use super::chat::{CHAT_MEASURE, RowGap, chat_notice, spaced_row};
use crate::Tokens;
use crate::colors::mix_srgb;
use crate::system::{
    IconSize, Radius, Space, Type, count_badge, door, focus, glyph, shimmer_words, words,
};

const DECK_WIDTH: f32 = 430.0;
const DECK_CARD: f32 = 50.0;
const DECK_STEP: f32 = 7.0;
const MINI_DECK: (f32, f32) = (48.0, 32.0);
const MINI_CARD: (f32, f32) = (30.0, 19.0);
const MINI_STEP: f32 = 4.0;
/// How far the count sits inside the small deck's corner, so it touches the card of a single turn.
const MINI_COUNT_INSET: f32 = 4.0;
const FANNED: f32 = 1.08;
const ASIDE_RAIL: f32 = 2.0;
const ASIDE_STRENGTH: f32 = 0.55;

/// How many of its turns a deck draws as cards.
pub const DECK_CARDS: usize = 4;

/// The fold of a turn into its deck, near the 480 ms of the mock on s-t0xqm1.
const FOLD: Spring = Spring::new(0.42, 0.12);

/// The room a turn takes in the chat opens and closes with the flight of its card, and does not
/// spring past its end, so the turns around it move one way.
pub const TURN_ROOM: Spring = Spring::new(FOLD.duration, 0.0);

/// An element that flies to the one of the same `flight` which takes its place, as a message does
/// to its card in a deck and back.
pub(crate) fn folds(e: El, flight: String) -> El {
    e.matched(flight).matched_crop().matched_motion(FOLD)
}

/// A turn as a card of a deck: the `flight` it shares with its message in the chat, and its words.
pub struct DeckCard {
    pub flight: String,
    pub said: String,
}

fn edge(t: &Tokens) -> Color {
    mix_srgb(t.bg_tile, t.focus, 0.5)
}

fn count(turns: usize, t: &Tokens) -> El {
    count_badge(turns, t.focus, crate::ink_on(t.focus, t))
}

/// The turns that a go-back takes out of the chat, as a deck with its first turn in front.
pub fn chat_turn_deck(key: &str, cards: Vec<DeckCard>, turns: usize, t: &Tokens) -> El {
    let behind = cards.len().saturating_sub(1) as f32;
    let drawn = (cards.into_iter().enumerate().rev()).map(|(depth, card)| {
        let inset = depth as f32 * DECK_STEP;
        let face = door::gap(
            door::inset(row().items_center(), Space::S12, Space::S0),
            Space::S8,
        )
        .key(format!("{key}.{}", card.flight))
        .pin(Some(inset), Some(inset), Some(inset), None)
        .h(DECK_CARD)
        .fill(t.bg_elevated)
        .border(1.0, edge(t))
        .child(
            words(card.said, Type::Body, t.text_secondary)
                .single_line()
                .truncate()
                .grow(1.0)
                .min_w(0.0),
        )
        .children((depth == 0).then(|| count(turns, t)));
        folds(door::corner(face, Radius::Panel), card.flight)
    });
    let deck = col()
        .key(key.to_owned())
        .w_full()
        .max_w(DECK_WIDTH)
        .h(DECK_CARD + behind * DECK_STEP)
        .children(drawn);
    focus::ring(door::corner(deck, Radius::Panel), t)
}

/// The staged deck above its controls, and under them the summary of its turns.
pub fn chat_deck_row(deck: El, controls: Vec<El>, summary: Option<El>) -> El {
    let controls = (!controls.is_empty())
        .then(|| door::gap(row().items_center(), Space::S8).children(controls));
    door::gap(col().w_full().items_center(), Space::S8)
        .child(deck)
        .children(controls)
        .children(summary)
}

/// What a summary's card says of it: words that rest, or words with light running through them
/// while the summary is written.
pub enum SummaryTitle {
    Rests(String),
    Runs(String),
}

/// The summary of the turns that leave, as wide as their deck: its title beside the control that
/// removes it, over its words. Its edge lights while the person `writes` in it.
pub fn chat_turn_summary(
    key: &str,
    title: SummaryTitle,
    remove: Option<El>,
    said: Option<El>,
    writes: bool,
    t: &Tokens,
) -> El {
    let title = match title {
        SummaryTitle::Rests(title) => words(title, Type::Name, t.focus)
            .single_line()
            .truncate()
            .min_w(0.0),
        SummaryTitle::Runs(title) => shimmer_words(
            format!("{key}.title"),
            title,
            Type::Name,
            t.focus,
            t.bg_elevated,
        ),
    };
    let head = door::gap(row().w_full().items_center(), Space::S8)
        .child(title.grow(1.0))
        .children(remove);
    let card = door::gap(door::inset(col(), Space::S12, Space::S8), Space::S4)
        .key(key.to_owned())
        .w_full()
        .max_w(DECK_WIDTH)
        .self_center()
        .fill(t.bg_elevated)
        .border(1.0, if writes { t.focus } else { edge(t) })
        .child(head)
        .children(said);
    door::corner(card, Radius::Panel)
}

/// Why there is no summary of the turns that leave, as wide as their deck.
pub fn chat_no_summary(why: String, t: &Tokens) -> El {
    col()
        .w_full()
        .max_w(DECK_WIDTH)
        .self_center()
        .child(chat_notice(why, t.warning))
}

/// The words of a summary, which the person edits in its card.
pub fn chat_summary_field(edit: &rune::TextEdit, t: &Tokens) -> El {
    crate::system::text_input(edit, Type::Body)
        .w_full()
        .color(t.text_primary)
        .caret(t.text_primary, crate::kit(t).selection())
}

/// The small deck of the turns a go-back set aside, or the mark that closes it while they show.
pub fn chat_mini_deck(key: &str, flights: Vec<String>, turns: usize, open: bool, t: &Tokens) -> El {
    let (width, height) = MINI_DECK;
    let deck = row()
        .key(key.to_owned())
        .role("button")
        .expanded(open)
        .focusable(true)
        .size(width, height)
        .hover_group();
    let deck = match open {
        true => deck.center().child(glyph(
            crate::glyph::TIMES,
            IconSize::Regular,
            t.text_tertiary,
        )),
        false => deck
            .children(
                (flights.into_iter().enumerate().rev()).map(|(depth, flight)| {
                    let step = depth as f32 * MINI_STEP;
                    let face = rune::el()
                        .key(format!("{key}.{flight}"))
                        .absolute(step, step)
                        .size(MINI_CARD.0, MINI_CARD.1)
                        .fill(t.bg_elevated)
                        .border(1.0, edge(t))
                        .group_scale(FANNED);
                    folds(door::corner(face, Radius::Tag), flight).matched_in_place()
                }),
            )
            .child(count(turns, t).pin(None, None, Some(MINI_COUNT_INSET), Some(MINI_COUNT_INSET))),
    };
    focus::ring(door::corner(deck, Radius::Control), t)
}

/// The line that stays in the chat where it went back: the deck of the turns set aside and its
/// controls, such as the one that swaps them in when they can come back.
pub fn chat_went_back(deck: El, controls: Vec<El>, t: &Tokens) -> El {
    let rule = || {
        rune::el()
            .h(1.0)
            .grow(1.0)
            .min_w(Space::S16.pt())
            .fill(t.border)
    };
    door::gap(row().w_full().items_center(), Space::S8)
        .child(rule())
        .child(deck)
        .children(controls)
        .child(rule())
}

/// A row of the turns set aside, shown under their deck to read. The rail beside a turn breaks
/// where the row `ends_turn`.
pub fn chat_set_aside(inner: El, gap: RowGap, ends_turn: bool, t: &Tokens) -> El {
    let (within, after) = match ends_turn {
        true => (RowGap::None, gap),
        false => (gap, RowGap::None),
    };
    let railed = door::gap(
        row()
            .w_full()
            .max_w(CHAT_MEASURE)
            .self_center()
            .items_stretch(),
        Space::S12,
    )
    .child(rune::el().w(ASIDE_RAIL).fill(edge(t)))
    .child(
        col()
            .w_full()
            .min_w(0.0)
            .shrink()
            .opacity(ASIDE_STRENGTH)
            .child(spaced_row(inner, within)),
    );
    spaced_row(railed, after)
}
