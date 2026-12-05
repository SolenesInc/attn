use rune::{Color, El, Span, el, rich, row};

use super::{Radius, Space, Type, door};

/// A meter's length and height, kept from the garden's plot bar.
const METER: f32 = 160.0;
const METER_HIGH: f32 = 3.0;

/// A sparkline's bar width and height, sized to sit on one line of `Small` text.
const SPARK_BAR: f32 = 3.0;
const SPARK_HIGH: f32 = 12.0;
/// The share of the height an empty sample keeps, so a quiet history still reads as a line.
const SPARK_FLOOR: f32 = 0.08;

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
    let bar = row().w(METER).h(METER_HIGH).a11y_hidden().children(
        parts
            .into_iter()
            .filter(|(count, _)| *count > 0.0)
            .map(|(count, ink)| el().h_full().grow(count).fill(ink)),
    );
    door::gap(door::clip_corner(bar, Radius::Tag), Space::S2)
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

/// `span` as code inside a sentence, in `InlineCode`, on `ground` when there is one.
pub fn code_span(span: Span, ground: Option<Color>) -> Span {
    let code = door::inline_code(span);
    match ground {
        Some(ground) => grounded(code, ground),
        None => code,
    }
}
