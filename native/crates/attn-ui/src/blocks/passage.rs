use std::ops::Range;

use rune::{Color, El, Span, TextHighlight, col, el, rich, row};

use crate::Tokens;
use crate::system::{Radius, Space, Type, door, strong_span, task_ring, width_of, words};

/// How a part of a line stands apart from the words around it, as in the message it is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassageLook {
    Strong,
    Emphasis,
    Struck,
    Code,
    Link,
    /// Where a link goes, shown after its words.
    Address,
}

/// A line of a message as it reads, without the signs of its Markdown.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PassageLine {
    pub text: String,
    pub looks: Vec<(Range<usize>, PassageLook)>,
    /// The words a search found.
    pub marks: Vec<Range<usize>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassageMarker {
    Bullet,
    Number(u64),
    Task { done: bool },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassageColumn {
    pub head: PassageLine,
    pub cell: PassageLine,
}

/// The part of a message that a search found, as the kind of thing it is in the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Passage {
    Prose(PassageLine),
    /// A heading and the start of what stands under it.
    Heading(PassageLine, Option<PassageLine>),
    Item(PassageMarker, PassageLine),
    /// A line of code and the one after it.
    Code(Vec<PassageLine>),
    /// One row of a table under its header.
    Table {
        columns: Vec<PassageColumn>,
        /// The column with the words that were found.
        found: usize,
    },
}

/// How much room a [`Passage`] has for what stands around the words that were found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PassageRoom {
    Wide,
    /// A table keeps its first column and the one with the words.
    Narrow,
}

/// The lines that prose and a list item take at most.
const LINES: usize = 2;

/// The widest a table's column gets beside the one with the words, as in the prototype.
const COLUMN: f32 = 130.0;

/// The least that the column with the words keeps beside all the others: 12 characters before
/// the match, and the match.
const FOUND_COLUMN: f32 = 150.0;

/// How strongly the ground of code stands out from the row under it: as far as a selected row
/// stands out from its panel.
const GROUND: f32 = 0.07;

/// How strongly the wash over found words shows, on dark and on light, as in the prototype.
const WASH: (f32, f32) = (0.30, 0.55);

fn wash(t: &Tokens) -> Color {
    t.find.alpha(if t.dark { WASH.0 } else { WASH.1 })
}

/// `said` as `kind` in `ink`, with a wash over each of `marks`, the words a search found.
pub fn found_in(
    said: &str,
    marks: impl IntoIterator<Item = Range<usize>>,
    kind: Type,
    ink: Color,
    t: &Tokens,
) -> El {
    washed(rich(said.to_owned(), Vec::new()), marks, kind, ink, t).label(said.to_owned())
}

fn washed(
    e: El,
    marks: impl IntoIterator<Item = Range<usize>>,
    kind: Type,
    ink: Color,
    t: &Tokens,
) -> El {
    let wash = wash(t);
    let marks = marks.into_iter().map(|at| TextHighlight::new(at, wash));
    door::font(e, kind).color(ink).text_highlights(marks)
}

fn line(said: &PassageLine, kind: Type, ink: Color, t: &Tokens) -> El {
    let spans = said.looks.iter().map(|(at, look)| {
        let span = Span::new(at.start, at.end);
        match look {
            PassageLook::Strong => strong_span(span, Some(t)),
            PassageLook::Emphasis => span.italic(),
            PassageLook::Struck => span.color(t.text_tertiary),
            PassageLook::Code => door::mono_span(span),
            PassageLook::Link => span.underline(t.text_dimmed),
            PassageLook::Address => door::mono_span(span).color(t.text_tertiary),
        }
    });
    let text = rich(said.text.clone(), spans.collect()).label(said.text.clone());
    washed(text, said.marks.iter().cloned(), kind, ink, t)
}

fn cut_line(said: &PassageLine, kind: Type, ink: Color, t: &Tokens) -> El {
    line(said, kind, ink, t)
        .single_line()
        .truncate()
        .min_w(0.0)
        .h(door::line_height(kind))
}

fn cut_lines(said: &PassageLine, t: &Tokens) -> El {
    line(said, Type::Small, t.text_secondary, t)
        .wrap_anywhere()
        .max_lines(LINES)
        .min_w(0.0)
}

fn marker(marker: PassageMarker, t: &Tokens) -> El {
    let sign = match marker {
        PassageMarker::Bullet => "•".to_owned(),
        PassageMarker::Number(number) => format!("{number}."),
        PassageMarker::Task { done } => {
            return row()
                .h(door::line_height(Type::Small))
                .items_center()
                .child(task_ring(done, t));
        }
    };
    words(sign, Type::Small, t.text_tertiary).single_line()
}

fn code(lines: &[PassageLine], t: &Tokens) -> El {
    let ground = t.text_primary.alpha(GROUND);
    let lines = lines
        .iter()
        .map(|said| cut_line(said, Type::Mono, t.text_secondary, t).max_w_full());
    let code = door::inset(col().min_w(0.0).max_w_full(), Space::S6, Space::S2);
    row()
        .w_full()
        .min_w(0.0)
        .child(door::corner(code, Radius::Tag).fill(ground).children(lines))
}

fn table(columns: &[PassageColumn], found: usize, room: PassageRoom, t: &Tokens) -> El {
    let beside = if found == 0 { 1 } else { 0 };
    let shown = columns.iter().enumerate().filter(|(at, _)| match room {
        PassageRoom::Wide => true,
        PassageRoom::Narrow => *at == found || *at == beside,
    });
    let columns = shown.map(|(at, column)| {
        let rule = el().w_full().h(1.0).fill(t.border);
        let cells = col()
            .min_w(0.0)
            .shrink()
            .child(door::inset_end(
                row()
                    .min_w(0.0)
                    .child(cut_line(&column.head, Type::Small, t.text_dimmed, t)),
                Space::S16.pt(),
            ))
            .child(rule)
            .child(door::above(
                door::inset_end(
                    row().min_w(0.0).child(cut_line(
                        &column.cell,
                        Type::Small,
                        t.text_secondary,
                        t,
                    )),
                    Space::S16.pt(),
                ),
                Space::S2,
            ));
        match at == found {
            true => cells.grow(1.0).min_w(FOUND_COLUMN),
            false => cells.max_w(COLUMN),
        }
    });
    row().w_full().min_w(0.0).children(columns)
}

impl Passage {
    /// How tall the tallest passage stands, whatever it is, so a list can keep room for it.
    pub fn tallest() -> f32 {
        let small = door::line_height(Type::Small);
        let code = 2.0 * (Space::S2.pt() + door::line_height(Type::Mono));
        let table = 2.0 * small + 1.0 + Space::S2.pt();
        code.max(table)
    }

    fn face(&self, room: PassageRoom, t: &Tokens) -> El {
        match self {
            Passage::Prose(said) => cut_lines(said, t),
            Passage::Heading(said, after) => col()
                .w_full()
                .min_w(0.0)
                .child(cut_line(said, Type::Control, t.text_primary, t))
                .children(
                    after
                        .as_ref()
                        .map(|after| cut_line(after, Type::Small, t.text_secondary, t)),
                ),
            Passage::Item(sign, said) => door::gap(row().w_full().min_w(0.0), Space::S6)
                .items_start()
                .child(marker(*sign, t))
                .child(cut_lines(said, t).grow(1.0)),
            Passage::Code(lines) => code(lines, t),
            Passage::Table { columns, found } => table(columns, *found, room, t),
        }
    }

    /// The passage keyed `key`, beside who said it: one of `speakers`, whose widest sets the
    /// width of their column.
    pub fn build(
        &self,
        key: impl Into<String>,
        who: &str,
        speakers: &[&'static str],
        room: PassageRoom,
        t: &Tokens,
    ) -> El {
        let key = key.into();
        let widest = speakers.iter().map(|who| width_of(*who, Type::Small));
        let who = words(who.to_owned(), Type::Small, t.text_dimmed)
            .key(format!("{key}.who"))
            .single_line();
        let who = row().w(widest.fold(0.0, f32::max).ceil()).child(who);
        let who = match self {
            Passage::Code(_) => door::rows(who, Space::S2, Space::S0),
            _ => who,
        };
        door::gap(row().w_full().min_w(0.0).items_start(), Space::S8)
            .child(who)
            .child(
                col()
                    .key(key)
                    .grow(1.0)
                    .min_w(0.0)
                    .child(self.face(room, t)),
            )
    }
}
