use rune::{Color, El, Spring, col, row};

use super::chat::{CHAT_MEASURE, RowGap, chat_measure, chat_notice, spaced_row};
use crate::Tokens;
use crate::colors::mix_srgb;
use crate::system::{Radius, Space, Type, door, shimmer_words, words};

const CARD: (f32, f32) = (30.0, 19.0);
const CARD_STEP: f32 = 4.0;
/// The bar of the mock on s-t0xqm1, five squares of 8 points, 2 apart.
const LINE_SQUARES: i64 = 5;
const LINE_SQUARE: f32 = 8.0;
const LINE_SQUARE_CORNER: f32 = 2.0;
const HEAD: f32 = 52.0;
const SUMMARY_FOLD: f32 = 3.0 * door::document::NOTE_LINE;
const ASIDE_RAIL: f32 = 2.0;
const ASIDE_STRENGTH: f32 = 0.55;

/// The width that a card takes from the turns it shows: its insets, and the rail with its gap.
pub const ASIDE_INSET: f32 = 46.0;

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

fn edge(t: &Tokens) -> Color {
    mix_srgb(t.bg_tile, t.focus, 0.5)
}

/// The turns that leave the chat or left it as a small deck, the first in front. Each card shares
/// its flight with the turn's message, and flies in its own place in the paint order.
pub fn chat_deck(key: &str, flights: Vec<String>, t: &Tokens) -> El {
    let behind = |cards: usize| cards.saturating_sub(1) as f32 * CARD_STEP;
    let (width, height) = CARD;
    let deck = rune::el().size(
        width + behind(DECK_CARDS),
        height + behind(flights.len().min(DECK_CARDS)),
    );
    deck.children(
        (flights.into_iter().take(DECK_CARDS).enumerate().rev()).map(|(depth, flight)| {
            let step = depth as f32 * CARD_STEP;
            let face = rune::el()
                .key(format!("{key}.{flight}"))
                .absolute(step, step)
                .size(width, height)
                .fill(t.bg_elevated)
                .border(1.0, edge(t));
            folds(door::corner(face, Radius::Tag), flight).matched_in_place()
        }),
    )
}

/// The mark of the control for the files, and how the lines that changed since the message divide
/// into written and taken out: gray once they leave too, and absent when no line changed.
pub fn chat_files_mark(mark: El, lines: (i64, i64), leaves: bool, t: &Tokens) -> El {
    let (written, taken_out) = lines;
    let all = written + taken_out;
    let red = match (written, taken_out) {
        (_, 0) => 0,
        (0, _) => LINE_SQUARES,
        _ => (LINE_SQUARES * taken_out / all).clamp(1, LINE_SQUARES - 1),
    };
    let square = |i: i64| {
        let color = match leaves {
            true => t.text_tertiary,
            false if i < LINE_SQUARES - red => t.success,
            false => t.error,
        };
        let square = rune::el().size(LINE_SQUARE, LINE_SQUARE).fill(color);
        door::round_corners(square, [LINE_SQUARE_CORNER; 4])
    };
    let squares =
        (all > 0).then(|| door::gap(row(), Space::S2).children((0..LINE_SQUARES).map(square)));
    door::gap(row().items_center(), Space::S8)
        .child(mark)
        .children(squares)
}

/// The head of a go-back in its card: the deck, how many messages it holds as `count`, which is
/// never cut, the first words of them, and the controls.
pub fn chat_deck_head(
    deck: El,
    count: String,
    said: Option<String>,
    controls: Vec<El>,
    t: &Tokens,
) -> El {
    let said = said.map(|said| {
        words(format!("· {said}"), Type::Body, t.text_secondary)
            .single_line()
            .truncate()
            .shrink()
            .min_w(0.0)
    });
    let told = door::gap(row().grow(1.0).min_w(0.0).items_center(), Space::S4)
        .child(words(count, Type::Body, t.text_primary).single_line())
        .children(said);
    let head = row().w_full().min_h(HEAD).items_center();
    door::gap(door::inset(head, Space::S16, Space::S8), Space::S12)
        .child(deck)
        .child(told)
        .child(door::gap(row().items_center(), Space::S4).children(controls))
}

/// The controls of a go-back on a line of their own, under its words, where the chat is too narrow
/// to hold them beside.
pub fn chat_deck_controls(controls: Vec<El>) -> El {
    let deck = CARD.0 + (DECK_CARDS - 1) as f32 * CARD_STEP;
    let line = door::sides(row().w_full().items_center(), Space::S16, Space::S16);
    door::below(door::gap(line, Space::S12), Space::S12)
        .child(rune::el().w(deck))
        .child(door::gap(row().items_center(), Space::S8).children(controls))
}

/// Which ends of a card a row of the chat draws: neighbouring rows draw one card together.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CardPart {
    pub starts: bool,
    pub ends: bool,
}

/// A row of the chat as its `part` of a card as wide as the chat, `ruled` off from the row above.
pub fn chat_card_part(
    inner: El,
    part: CardPart,
    (ruled, selected): (bool, bool),
    t: &Tokens,
) -> El {
    let radius = |round| if round { Radius::Panel.pt() } else { 0.0 };
    let line = |drawn| if drawn { 1.0 } else { 0.0 };
    let (top, bottom) = (radius(part.starts), radius(part.ends));
    let card = col()
        .w_full()
        .fill(if selected { t.bg_selected } else { t.bg_panel })
        .border_sides(
            [line(part.starts || ruled), 1.0, line(part.ends), 1.0],
            t.border,
        )
        .child(inner);
    chat_measure(door::round_corners(card, [top, top, bottom, bottom]))
}

/// The card of the turns that leave with the next message: its head and what is under it.
pub fn chat_leaving_card(key: &str, parts: Vec<El>, t: &Tokens) -> El {
    let card = col()
        .key(key.to_owned())
        .w_full()
        .fill(t.bg_panel)
        .border(1.0, edge(t))
        .children(parts);
    door::corner(card, Radius::Panel)
}

/// What a summary's card says of it: words that rest, or words with light running through them
/// while the summary is written.
pub enum SummaryTitle {
    Rests(String),
    Runs(String),
}

/// A summary in the card of its go-back, ruled off from the head above it: its title beside
/// `control`, over its words.
pub fn chat_turn_summary(
    key: &str,
    title: SummaryTitle,
    control: Option<El>,
    said: Vec<El>,
    t: &Tokens,
) -> El {
    let title = match title {
        SummaryTitle::Rests(title) => words(title, Type::Small, t.text_tertiary)
            .single_line()
            .truncate()
            .min_w(0.0),
        SummaryTitle::Runs(title) => shimmer_words(
            format!("{key}.title"),
            title,
            Type::Small,
            t.text_tertiary,
            t.bg_panel,
        ),
    };
    let head = door::gap(row().w_full().items_center(), Space::S8)
        .child(title.grow(1.0))
        .children(control);
    door::gap(door::inset(col(), Space::S16, Space::S12), Space::S6)
        .key(key.to_owned())
        .w_full()
        .border_sides([1.0, 0.0, 0.0, 0.0], t.border)
        .child(head)
        .children(said)
}

/// The words of a summary that was sent, cut after three lines while it is `folded`. They fade
/// there when there are `more`.
pub fn chat_summary_words(said: El, folded: bool, more: bool) -> El {
    let shown = col().w_full().items_start().child(said);
    if !folded {
        return shown;
    }
    let fade = if more { 24.0 } else { 0.0 };
    shown
        .max_h(SUMMARY_FOLD)
        .clip_fade_linear(0.0, 0.0, 0.0, fade)
}

/// The control under the words of a summary, in line with them.
pub fn chat_summary_more(button: El) -> El {
    row().w_full().child(door::hang_left(button, Space::S8))
}

/// Whether the words of a summary, `height` high, go on after the lines that show while folded.
pub fn chat_summary_goes_on(height: f32) -> bool {
    height > SUMMARY_FOLD + 1.0
}

/// A line in the card of a go-back about what failed.
pub fn chat_card_notice(why: impl Into<String>, t: &Tokens) -> El {
    door::inset(col().w_full(), Space::S16, Space::S8).child(chat_notice(why, t.warning))
}

/// The words of a summary, which the person edits in its card.
pub fn chat_summary_field(edit: &rune::TextEdit, t: &Tokens) -> El {
    door::document::note_input(edit, t)
        .w_full()
        .color(t.text_primary)
        .caret(t.text_primary, crate::kit(t).selection())
}

/// A row of the turns set aside, shown in the card under their deck to read. The rail beside a turn breaks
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
    door::inset(spaced_row(railed, after), Space::S16, Space::S0)
}
