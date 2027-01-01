pub(crate) mod anchoring;
pub(crate) mod anchors;
pub(crate) mod annotating;
pub(crate) mod diagram_comments;
pub(crate) mod drafts;
pub(crate) mod find;
pub(crate) mod keys;
pub(crate) use keys::{on_key as reading_key, open_find};
mod front_matter;
pub(crate) use front_matter::{card_keyed as front_matter_card, entries as front_matter_entries};
pub(crate) mod gallery;
pub(crate) mod ids;
pub(crate) mod images;
pub(crate) mod links;
pub(crate) mod marks;
mod passages;
mod reel;
pub(crate) mod sending;

use std::collections::HashMap;
use std::rc::Rc;

use attn_ui::blocks::{
    DOCUMENT, DOCUMENT_EDGE, DOCUMENT_GUTTER, Inline, Stack, Surface, document_inset,
};
use attn_ui::system::{
    Button as AttnButton, Laid, Reading, Size, Type, dot_on_line, held, laid_out_as_set,
    read_as as set_in, read_aside, words as attn_words,
};
use attn_ui::{GlyphButton, Tokens, glyph};
use rune::{Color, El, Image, LinkPaint, ScrollSpec, Span, Tx, col, memo, text};
use rune_kit::ScrollBar;
use rune_kit::{CodeFrame, ImageFrame, Markdown, MarkdownStyle};

use crate::State;
pub(crate) use crate::files::place::From;
use diagram_comments::{DiagramComments, Takes};

pub use annotating::Readings;
pub(crate) use annotating::Shows;
pub use drafts::Drafts;
pub use images::Pictures;
pub(crate) use images::{follow as follow_images, over as with_image_preview};
pub(crate) use links::Document;

/// How far a code block's Copy button sits in from the block's top right corner.
pub(crate) const COPY_INSET: f32 = 8.0;

pub(crate) fn card(padding: f32, reading: El, t: &Tokens) -> El {
    Surface::document(reading, padding, t)
}

pub(crate) fn card_fit(area: Option<u32>, widest: f32) -> (f32, Option<f32>) {
    let Some(area) = area else {
        return (document_inset(0.0), None);
    };
    let room = area as f32 - 2.0 * DOCUMENT_GUTTER;
    let padding = document_inset(room);
    let text = room.min(widest) - 2.0 * (padding + DOCUMENT_EDGE);
    (padding, Some(text.max(0.0)))
}

pub(crate) fn bare_fit(area: Option<u32>) -> (f32, Option<f32>) {
    let padding = document_inset(area.unwrap_or_default() as f32);
    let text = area.map(|area| (area as f32 - 2.0 * padding).max(0.0));
    (padding, text)
}

pub(crate) fn body(
    (tile, held): (&str, bool),
    title: &str,
    session: Option<&str>,
    content: Option<&attn_client::TileContent>,
    (machines, servers): (crate::machine::Machines, crate::review::setup::Servers),
    (pictures, drafts, readings): (&Pictures, &Drafts, &Readings),
    t: &Tokens,
) -> El {
    let Some(attn_client::TileContent {
        revision,
        message: content,
        ..
    }) = content
    else {
        return message(t, "Loading…", false);
    };
    if let Some(error) = content.error.as_deref().filter(|e| !e.is_empty()) {
        return message(t, error, true);
    }
    if content.content.trim().is_empty() {
        return message(t, "This file is empty.", false);
    }
    let view = format!("tile.{tile}.document");
    let gutter = format!("{view}.gutter");
    let host = content.host.as_deref().filter(|h| !h.is_empty());
    let away = machines.away(host);
    let uri = drafts::Source::File {
        path: content.path.clone(),
        host: host.map(str::to_owned),
    }
    .uri();
    let (draft, reading) = (drafts.get(&uri), readings.tiles.get(tile));
    let mut marks = annotating::highlights(draft, reading, tile, t);
    let comments = DiagramComments::of(draft, reading, tile, t);
    let finding = (content.review.is_none())
        .then(|| find::finding(readings, &view))
        .flatten();
    let found = find::highlights(finding, &content.content, &view);
    let matches = found.len();
    marks.extend(found);
    let kept = readings.kept(&view);
    let widest = if content.review.is_some() {
        crate::review::CARD_MAX_WIDTH
    } else {
        f32::INFINITY
    };
    let (padding, text_width) = card_fit(kept.width, widest);
    let notebook_root = if host.is_none() {
        crate::notebook::notebook_root_for_path(servers.settings, &content.path)
    } else {
        None
    };
    let version = (
        *revision,
        title,
        pictures.revision,
        (marks.clone(), comments.clone(), kept.clone()),
        *t,
    );
    let scroll = |card: El| {
        let document = attn_ui::system::holds_keys(
            col().key(view.clone()).role("document").label(title),
            held,
        )
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .items_center()
        .child(card)
        .scroll_bar_styled(attn_ui::document_scroll_bar(t));
        Surface::gutter(col().key(gutter.clone()).w_full().grow(1.0).min_h(0.0))
            .on_layout_tx({
                let (view, shows) = (view.clone(), Shows::Tile(tile.to_owned()));
                move |state: &mut State, [_, _, w, _], tx: &mut Tx| {
                    state.readings.measured(&view, &shows, w, tx)
                }
            })
            .child(document)
    };
    let card = |reading: El| card(padding, reading, t);
    let document = links::Document {
        path: content.path.clone(),
        session: session.map(str::to_owned),
        host: host.map(str::to_owned),
        away: away.clone(),
        view: view.clone(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: kept.ids.clone(),
        ask: None,
        placed: Vec::new(),
        notebook_root,
        from: From::Beside(attn_client::TileKey {
            desktop: content.desktop_id.clone(),
            tile: tile.to_owned(),
        }),
    };
    let read_source = |document: &Document, source: &str, part: Option<usize>, marking: Marking| {
        let pictures = pictures.of(host);
        reader(
            source,
            links::Document {
                part,
                ..document.clone()
            },
            pictures,
            kept.clone(),
            Some(marking),
            laid_out_as_set(look(t), DOCUMENT, text_width, t),
            t,
        )
    };
    if let Some(bundle) = content.review.as_ref() {
        let read_part = |part: std::ops::Range<usize>| {
            let marking = Marking {
                by: Some((uri.clone(), comments.clone())),
                highlights: within(&marks, &part),
            };
            let source = &content.content[part.clone()];
            let read = read_source(&document, source, Some(part.start), marking);
            comments.around(read, &part, source)
        };
        let card = crate::review::card_key(tile);
        let seen = format!("tile.{tile}.document");
        let marking = annotating::in_document(readings, tile, (&card, &seen), (padding, None), t);
        return crate::review::body(
            (tile, &view, title, padding, held),
            (&content.content, bundle, *revision),
            readings,
            (&document, &pictures.of(host), pictures.revision),
            (&read_part, {
                let mut h = std::hash::DefaultHasher::new();
                std::hash::Hash::hash(&(&document, &kept, &marks, &comments), &mut h);
                std::hash::Hasher::finish(&h)
            }),
            marking,
            drafts.get(&uri).map_or(&[][..], |d| &d.marks[..]),
            (content.host.as_deref().filter(|h| !h.is_empty()), servers),
            t,
        );
    }
    let root = annotating::root_key(tile);
    let reading = memo_reading(root.clone(), &document, version, |document| {
        read_source(
            document,
            &content.content,
            None,
            Marking {
                by: Some((uri, comments)),
                highlights: marks,
            },
        )
    });
    let seen = format!("tile.{tile}.document");
    let marking = annotating::in_document(readings, tile, (&root, &seen), (padding, text_width), t);
    let bar = finding.map(|finding| find::bar(&view, finding, matches, keys::source(tile), t));
    scroll(card(reading).children(marking)).children(bar)
}

pub(crate) fn still(
    view: String,
    width: f32,
    content: &attn_client::TileContent,
    (pictures, ids): (&Pictures, &ids::Ids),
    t: &Tokens,
) -> Option<El> {
    let attn_client::TileContent {
        revision, message, ..
    } = content;
    let failed = message.error.as_deref().is_some_and(|e| !e.is_empty());
    if failed || message.content.trim().is_empty() {
        return None;
    }
    let widest = if message.review.is_some() {
        crate::review::CARD_MAX_WIDTH
    } else {
        f32::INFINITY
    };
    let (padding, text_width) = card_fit(Some(width as u32), widest);
    let version = (*revision, width.to_bits(), pictures.revision, *t);
    let document = links::Document {
        path: message.path.clone(),
        session: None,
        host: None,
        away: None,
        view: view.clone(),
        opens_seed: None,
        seed: None,
        part: None,
        ids: ids.clone(),
        ask: None,
        placed: Vec::new(),
        notebook_root: None,
        from: From::Desktop,
    };
    let reading = memo_reading(format!("{view}.reading"), &document, version, |document| {
        let host = message.host.as_deref().filter(|h| !h.is_empty());
        reader(
            &message.content,
            document.clone(),
            pictures.of(host),
            annotating::Kept::default(),
            None,
            laid_out_as_set(look(t), DOCUMENT, text_width, t),
            t,
        )
    });
    let page = col().key(view).w_full().items_center();
    Some(Surface::gutter(page).child(card(padding, reading, t)))
}

pub(crate) type Highlights = Vec<(Vec<std::ops::Range<usize>>, rune_kit::Highlight)>;

pub(crate) struct Marking {
    by: Option<(String, DiagramComments)>,
    highlights: Highlights,
}

impl Marking {
    pub(crate) fn washes(highlights: Highlights) -> Self {
        Marking {
            by: None,
            highlights,
        }
    }
}

fn within(
    highlights: &[(Vec<std::ops::Range<usize>>, rune_kit::Highlight)],
    part: &std::ops::Range<usize>,
) -> Highlights {
    highlights
        .iter()
        .filter_map(|(ranges, highlight)| {
            let inside: Vec<_> = ranges
                .iter()
                .filter(|r| r.start < part.end && part.start < r.end)
                .map(|r| r.start.max(part.start) - part.start..r.end.min(part.end) - part.start)
                .collect();
            (!inside.is_empty()).then(|| (inside, highlight.clone()))
        })
        .collect()
}

/// Keeps what `read` draws of `document` until `version` or anything in the document changes. The
/// links drawn hold the document, and with it the place they open from.
pub(crate) fn memo_reading(
    key: String,
    document: &Document,
    version: impl std::hash::Hash,
    read: impl FnOnce(&Document) -> El,
) -> El {
    memo(key, (document, version), || read(document))
}

pub(crate) fn seed_reader(
    (drafts, readings): (&Drafts, &Readings),
    tile: &str,
    (document, seed, found, column): (&Document, &str, Highlights, Option<f32>),
    version: impl std::hash::Hash,
    read: impl FnOnce(&Document, Option<Marking>) -> El,
    t: &Tokens,
) -> (El, Vec<El>) {
    let uri = drafts::Source::Seed(seed.to_owned()).uri();
    let (draft, reading) = (drafts.get(&uri), readings.tiles.get(tile));
    let mut highlights = annotating::highlights(draft, reading, tile, t);
    let comments = DiagramComments::of(draft, reading, tile, t);
    highlights.extend(found);
    let reading = memo_reading(
        annotating::root_key(tile),
        document,
        (version, highlights.clone(), comments.clone()),
        |document| {
            let marking = Marking {
                by: Some((uri, comments)),
                highlights,
            };
            read(document, Some(marking))
        },
    );
    let (root, seen) = (
        annotating::root_key(tile),
        format!("seed-tile.{tile}.viewport"),
    );
    let marking = annotating::in_document(readings, tile, (&root, &seen), (0.0, column), t);
    (reading, marking)
}

pub(crate) fn reader(
    source: &str,
    document: Document,
    pictures: Rc<HashMap<String, Option<Image>>>,
    kept: annotating::Kept,
    marking: Option<Marking>,
    Laid { style, widest }: Laid,
    t: &Tokens,
) -> El {
    let mut document = document;
    let folded = document.view.clone();
    let copied_in = document.view.clone();
    let part = document.part;
    let root = marking
        .as_ref()
        .and_then(|m| m.by.as_ref())
        .map(|(_, comments)| match part {
            None => annotating::root_key(comments.tile()),
            Some(start) => annotating::part_key(comments.tile(), start),
        });
    if let Some(root) = &root {
        document.view = format!("{}/{root}", document.view);
    }
    let bars = scroll_bars_id(&document.view, part);
    let markdown = read_as(source)
        .details(
            {
                let folds = kept.folds;
                move |nth, tag| folds.get(&nth).copied().unwrap_or(tag)
            },
            move |state: &mut State, nth, open, _: &mut Tx| state.readings.fold(&folded, nth, open),
        )
        .code_frame({
            let (t, view, copied) = (*t, copied_in, kept.copied);
            move |card, frame| with_copy(card, frame, &view, copied, &t)
        })
        .fence_renderer(attn_ui::markdown::FRONT_MATTER, {
            let t = *t;
            move |yaml, _| Some(front_matter::card(yaml, &t))
        });
    let commented = marking.as_ref().and_then(|m| m.by.as_ref());
    let commented = commented.map(|(_, comments)| {
        let (takes, from) = match part {
            None => (Takes::PressAndButton, 0),
            Some(start) => (Takes::Button, start),
        };
        (
            comments.clone(),
            diagram_comments::by_fence(source),
            takes,
            from,
        )
    });
    let markdown = diagrams_around(markdown, bars, &style, t, {
        let t = *t;
        move |drawing, frame| {
            let Some((comments, fences, takes, from)) = &commented else {
                return drawing;
            };
            let Some(at) = fences.get(&frame.index).filter(|_| !frame.open) else {
                return drawing;
            };
            comments.on(drawing, &(from + at.start..from + at.end), *takes, &t)
        }
    });
    let (references, in_part) = (document.references(), part.is_some());
    let markdown = linked(markdown, document, pictures, t);
    let acting = move |reading: El| {
        let reading = references.clone().keys(reading);
        match in_part {
            true => reading,
            false => references.marks(reading),
        }
    };
    let markdown = attn_ui::system::dress_with_mentions(markdown.style(style), t, ids::is_mention);
    let build = |markdown: Markdown| held(markdown.build(attn_ui::kit(t)), widest);
    let Some(Marking { by, highlights }) = marking else {
        return ids::pointed(acting(build(markdown)), ids::Cards::All);
    };
    let markdown = markdown.highlights(highlights);
    let (Some((uri, comments)), Some(root)) = (by, root) else {
        return ids::pointed(acting(build(markdown)), ids::Cards::All);
    };
    let tile = comments.tile().to_owned();
    let pressed = tile.clone();
    let part = part.map(|start| (start, source.to_owned()));
    let markdown = markdown.on_highlight(move |state: &mut State, key: &str, _: &mut Tx| {
        annotating::mark_pressed(state, &pressed, key)
    });
    let reading = build(markdown).key(root).on_selection_change(
        move |state: &mut State, change, tx: &mut Tx| {
            let part = part
                .as_ref()
                .map(|(start, source)| (*start, source.as_str()));
            annotating::selection_changed(state, &tile, &uri, part, change, tx)
        },
    );
    ids::pointed(
        if in_part {
            col().w_full().child(acting(reading))
        } else {
            acting(reading)
        },
        ids::Cards::All,
    )
}

pub(crate) fn linked(
    markdown: Markdown,
    document: Document,
    pictures: Rc<HashMap<String, Option<Image>>>,
    t: &Tokens,
) -> Markdown {
    let (ids, styled, t) = (document.ids.clone(), document.clone(), *t);
    let markdown = linked_unmarked(markdown, document, pictures, &t);
    ids::marked(markdown, &ids, &t).link_style(move |href| {
        ids::look(&styled.ids, href, &t).or_else(|| unfollowed(&styled, href, &t))
    })
}

fn unfollowed(document: &Document, href: &str, t: &Tokens) -> Option<(Span, LinkPaint)> {
    (!document.verdict(href).follows).then(|| {
        (
            Span::new(0, 0).color(t.text_primary),
            LinkPaint::new().color(t.text_primary),
        )
    })
}

pub(crate) fn linked_unmarked(
    markdown: Markdown,
    document: Document,
    pictures: Rc<HashMap<String, Option<Image>>>,
    t: &Tokens,
) -> Markdown {
    let help = document.clone();
    let styled = document.clone();
    let tokens = *t;
    let pictured = pictured(markdown, &document, pictures, t);
    ids::unmarked(pictured, &document.ids)
        .on_link_secondary({
            let document = document.clone();
            move |_: &mut State, href: &str, at, tx: &mut Tx| {
                links::press_menu(
                    &document,
                    document.references(),
                    href,
                    at,
                    links::follow,
                    tx,
                )
            }
        })
        .on_link_tx(move |state: &mut State, href: &str, tx: &mut Tx| {
            let text = document.references();
            links::press(state, &document, text, href, links::follow_pressed, tx)
        })
        .link_help(move |href| help.verdict(href).help)
        .link_style(move |href| unfollowed(&styled, href, &tokens))
}

pub(crate) fn pictured(
    markdown: Markdown,
    document: &Document,
    pictures: Rc<HashMap<String, Option<Image>>>,
    t: &Tokens,
) -> Markdown {
    let (shows, named) = (document.clone(), document.clone());
    let (missed, t) = (pictures.clone(), *t);
    let ready = |image: &Image| image.is_ready() && image.error().is_none();
    markdown
        .images(move |src| {
            let picture = shows
                .picture(src)
                .and_then(|file| pictures.get(&file)?.clone());
            Some(picture.filter(ready).unwrap_or_else(images::stand_in))
        })
        .image_frame(move |shown: El, frame: &ImageFrame<'_>| {
            let file = named.picture(frame.src);
            let picture = file.as_ref().and_then(|file| missed.get(file));
            if !picture.is_some_and(|picture| picture.as_ref().is_some_and(ready)) {
                let failed = file.map(|_| matches!(picture, Some(None)));
                return missing(frame, failed, &t);
            }
            let (image, alt) = (frame.image.clone(), frame.alt.to_owned());
            shown.on_press(move |state: &mut State, tx: &mut Tx| {
                images::show(state, image.clone(), &alt, tx)
            })
        })
}

/// `markdown`, which reads in `style`, with attn's frames around its diagrams.
pub(crate) fn diagrams(
    markdown: Markdown,
    bars: String,
    style: &MarkdownStyle,
    t: &Tokens,
) -> Markdown {
    diagrams_around(markdown, bars, style, t, |drawing, _| drawing)
}

fn diagrams_around(
    markdown: Markdown,
    bars: String,
    style: &MarkdownStyle,
    t: &Tokens,
    around: impl Fn(El, &rune_kit::DiagramFrame<'_>) -> El + 'static,
) -> Markdown {
    let (t, style) = (*t, Rc::new(style.clone()));
    markdown.diagram_frame(move |card, frame| {
        let drawing = leaves_out(framed(card, frame, &bars, &style, &t), frame, &t);
        around(drawing, frame)
    })
}

pub(crate) fn look(t: &Tokens) -> MarkdownStyle {
    attn_ui::system::document_style(t)
}

fn missing(image: &ImageFrame<'_>, failed: Option<bool>, t: &Tokens) -> El {
    let named = if image.alt.is_empty() {
        image.src.rsplit('/').next().unwrap_or(image.src)
    } else {
        image.alt
    };
    let words = match failed {
        Some(true) => format!("[missing image: {named}]"),
        Some(false) => format!("[loading image: {named}]"),
        None => {
            let named = [image.alt, image.src]
                .into_iter()
                .find(|s| !s.is_empty())
                .unwrap_or("unknown source");
            format!("[blocked image: {named}]")
        }
    };
    read_aside(text(words), Reading::Text)
        .color(t.text_tertiary)
        .wrap()
}

fn scroll_bars_id(view: &str, part: Option<usize>) -> String {
    let view = view.replace('/', ".");
    match part {
        Some(start) => format!("{view}.part{start}."),
        None => format!("{view}."),
    }
}

pub(crate) fn anchor_in(
    source: &str,
    range: std::ops::Range<usize>,
) -> Option<attn_protocol::MarkdownAnnotationAnchor> {
    passages::Passages::read(source, &read_as(source)).anchor_of_source(range)
}

pub(crate) fn place_marks(
    source: &str,
    marks: &[attn_protocol::MarkdownAnnotation],
) -> Vec<drafts::Painted> {
    if marks.is_empty() {
        return Vec::new();
    }
    let passages = passages::Passages::read(source, &read_as(source));
    let mut painted = Vec::new();
    for mark in marks {
        let Some(anchor) = mark.anchor.as_ref().filter(|a| a.file.is_none()) else {
            continue;
        };
        let found = match passages.blocks.resolve(anchor) {
            anchoring::Resolved::Exact(found) | anchoring::Resolved::Moved(found, _) => found,
            anchoring::Resolved::Orphan => continue,
        };
        painted.push(drafts::Painted {
            id: mark.id.clone(),
            deletion: mark.r#type == "deletion",
            source: passages.source(found),
        });
    }
    painted
}

pub(crate) fn comment(
    anchor: attn_protocol::MarkdownAnnotationAnchor,
    said: String,
    now_ms: i64,
) -> attn_protocol::MarkdownAnnotation {
    marks::new_mark(anchor, marks::Saying::Comment(said), now_ms)
}

fn read_as(source: &str) -> Markdown {
    Markdown::new(source.to_owned())
        .dialect(attn_ui::markdown::DIALECT)
        .selectable(true)
        .input_transform(attn_ui::markdown::typeset(source))
        .block_keys(anchors::heading_keys(source))
        .scroll_wide(true)
}

/// The top-level blocks of `source` as [`reader`] keys them, each with the bytes it is written in.
pub(crate) fn block_sources(source: &str) -> Vec<(String, std::ops::Range<usize>)> {
    let headings = anchors::heading_keys(source);
    let rendered = read_as(source).rendered();
    (rendered.block_sources().iter().enumerate())
        .map(|(at, range)| {
            let heading = headings.iter().find(|(start, _)| *start == range.start);
            (
                heading.map_or_else(|| format!("b{at}"), |(_, key)| key.clone()),
                range.clone(),
            )
        })
        .collect()
}

pub(crate) fn with_copy(
    card: El,
    frame: &CodeFrame<'_>,
    view: &str,
    copied: Option<usize>,
    t: &Tokens,
) -> El {
    if frame.open {
        return card;
    }
    let card = undrawn(card, frame, t);
    let done = copied == Some(frame.index);
    let (glyph, label) = if done {
        (glyph::CHECK, "Copied!")
    } else {
        (glyph::COPY, "Copy code")
    };
    let (code, view, index) = (frame.source.to_owned(), view.to_owned(), frame.index);
    let button = GlyphButton::new(glyph, label)
        .help(label)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            tx.copy(code.clone());
            state.readings.copied(&view, index, tx);
        })
        .build(attn_ui::kit(t))
        .key("copy")
        .pin(None, Some(COPY_INSET), Some(COPY_INSET), None);
    let button = if done {
        button.color(t.success)
    } else {
        button.group_opacity(0.0, 1.0)
    };
    col().w_full().hover_group().child(card).child(button)
}

/// `card`, saying so when its code is a diagram that did not draw.
pub(crate) fn undrawn(card: El, frame: &CodeFrame<'_>, t: &Tokens) -> El {
    let diagram = frame.language == Some(attn_ui::markdown::UNDRAWN_DIAGRAM);
    if frame.open || !diagram {
        return card;
    }
    Stack::tight()
        .w_full()
        .child(attn_words("Diagram failed to render", Type::Small, t.error))
        .child(card)
}

/// A diagram whose card would draw it smaller than this share of its natural size shows at its
/// natural size instead, scrolling.
const LEAST_FIT: f32 = 0.8;

/// The tallest a large diagram's scroll box grows.
const LARGE_HEIGHT: f32 = 410.0;

fn framed(
    card: El,
    frame: &rune_kit::DiagramFrame<'_>,
    bars: &str,
    style: &MarkdownStyle,
    t: &Tokens,
) -> El {
    let large = (!frame.open)
        .then(|| images::WholeDiagram::too_large(frame.source, style, LEAST_FIT))
        .flatten();
    let label = attn_words("diagram", Type::Mono, t.text_tertiary);
    let Some((diagram, drawing)) = large else {
        return Stack::tight().w_full().child(label).child(card);
    };
    let size = drawing.size;
    let bar = Inline::top()
        .items_center()
        .child(label.grow(1.0))
        .child(
            Inline::joined()
                .child(dot_on_line(t.warning, Type::Small))
                .child(attn_words(
                    "Large diagram · 100%",
                    Type::Small,
                    t.text_tertiary,
                )),
        )
        .child(
            AttnButton::new("Focus diagram")
                .size(Size::Compact)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    images::show_diagram(state, diagram.clone(), size, tx)
                })
                .build(t)
                .key("focus")
                .into(),
        );
    let scrolled = Surface::figure(
        col()
            .key(format!("{bars}diagram-{}", frame.index))
            .w_full()
            .max_h(LARGE_HEIGHT)
            .scroll_xy()
            .child(drawing.el),
        drawing.surface,
        drawing.surface_border,
    )
    .scroll_bars_xy_styled(
        attn_ui::document_scroll_bar(t),
        attn_ui::document_scroll_bar(t).horizontal(),
    );
    Stack::tight().w_full().child(bar).child(scrolled)
}

fn leaves_out(card: El, frame: &rune_kit::DiagramFrame<'_>, t: &Tokens) -> El {
    let skipped = if frame.open {
        Vec::new()
    } else {
        rune_kit::mermaid::skipped(frame.source)
    };
    if skipped.is_empty() {
        return card;
    }
    Stack::tight()
        .w_full()
        .child(card)
        .child(attn_words(
            "This diagram leaves out what it cannot read:",
            Type::Small,
            t.error,
        ))
        .children(
            skipped
                .into_iter()
                .map(|statement| attn_words(statement, Type::Mono, t.error)),
        )
}

fn message(t: &Tokens, message: &str, error: bool) -> El {
    let said = if error {
        set_in(text(message), Reading::Text).color(attn_ui::colors::mix_srgb(
            t.error,
            Color::WHITE,
            0.24,
        ))
    } else {
        read_aside(text(message), Reading::Text).color(t.text_tertiary)
    };
    Surface::gutter(col().w_full().h_full().child(said.wrap()))
}

#[derive(serde::Deserialize)]
struct MarkdownParams<'a> {
    #[serde(borrow)]
    path: Option<std::borrow::Cow<'a, str>>,
    #[serde(borrow)]
    host: Option<std::borrow::Cow<'a, str>>,
}

fn parse_params(params: &str) -> Option<MarkdownParams<'_>> {
    let trimmed = params.trim();
    trimmed
        .starts_with('{')
        .then(|| serde_json::from_str(trimmed).ok())
        .flatten()
}

pub(crate) fn path_from_params(params: &str) -> Option<String> {
    let trimmed = params.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') {
        let parsed = serde_json::from_str::<MarkdownParams<'_>>(trimmed).ok()?;
        return parsed
            .path
            .filter(|s| !s.is_empty())
            .map(std::borrow::Cow::into_owned);
    }
    Some(trimmed.to_owned())
}

pub(crate) fn host_from_params(params: &str) -> Option<String> {
    parse_params(params)?
        .host
        .filter(|s| !s.is_empty())
        .map(std::borrow::Cow::into_owned)
}

pub(crate) fn plain_markdown_tile(
    params: &str,
    content: Option<&attn_client::TileContent>,
    keep_error: bool,
) -> Option<(String, Option<String>)> {
    let c = content?;
    if c.message.review.is_some() {
        return None;
    }
    if !keep_error && c.message.error.as_deref().is_some_and(|e| !e.is_empty()) {
        return None;
    }
    if c.message.path.is_empty() {
        return None;
    }
    let host = c
        .message
        .host
        .clone()
        .filter(|h| !h.is_empty())
        .or_else(|| host_from_params(params));
    Some((c.message.path.clone(), host))
}
