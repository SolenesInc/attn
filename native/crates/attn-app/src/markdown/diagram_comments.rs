use std::collections::HashMap;
use std::ops::Range;

use attn_ui::system::block_focus_ring;
use attn_ui::{GlyphButton, Tokens};
use rune::{Color, El, Tx, col, el};
use rune_kit::markdown::{Block, parse_with_transform};

use super::annotating::{self, Reading};
use super::drafts::Draft;
use crate::State;

const LABEL: &str = "Comment on diagram";
const BUTTON_SIDE: f32 = 28.0;

pub(crate) fn button(
    key: String,
    on_press: impl Fn(&mut State, &mut Tx) + 'static,
    t: &Tokens,
) -> El {
    in_corner(
        GlyphButton::new(&attn_ui::icon::ANNOTATION_COMMENT, LABEL)
            .help(LABEL)
            .on_press(on_press)
            .build(attn_ui::kit(t))
            .key(key),
    )
    .group_opacity(0.0, 1.0)
}

fn in_corner(at: El) -> El {
    let inset = Some(super::COPY_INSET);
    at.pin(None, None, inset, inset)
}

pub(crate) fn framed(drawing: El, rings: impl IntoIterator<Item = El>, button: Option<El>) -> El {
    col()
        .w_full()
        .hover_group()
        .child(drawing)
        .children(rings)
        .children(button)
}

pub(crate) fn selection_ring(t: &Tokens) -> El {
    block_focus_ring(selected_ink(t))
}

fn selected_ink(t: &Tokens) -> Color {
    t.accent.alpha(0.55)
}

/// Where each diagram of `source` is written, by the place [`rune_kit::DiagramFrame`] counts it at.
pub(crate) fn by_fence(source: &str) -> HashMap<usize, Range<usize>> {
    fn walk(blocks: &[Block], fence: &mut usize, drawn: &mut Vec<(usize, String)>) {
        for block in blocks {
            match block {
                Block::Mermaid(lines) => {
                    drawn.push((*fence, lines.clone()));
                    *fence += 1;
                }
                Block::Code(_) => *fence += 1,
                Block::Quote(inner) => walk(inner, fence, drawn),
                Block::List { items, .. } => {
                    for item in items {
                        walk(item, fence, drawn);
                    }
                }
                _ => {}
            }
        }
    }
    let transform = attn_ui::markdown::typeset(source);
    let mut drawn = Vec::new();
    walk(
        &parse_with_transform(source, attn_ui::markdown::DIALECT, &transform),
        &mut 0,
        &mut drawn,
    );
    written_in(source, drawn)
}

/// Where `source` writes each of `drawn`, which come in the order the document shows them. A
/// diagram that `source` writes a different number of times than `drawn` holds has no known place.
pub(crate) fn written_in<K: std::hash::Hash + Eq>(
    source: &str,
    drawn: Vec<(K, String)>,
) -> HashMap<K, Range<usize>> {
    if drawn.is_empty() {
        return HashMap::new();
    }
    let mut written: HashMap<String, Vec<Range<usize>>> = HashMap::new();
    for (at, lines) in attn_ui::markdown::diagrams(source) {
        written
            .entry(lines.trim_end().to_owned())
            .or_default()
            .push(at);
    }
    let mut shown: HashMap<String, Vec<K>> = HashMap::new();
    for (key, lines) in drawn {
        shown
            .entry(lines.trim_end().to_owned())
            .or_default()
            .push(key);
    }
    (shown.into_iter())
        .filter_map(|(lines, keys)| {
            let places = written.remove(&lines)?;
            (places.len() == keys.len()).then(|| keys.into_iter().zip(places))
        })
        .flatten()
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Takes {
    /// A press on the drawing selects it, for the shortcut.
    PressAndButton,
    Button,
    Nothing,
}

#[derive(Clone, Hash)]
struct Marked {
    key: String,
    id: String,
    source: Vec<Range<usize>>,
    wash: Color,
    in_source: bool,
}

/// The comments of the document a tile shows, for the diagrams it draws.
#[derive(Clone, Hash)]
pub(crate) struct DiagramComments {
    tile: String,
    marks: Vec<Marked>,
    commenting: Vec<Range<usize>>,
}

impl DiagramComments {
    pub(crate) fn of(
        draft: Option<&Draft>,
        reading: Option<&Reading>,
        tile: &str,
        t: &Tokens,
    ) -> DiagramComments {
        let glows = reading
            .and_then(|r| r.focus.as_ref())
            .map(|(id, _)| id.as_str());
        let marks = draft.into_iter().flat_map(|draft| {
            draft.painted.iter().map(|painted| {
                let mark = draft.marks.iter().find(|m| m.id == painted.id);
                let anchor = mark.and_then(|m| m.anchor.as_ref());
                Marked {
                    key: annotating::mark_key(tile, &painted.id),
                    id: painted.id.clone(),
                    source: painted.source.clone(),
                    wash: annotating::mark_wash(
                        glows == Some(painted.id.as_str()),
                        painted.deletion,
                        t,
                    ),
                    in_source: anchor.is_some_and(|a| a.block_id == super::anchoring::SOURCE),
                }
            })
        });
        DiagramComments {
            tile: tile.to_owned(),
            marks: marks.collect(),
            commenting: reading.map(Reading::commenting).unwrap_or_default(),
        }
    }

    pub(crate) fn tile(&self) -> &str {
        &self.tile
    }

    pub(crate) fn on(&self, drawing: El, source: &Range<usize>, takes: Takes, t: &Tokens) -> El {
        let marked: Vec<&Marked> = (self.marks.iter())
            .filter(|mark| meets(&mark.source, source))
            .collect();
        let button_key = button_key(&self.tile, source);
        let mut rings: Vec<El> = marked.iter().map(|mark| mark.ring()).collect();
        if meets(&self.commenting, source) {
            rings.push(annotating::drawn_mark(annotating::mark_wash(
                false, false, t,
            )));
            rings.push(in_corner(
                el().size(BUTTON_SIDE, BUTTON_SIDE)
                    .inert()
                    .key(annotating::pending_key(&self.tile)),
            ));
        }
        if takes == Takes::Nothing {
            return framed(drawing, rings, None);
        }
        rings.push(
            block_focus_ring(Color::TRANSPARENT)
                .focus_ring_for(button_key.clone(), 1.5, -1.5, selected_ink(t))
                .focus_ring_always(),
        );
        let (tile, at) = (self.tile.clone(), source.clone());
        let comment = button(
            button_key.clone(),
            move |state: &mut State, tx: &mut Tx| {
                annotating::comment_on_source(state, &tile, at.clone(), tx);
            },
            t,
        );
        let framed = framed(drawing, rings, Some(comment));
        if takes == Takes::Button {
            return framed;
        }
        let (tile, first) = (
            self.tile.clone(),
            marked.first().map(|mark| mark.id.clone()),
        );
        framed
            .role("group")
            .label("Diagram")
            .on_press(move |state: &mut State, tx: &mut Tx| match &first {
                Some(mark) => super::sending::show_note(state, &tile, mark, tx),
                None => tx.focus(button_key.clone(), false),
            })
            .focusable(false)
    }

    /// Rings what `drawn` shows of `part` when a comment is on source that nothing drawn holds.
    /// The diagrams in it ring themselves.
    pub(crate) fn around(&self, drawn: El, part: &Range<usize>, source: &str) -> El {
        let mut marked = (self.marks.iter())
            .filter(|mark| mark.in_source && meets(&mark.source, part))
            .peekable();
        if marked.peek().is_none() {
            return drawn;
        }
        let diagrams: Vec<Range<usize>> = (by_fence(source).into_values())
            .map(|at| part.start + at.start..part.start + at.end)
            .collect();
        let rings = marked
            .filter(|mark| !diagrams.iter().any(|at| meets(&mark.source, at)))
            .map(Marked::ring);
        col().w_full().child(drawn).children(rings)
    }
}

impl Marked {
    fn ring(&self) -> El {
        annotating::drawn_mark(self.wash).key(self.key.clone())
    }
}

fn meets(ranges: &[Range<usize>], source: &Range<usize>) -> bool {
    (ranges.iter()).any(|r| r.start < source.end && source.start < r.end)
}

fn button_key(tile: &str, source: &Range<usize>) -> String {
    format!(
        "tile.{tile}.document.diagram.{}-{}.comment",
        source.start, source.end
    )
}

/// The tile whose diagram holds the keyboard, and where the diagram is written.
pub(crate) fn selected(focused: Option<&str>) -> Option<(&str, Range<usize>)> {
    let rest = focused?.strip_prefix("tile.")?.strip_suffix(".comment")?;
    let (tile, at) = rest.rsplit_once(".document.diagram.")?;
    let (start, end) = at.split_once('-')?;
    Some((tile, start.parse().ok()?..end.parse().ok()?))
}
