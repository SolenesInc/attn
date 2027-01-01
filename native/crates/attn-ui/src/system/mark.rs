use std::ops::Range;

use rune::text::{RichLayoutOptions, layout_styled_no_wrap};
use rune::{Color, El, Span, TextStyle, col, el, rich, row};

use super::{Radius, Space, Type, door};
use crate::Tokens;

/// A meter's length and height, kept from the garden's plot bar.
const METER: f32 = 160.0;
const METER_HIGH: f32 = 3.0;
/// A meter tick's width and height, standing past the bar on both sides as pictures 6–8 on
/// s-0yca5z draw it.
const METER_TICK_WIDE: f32 = 1.0;
const METER_TICK_HIGH: f32 = 9.0;

/// A sparkline's bar width and height, sized to sit on one line of `Small` text.
const SPARK_BAR: f32 = 3.0;
const SPARK_HIGH: f32 = 12.0;
/// The share of the height an empty sample keeps, so a quiet history still reads as a line.
const SPARK_FLOOR: f32 = 0.08;

/// A stacked bar's thickness, as three bars stand in a 16 point icon two points apart. More bars
/// thin to share the icon.
const STACKED_BAR: f32 = 4.0;
const STACKED_GAP: Space = Space::S2;
/// How far a stacked bar stops short of the icon's sides.
const STACKED_INSET: f32 = 1.0;
/// How strongly a bar at rest shows its ink, so the bars in their own ink stand out: the dim bar
/// of the Machines prototype on s-btczyh.
const STACKED_REST: f32 = 0.55;

/// A `side` square icon of horizontal bars, one for each of `bars`, stacked in its middle: a bar
/// in its own ink, or `None` for a bar at rest, `rest` dimmed. Every bar is as thick, so one bar
/// is a dash and the stack never stretches to fill the icon.
pub fn bar_stack(bars: &[Option<Color>], side: f32, rest: Color) -> El {
    let count = bars.len().max(1) as f32;
    let gap = STACKED_GAP.pt();
    let thickness = STACKED_BAR.min((side - gap * (count - 1.0)) / count);
    door::gap(col(), STACKED_GAP)
        .size(side, side)
        .justify_center()
        .items_center()
        .a11y_hidden()
        .children(bars.iter().map(|bar| {
            let face = el().w(side - 2.0 * STACKED_INSET).h(thickness);
            match bar {
                Some(ink) => face.fill(*ink),
                None => face.fill(rest).opacity(STACKED_REST),
            }
        }))
}

/// Recent samples, oldest first, as bars in `ink`, each as tall as its share of `top`. A
/// missing sample leaves its bar's room empty.
pub fn sparkline(samples: impl IntoIterator<Item = Option<f32>>, top: f32, ink: Color) -> El {
    let bars = row()
        .h(SPARK_HIGH)
        .items_end()
        .a11y_hidden()
        .children(samples.into_iter().map(|sample| {
            let bar = el().w(SPARK_BAR);
            match sample {
                Some(sample) => {
                    let share = if top > 0.0 { sample / top } else { 0.0 };
                    bar.h(share.clamp(SPARK_FLOOR, 1.0) * SPARK_HIGH).fill(ink)
                }
                None => bar.h(SPARK_HIGH),
            }
        }));
    door::gap(bars, Space::S2)
}

/// A line that holds a state's small filled [`super::dot`] in `ink`, centred on one line of `kind` text, so the dot sits on the first
/// line of the words beside it.
pub fn dot_on_line(ink: Color, kind: Type) -> El {
    row()
        .h(door::line_height(kind))
        .items_center()
        .child(super::dot(
            ink,
            super::DotShape::Filled,
            super::DotSize::Small,
        ))
}

/// How a whole splits into parts, each part `count` long in its `ink`, side by side on one bar.
pub fn meter(parts: impl IntoIterator<Item = (f32, Color)>) -> El {
    meter_of(METER, parts)
}

/// A [`meter`] `length` long, as a row's column holds one beside its value.
pub fn meter_of(length: f32, parts: impl IntoIterator<Item = (f32, Color)>) -> El {
    let bar = row().w(length).h(METER_HIGH).a11y_hidden().children(
        parts
            .into_iter()
            .filter(|(count, _)| *count > 0.0)
            .map(|(count, ink)| el().h_full().grow(count).fill(ink)),
    );
    door::gap(door::clip_corner(bar, Radius::Tag), Space::S2)
}

/// A [`meter_of`] with a tick in `ink` at `at`, a share of its length from 0 to 1, as a
/// limit on the whole is marked.
pub fn meter_ticked(
    length: f32,
    parts: impl IntoIterator<Item = (f32, Color)>,
    (at, ink): (f32, Color),
) -> El {
    let at = at.clamp(0.0, 1.0);
    let tick = el().w(METER_TICK_WIDE).h(METER_TICK_HIGH).fill(ink);
    let bar = row()
        .w(length)
        .h(METER_TICK_HIGH)
        .items_center()
        .a11y_hidden()
        .child(meter_of(length, parts).shrink().min_w(0.0))
        .child(
            row()
                .absolute(0.0, 0.0)
                .w_full()
                .child(el().grow(at))
                .child(tick)
                .child(el().grow(1.0 - at)),
        );
    door::clip(bar)
}

/// `said` as `kind` in `ink`, with each byte range of `marks` drawn in `mark` at `Name` weight,
/// as a search shows what it matched.
pub fn marked(said: &str, marks: &[(usize, usize)], kind: Type, ink: Color, mark: Color) -> El {
    let spans = marks
        .iter()
        .map(|&(from, to)| Span::new(from, to).color(mark).bold())
        .collect();
    door::font(rich(said.to_owned(), spans).label(said.to_owned()), kind).color(ink)
}

/// `pieces` as one line of `kind` with a space between them, each in its own ink, cut at the end where the line has less
/// room.
pub fn inked_line(pieces: Vec<(String, Color)>, kind: Type) -> El {
    let mut said = String::new();
    let mut spans = Vec::with_capacity(pieces.len());
    for (piece, ink) in pieces {
        if !said.is_empty() {
            said.push(' ');
        }
        let from = said.len();
        said.push_str(&piece);
        spans.push(Span::new(from, said.len()).color(ink));
    }
    door::font(rich(said.clone(), spans).label(said), kind)
        .single_line()
        .truncate()
        .shrink()
        .min_w(0.0)
}

/// `said` as `kind` in `ink`, with the byte range `command` set as a command: `Mono` on a quiet
/// ground.
pub fn with_command(
    said: &str,
    command: Option<(usize, usize)>,
    kind: Type,
    ink: Color,
    ground: Color,
) -> El {
    let spans = command
        .map(|(from, to)| grounded(door::mono_span(Span::new(from, to)), ground))
        .into_iter()
        .collect();
    door::font(rich(said.to_owned(), spans).label(said.to_owned()), kind).color(ink)
}

/// `span` on a quiet `ground` that reaches a little past its letters, as a command or a changed
/// word is set apart from the words around it.
pub fn grounded(span: Span, ground: Color) -> Span {
    door::grounded(span, ground)
}

/// `span` as code inside a sentence, in `InlineCode`, and quieter than the sentence when it is
/// drawn in `t`'s colours, as [`document_style`](super::document_style) sets it.
pub fn code_span(span: Span, t: Option<&Tokens>) -> Span {
    let code = door::inline_code(span);
    match t {
        Some(t) => code.color(door::document::inline_code_ink(t)),
        None => code,
    }
}

/// The layout of `said` as [`whole_code`] draws it at `width`, for the caret and presses on it.
pub fn whole_code_layout(
    said: &str,
    spans: &[Span],
    code: impl IntoIterator<Item = Range<usize>>,
    style: TextStyle,
    width: f32,
) -> rune::text::MeasuredLayout {
    let hyphens = code_hyphens(said, code);
    let anywhere = RichLayoutOptions::default().wrap_anywhere();
    layout_styled_no_wrap(said, spans, &[], &hyphens, style, Some(width), anywhere)
}

/// `el`, which draws `said`, with the hyphenated names in its `code` ranges whole at a line's end,
/// as the reader keeps them, and a word longer than the line broken to go on below.
pub fn whole_code(el: El, said: &str, code: impl IntoIterator<Item = Range<usize>>) -> El {
    let hyphens = code_hyphens(said, code);
    el.wrap_anywhere().no_wrap_ranges(hyphens)
}

fn code_hyphens(text: &str, code: impl IntoIterator<Item = Range<usize>>) -> Vec<Range<usize>> {
    let code = code
        .into_iter()
        .filter_map(|r| Some((r.start, text.get(r)?)));
    code.flat_map(|(start, code)| {
        code.match_indices(['-', '\u{2010}'])
            .filter_map(move |(at, hyphen)| {
                let after = at + hyphen.len();
                let next = code[after..].chars().next()?;
                let named = next.is_alphanumeric() || next == '_';
                named.then(|| start + at..start + after + next.len_utf8())
            })
    })
    .collect()
}

/// `span` as bold inside a sentence, in full ink when it is drawn in `t`'s colours, as
/// [`document_style`](super::document_style) sets it.
pub fn strong_span(span: Span, t: Option<&Tokens>) -> Span {
    let strong = span.bold();
    match t {
        Some(t) => strong.color(t.text_primary),
        None => strong,
    }
}

pub fn written_footnote_span(span: Span, color: Option<Color>) -> Span {
    let sized = door::written_footnote(span);
    match color {
        Some(color) => sized.color(color),
        None => sized,
    }
}
