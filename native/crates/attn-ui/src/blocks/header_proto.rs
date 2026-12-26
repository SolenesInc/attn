//! Prototypes for s-p5q96x. Never landed.
use std::sync::OnceLock;

use rune::{Color, El, col, row};

use crate::Tokens;
use crate::system::{IconSize, Radius, Type, door, glyph, width_of, words};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proto {
    Now,
    Line,
    Bare,
}

pub fn proto() -> Option<Proto> {
    static CHOSEN: OnceLock<Option<Proto>> = OnceLock::new();
    *CHOSEN.get_or_init(|| match std::env::var("ATTN_HEADER").ok()?.as_str() {
        "now" => Some(Proto::Now),
        "line" => Some(Proto::Line),
        "bare" => Some(Proto::Bare),
        _ => None,
    })
}

pub fn proto_height() -> Option<f32> {
    proto().map(|p| match p {
        Proto::Now => 43.0,
        Proto::Line => 29.0,
        Proto::Bare => 23.0,
    })
}

/// What the agent does now, or what it needs from the person.
#[derive(Clone)]
pub struct Says {
    pub text: String,
    pub strong: Option<String>,
    pub ink: Color,
    pub wash: Option<Color>,
    pub mark: Option<&'static rune::Icon>,
    pub keys: Option<String>,
}

pub struct ProtoHeader {
    pub key: String,
    pub width: f32,
    pub leading: f32,
    pub mark: El,
    pub name: String,
    pub name_ink: Color,
    pub says: Option<Says>,
    pub pins: Vec<El>,
    pub marks: Vec<El>,
    pub ground: Color,
    pub track: Option<El>,
    pub opacity: f32,
}

const INSET: f32 = 10.0;
const START: f32 = INSET + 6.0 + 8.0;

fn said(says: Says, t: &Tokens) -> El {
    let ink = says.ink;
    let line = door::gap_at(row().h(18.0).items_center().min_w(0.0).shrink(), 5.0)
        .children(says.mark.map(|m| glyph(m, IconSize::Small, ink)))
        .children(says.strong.map(|s| {
            words(s, Type::Control, ink)
                .single_line()
                .truncate()
                .shrink()
                .min_w(0.0)
        }))
        .child(
            words(says.text, Type::Small, ink)
                .single_line()
                .truncate()
                .shrink_by(crate::system::FIRST_TO_SHRINK)
                .min_w(0.0),
        )
        .children(
            says.keys
                .map(|k| words(k, Type::Small, t.text_tertiary).single_line()),
        );
    match says.wash {
        Some(wash) => door::corner(door::sides_at(line, 6.0, 7.0), Radius::Tag)
            .fill(wash)
            .ml(-6.0),
        None => line,
    }
}

pub fn proto_header(p: ProtoHeader, t: &Tokens) -> El {
    let kind = proto().unwrap_or(Proto::Now);
    let height = proto_height().unwrap_or(43.0);
    let name = words(p.name.clone(), Type::Name, p.name_ink)
        .single_line()
        .truncate()
        .shrink()
        .min_w(match kind {
            Proto::Line => width_of(p.name.clone(), Type::Name).min(p.width * 0.42),
            _ => 0.0,
        });
    let pins = (!p.pins.is_empty()).then(|| {
        door::gap_at(row().items_center(), 14.0)
            .key(format!("{}.pins", p.key))
            .opacity(p.opacity)
            .children(p.pins)
    });
    let marks =
        (!p.marks.is_empty()).then(|| door::gap_at(row().items_center(), 6.0).children(p.marks));
    let more = door::sides_at(row().items_center().center(), 10.0, 10.0)
        .key(format!("{}.more", p.key))
        .pin(None, Some(0.0), Some(0.0), None)
        .h(if kind == Proto::Now {
            25.0
        } else {
            height - 1.0
        })
        .fill(p.ground)
        .group_opacity(0.0, 1.0)
        .role("button")
        .label("What this agent is, and what you can do with it")
        .gap(3.0)
        .children((0..3).map(|_| rune::el().size(3.0, 3.0).radius(1.5).fill(t.text_primary)));
    let first = door::gap_at(
        door::sides_at(row().w_full().items_center(), INSET, INSET),
        8.0,
    );
    let header = col()
        .key(format!("{}.header", p.key))
        .keeps_press_from_within()
        .w_full()
        .h(height)
        .hover_group();
    let header = match kind {
        Proto::Now => {
            let first = first
                .h(25.0)
                .child(p.mark)
                .child(name)
                .child(rune::el().grow(1.0))
                .children(pins)
                .children(marks);
            let second = p.says.map(|s| {
                let calm = s.wash.is_none();
                let line = door::sides_at(row().w_full().h(18.0).items_center(), START, INSET)
                    .key(format!("{}.now", p.key))
                    .absolute(0.0, 22.0)
                    .child(said(s, t));
                if calm { line.opacity(p.opacity) } else { line }
            });
            header.child(first).children(second)
        }
        Proto::Line => {
            let now = p.says.map(|s| {
                let calm = s.wash.is_none();
                let said = said(s, t);
                let said = if calm { said.opacity(p.opacity) } else { said };
                row()
                    .grow(1.0)
                    .flex_basis(0.0)
                    .min_w(0.0)
                    .items_center()
                    .pl(if calm { 0.0 } else { 6.0 })
                    .child(said)
            });
            let spare = now.is_none().then(|| rune::el().grow(1.0));
            header.child(
                first
                    .h(height - 1.0)
                    .child(p.mark)
                    .child(name)
                    .children(now)
                    .children(spare)
                    .children(pins)
                    .children(marks),
            )
        }
        Proto::Bare => header.child(
            first
                .h(height - 1.0)
                .child(p.mark)
                .child(name)
                .child(rune::el().grow(1.0))
                .children(marks),
        ),
    };
    let track = p.track.map(|track| {
        col()
            .absolute(0.0, height - 2.0)
            .w_full()
            .h(2.0)
            .child(track)
    });
    door::inset_start(header.child(more).children(track), p.leading)
}
