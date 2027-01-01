mod blocks;
mod diagram;
mod document;
mod edits;
mod file;
mod frames;
mod keys;
mod marks;
mod nav;
mod search;
pub(crate) mod setup;
mod stop;

pub use nav::places_built;

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use attn_protocol::{ReviewBundle, ReviewFlow, ReviewRow};
use attn_ui::Tokens;
use attn_ui::blocks::{Bar, Inline, Pane, Stack, Surface, Tray};
use attn_ui::system::{Type, words};
use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, memo, row};
use rune_kit::ScrollBar;

use crate::State;
use crate::vim::{self, Command};
use document::Part;
use frames::{Frame, MapPlace, Side};

/// How far the review's floating panels, the finding's panel, the editor and the composer, sit in
/// from the review's edges.
const PANEL_INSET: f32 = 24.0;

/// The review's card, wider than the markdown reader's.
pub(crate) const CARD_MAX_WIDTH: f32 = 1180.0;
/// How far the moved notes stand under the review's last part, at least.
const MOVED_ABOVE: f32 = 21.0;
/// The frames the reader draws.
const BUILT: [Frame; 3] = [Frame::Brief, Frame::Walkthrough, Frame::Map];
/// The Walkthrough's script column is this wide, at most this share of the tile.
const SCRIPT_WIDTH: f32 = 440.0;
const SCRIPT_SHARE: f32 = 0.38;
/// The file view beside the document is this wide, at most this share of the tile.
const FILE_VIEW_WIDTH: f32 = 780.0;
const FILE_VIEW_SHARE: f32 = 0.64;
/// The Map's diagram column takes this share of the tile's width when it sits beside the step.
const DIAGRAM_SHARE: f32 = 0.44;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Spot {
    Block {
        text: u64,
        nth: usize,
    },
    Facts,
    File(String),
    Row {
        path: String,
        old: Option<i64>,
        now: Option<i64>,
    },
    NotShown(String),
    Arrow(String),
}

pub(crate) struct Place {
    pub(crate) spot: Spot,
    pub(crate) key: String,
    pub(crate) part: usize,
    pub(crate) stop: Option<usize>,
    pub(crate) arrow: Option<usize>,
    pub(crate) rows: (usize, usize),
}

#[derive(Default)]
pub(crate) struct Review {
    frame: Option<Frame>,
    side: Side,
    map: MapPlace,
    cursor: Option<Spot>,
    at: usize,
    files_shown: bool,
    help: bool,
    files: Vec<file::OpenFile>,
    filled: bool,
    next_file: u64,
    expansions: HashMap<(String, i64), Expansion>,
    seen: u64,
    stage: Option<(String, i64, usize)>,
    select_from: Option<Spot>,
    sending: Option<(marks::Verdict, Option<crate::markdown::drafts::To>)>,
    nav: nav::Nav,
    verdict: Option<marks::Verdict>,
    keys_room: Option<u32>,
    asked: u64,
    widening: HashMap<(String, i64), u64>,
    edited: Option<(String, i64)>,
    warming: (u64, Vec<(String, String)>),
    sideways: file::Sideways,
}

pub(crate) struct Expansion {
    rows: Rc<[ReviewRow]>,
    extra: usize,
    stop: String,
}

fn stop_seen(stop: &attn_protocol::ReviewStop) -> String {
    serde_json::to_string(stop).unwrap_or_default()
}

/// Lines of files the reader keeps colors for, past which it forgets the oldest.
const COLORED_LINES: usize = 25_000;

#[derive(Default)]
pub struct Reviews {
    tiles: HashMap<String, Review>,
    colors: Vec<((String, String), Rc<stop::Colors>)>,
    oversize: Vec<(String, String)>,
    search: Option<search::Search>,
    composer: Option<marks::Composer>,
    composer_text: attn_ui::system::LongText,
    search_query: rune::TextEdit,
    editing: Option<edits::Open>,
    edit_text: attn_ui::system::LongText,
}

impl Reviews {
    pub(crate) fn has_tiles(&self) -> bool {
        !self.tiles.is_empty()
    }
    pub(crate) fn keys_measured(&mut self, tile: &str, width: f32, tx: &mut Tx) -> bool {
        let width = Some(width.round() as u32);
        let review = self.tiles.entry(tile.to_owned()).or_default();
        if review.keys_room == width {
            tx.live_only();
            return false;
        }
        review.keys_room = width;
        true
    }

    pub(crate) fn widenings(&self) -> Vec<(&str, &str, i64, usize)> {
        let mut all: Vec<_> = self
            .tiles
            .iter()
            .flat_map(|(tile, review)| {
                review
                    .expansions
                    .iter()
                    .map(|((path, from), e)| (tile.as_str(), path.as_str(), *from, e.extra))
            })
            .collect();
        all.sort_unstable();
        all
    }

    fn nav_mut(&mut self, tile: &str) -> Option<&mut nav::Nav> {
        self.tiles.get_mut(tile).map(|r| &mut r.nav)
    }

    fn boxed(&self) -> bool {
        self.editing.is_some()
            || self.composer.is_some()
            || self.search.is_some()
            || self.tiles.values().any(|r| r.sending.is_some() || r.help)
    }

    fn colors(&self, path: &str, hash: &str) -> Option<Rc<stop::Colors>> {
        self.colors
            .iter()
            .find(|((p, h), _)| p == path && h == hash)
            .map(|(_, c)| c.clone())
    }

    fn keep_colors(&mut self, path: &str, hash: &str, rows: &[ReviewRow]) {
        let key = (path.to_owned(), hash.to_owned());
        if hash.is_empty() || self.colors(path, hash).is_some() || self.oversize.contains(&key) {
            return;
        }
        if rows.len() > COLORED_LINES {
            self.oversize.push(key);
            return;
        }
        let colors = Rc::new(stop::Colors::read(path, rows));
        self.colors
            .push(((path.to_owned(), hash.to_owned()), colors.clone()));
        while self.colors.len() > 1
            && self.colors.iter().map(|(_, c)| c.len()).sum::<usize>() > COLORED_LINES
        {
            self.colors.remove(0);
        }
    }

    fn colored(&self, path: &str, hash: &str) -> bool {
        self.colors(path, hash).is_some()
            || self.oversize.iter().any(|(p, h)| p == path && h == hash)
    }
}

pub(crate) struct Reading<'a> {
    source: &'a str,
    bundle: &'a ReviewBundle,
    frame: Frame,
    side: Side,
    parts: Vec<Part>,
    shown: Range<usize>,
    map: Option<(usize, usize)>,
    places: Vec<Place>,
    widened: Vec<Option<Rc<[ReviewRow]>>>,
    stage: Option<(usize, Option<i64>)>,
}

impl<'a> Reading<'a> {
    pub(crate) fn new(
        tile: &str,
        source: &'a str,
        bundle: &'a ReviewBundle,
        review: &Review,
    ) -> Self {
        let frame = review
            .frame
            .filter(|f| frames::offered(bundle, &BUILT).contains(f))
            .unwrap_or_else(|| frames::opening(bundle, &BUILT));
        let side = review.side;
        let parts = document::parts(source, bundle);
        let (shown, map) = match frame {
            Frame::Map => {
                let list = frames::map_stops(bundle, side);
                let index = frames::map_index(bundle, &list, &review.map);
                let stop = list.get(index).map(|m| m.stop);
                (step(&parts, stop), Some((index, list.len())))
            }
            _ => (0..parts.len(), None),
        };
        let stage = (frame == Frame::Walkthrough)
            .then(|| {
                let stop = stage_stop(bundle, review.stage.as_ref())?;
                Some((stop, review.files.first().and_then(file::OpenFile::line)))
            })
            .flatten();
        let mut reading = Reading {
            stage,
            source,
            bundle,
            frame,
            side,
            parts,
            shown,
            map,
            places: Vec::new(),
            widened: bundle
                .stops
                .iter()
                .map(|s| {
                    review
                        .expansions
                        .get(&(s.path.clone(), s.from))
                        .map(|e| e.rows.clone())
                })
                .collect(),
        };
        reading.places = reading.places_of(tile, review.files_shown);
        reading
    }

    fn rows_of(&self, stop: usize) -> &[ReviewRow] {
        self.widened[stop]
            .as_deref()
            .unwrap_or(&self.bundle.stops[stop].rows)
    }

    fn shows(&self, at: usize) -> bool {
        self.shown.contains(&at)
            && match (&self.parts[at], self.frame) {
                (Part::Summary | Part::Diagram(_), Frame::Map) => false,
                (Part::Diagram(flow), _) => {
                    frames::shows(self.bundle, &self.bundle.flows[*flow], self.side)
                }
                _ => true,
            }
    }

    fn places_of(&self, tile: &str, files_shown: bool) -> Vec<Place> {
        if self.frame == Frame::Walkthrough {
            return Vec::new();
        }
        let prefix = prefix(tile);
        let bundle = self.bundle;
        let mut seen: HashMap<u64, usize> = HashMap::new();
        let mut arrows: HashMap<String, usize> = HashMap::new();
        let mut places = Vec::new();
        let place = |spot, key, part| Place {
            spot,
            key,
            part,
            stop: None,
            arrow: None,
            rows: (0, 0),
        };
        for (part, at) in self.parts.iter().zip(0..) {
            if !self.shows(at) {
                continue;
            }
            let key = format!("{prefix}.part.{at}");
            match part {
                Part::Prose { source: range, .. } => {
                    let text = hash(&self.source[range.clone()]);
                    let nth = seen.entry(text).or_default();
                    places.push(place(Spot::Block { text, nth: *nth }, key, at));
                    *nth += 1;
                }
                Part::Summary => {
                    places.push(place(Spot::Facts, format!("{prefix}.facts"), at));
                    if files_shown {
                        places.extend(bundle.files.iter().zip(0..).map(|(file, i)| {
                            place(
                                Spot::File(file.path.clone()),
                                format!("{prefix}.file.{i}"),
                                at,
                            )
                        }));
                    }
                }
                Part::Stop(stop) => {
                    let rows = self.rows_of(*stop);
                    let path = &bundle.stops[*stop].path;
                    if blocks::is_document(path) {
                        let read = blocks::blocks(rows);
                        places.extend(read.blocks.iter().zip(0..).map(|(b, j)| Place {
                            stop: Some(*stop),
                            rows: b.rows,
                            ..place(
                                Spot::Row {
                                    path: path.clone(),
                                    old: None,
                                    now: Some(b.from),
                                },
                                stop::row_key(&key, j),
                                at,
                            )
                        }));
                    } else {
                        places.extend(rows.iter().zip(0..).map(|(row, j)| Place {
                            stop: Some(*stop),
                            rows: (j, j),
                            ..place(row_spot(path, row), stop::row_key(&key, j), at)
                        }));
                    }
                }
                Part::NotShown => {
                    places.extend(bundle.not_shown.iter().zip(0..).map(|(entry, j)| {
                        place(
                            Spot::NotShown(entry.path.clone()),
                            format!("{key}.entry.{j}"),
                            at,
                        )
                    }));
                }
                Part::Diagram(index) => {
                    let flow = &bundle.flows[*index];
                    let diagram = bundle.flows[..*index]
                        .iter()
                        .filter(|f| f.drawn && f.side == flow.side)
                        .count();
                    for message in &flow.messages {
                        let Some(stop) = message
                            .stop_line
                            .and_then(|l| bundle.stops.iter().position(|s| s.heading_line == l))
                        else {
                            continue;
                        };
                        let s = &bundle.stops[stop];
                        let base = format!(
                            "{}:{diagram}:{}:{}:{}",
                            flow.side.as_deref().unwrap_or(""),
                            s.path,
                            s.from,
                            message.text
                        );
                        let nth = arrows.entry(base.clone()).or_default();
                        places.push(Place {
                            arrow: Some(stop),
                            ..place(
                                Spot::Arrow(format!("{base}:{nth}")),
                                arrow_key(&key, message.line),
                                at,
                            )
                        });
                        *nth += 1;
                    }
                }
            }
        }
        places
    }

    fn cursor(&self, review: &Review) -> Option<usize> {
        let last = self.places.len().checked_sub(1)?;
        if let Some((path, line)) = &review.edited {
            let edited = Spot::Row {
                path: path.clone(),
                old: None,
                now: Some(*line),
            };
            if let Some(at) = self.places.iter().position(|p| p.spot == edited) {
                return Some(at);
            }
        }
        let Some(spot) = review.cursor.as_ref() else {
            return self.map_start();
        };
        self.places
            .iter()
            .enumerate()
            .filter(|(_, p)| &p.spot == spot)
            .map(|(i, _)| i)
            .min_by_key(|i| i.abs_diff(review.at))
            .or_else(|| self.map_start())
            .or(Some(review.at.min(last)))
    }

    fn map_start(&self) -> Option<usize> {
        let (index, _) = self.map?;
        let stop = frames::map_stops(self.bundle, self.side).get(index)?.stop;
        self.places.iter().position(|p| p.stop == Some(stop))
    }

    fn place(&self, cursor: Option<usize>) -> Option<(usize, Option<i64>)> {
        if self.frame == Frame::Walkthrough {
            return self.stage;
        }
        let at = cursor?;
        let place = &self.places[at];
        if let Some(stop) = place.arrow {
            return Some((stop, None));
        }
        if let Some(stop) = place.stop {
            let now = match &place.spot {
                Spot::Row { now, .. } => *now,
                _ => None,
            };
            return Some((stop, now));
        }
        self.parts[place.part..].iter().find_map(|p| match p {
            Part::Stop(s) => Some((*s, None)),
            _ => None,
        })
    }
}

fn stage_stop(bundle: &ReviewBundle, key: Option<&(String, i64, usize)>) -> Option<usize> {
    let last = bundle.stops.len().checked_sub(1)?;
    let Some((path, from, index)) = key else {
        return Some(0);
    };
    bundle
        .stops
        .iter()
        .position(|s| &s.path == path && s.from == *from)
        .or(Some((*index).min(last)))
}

fn stage_line(stop: &attn_protocol::ReviewStop) -> Option<i64> {
    let look = stop.notes.iter().find(|n| n.look && n.now_from > 0);
    if let Some(look) = look {
        return Some(look.now_from);
    }
    let change = stop.rows.iter().find(|r| {
        r.kind == "+"
            && r.now
                .is_some_and(|n| n >= stop.now_from && n <= stop.now_to)
    });
    change
        .and_then(|r| r.now)
        .or((stop.now_from > 0).then_some(stop.now_from))
}

fn step(parts: &[Part], stop: Option<usize>) -> Range<usize> {
    let Some(at) = parts
        .iter()
        .position(|p| stop.is_some_and(|s| *p == Part::Stop(s)))
    else {
        return 0..0;
    };
    let start = (0..=at).rev().find(|&i| parts[i].opens_step()).unwrap_or(0);
    let end = (at + 1..parts.len())
        .find(|&i| parts[i].opens_step())
        .unwrap_or(parts.len());
    start..end
}

fn prefix(tile: &str) -> String {
    format!("tile.{tile}.review")
}

pub(crate) fn card_key(tile: &str) -> String {
    format!("{}.card", prefix(tile))
}

fn arrow_key(part: &str, line: i64) -> String {
    format!("{part}.arrow.{line}")
}

fn row_spot(path: &str, row: &ReviewRow) -> Spot {
    Spot::Row {
        path: path.to_owned(),
        old: row.old,
        now: row.now,
    }
}

fn hash(text: &str) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

pub(crate) fn body(
    (tile, view, title, padding, held): (&str, &str, &str, f32, bool),
    (source, bundle, revision): (&str, &ReviewBundle, u64),
    readings: &crate::markdown::Readings,
    (document, pictures, pictured): (
        &crate::markdown::Document,
        &Rc<HashMap<String, Option<rune::Image>>>,
        u64,
    ),
    (read, read_version): (&dyn Fn(std::ops::Range<usize>) -> El, u64),
    marking: Vec<El>,
    draft: &[attn_protocol::MarkdownAnnotation],
    (host, servers): (Option<&str>, setup::Servers),
    t: &Tokens,
) -> El {
    let reviews = &readings.reviews;
    let sent = readings.tiles.get(tile).and_then(|r| r.sent.as_ref());
    let fresh = Review::default();
    let review = reviews.tiles.get(tile).unwrap_or(&fresh);
    let reading = Reading::new(tile, source, bundle, review);
    let placed = placements(review, bundle, draft);
    let asking = stop::Asking {
        labels: review.nav.picking.as_ref().map(|(_, line, names, typed)| {
            let shown = names
                .iter()
                .filter(|n| n.label.starts_with(typed.as_str()))
                .cloned()
                .collect();
            (line.row.clone(), shown)
        }),
        asked: review.nav.asking.as_ref().map(|(_, row, _, _)| row.clone()),
    };
    let marks_on = |path: &str| -> Vec<(i64, &attn_protocol::MarkdownAnnotation)> {
        placed
            .iter()
            .filter_map(|(m, p, at)| match at {
                marks::Placed::Line(line) if p == path => Some((*line, *m)),
                _ => None,
            })
            .collect()
    };
    let marks_at = |open: &file::OpenFile| -> Vec<El> {
        let line = open.line();
        marks_on(&open.target.path)
            .into_iter()
            .filter(|(at, _)| Some(*at) == line)
            .map(|(_, m)| marks::mark_row(m, t))
            .collect()
    };
    let moved: Vec<&attn_protocol::MarkdownAnnotation> = placed
        .iter()
        .filter(|(_, _, at)| *at == marks::Placed::Moved)
        .map(|(m, _, _)| *m)
        .collect();
    let cursor = reading.cursor(review);
    let cursor_key = cursor.map(|i| reading.places[i].key.clone());
    let prefix = prefix(tile);
    let sides = frames::has_sides(bundle);
    let parts = reading.parts.iter().zip(0..).filter_map(|(part, at)| {
        if !reading.shows(at) {
            return None;
        }
        let margins = part.margins();
        let key = format!("{prefix}.part.{at}");
        let on = |place: &Place| place.part == at;
        let current = cursor.filter(|&i| on(&reading.places[i]));
        Some((
            margins,
            match part {
                Part::Prose {
                    source: range,
                    block: kind,
                } => {
                    let text = &reading.source[range.clone()];
                    let at = (text, range.start, read_version, *t);
                    let block = memo(format!("{key}.text"), at, || read(range.clone()));
                    let el = col()
                        .key(key.clone())
                        .w_full()
                        .max_w(prose_width(*kind))
                        .self_center()
                        .child(block);
                    attn_ui::blocks::here(
                        prose_press(el, tile, key, document).role("group"),
                        current.is_some(),
                        t,
                    )
                }
                Part::Summary => keys::summary(
                    tile,
                    bundle,
                    review,
                    current.map(|i| &reading.places[i].spot),
                    t,
                ),
                Part::Stop(index) if reading.frame == Frame::Walkthrough => {
                    let stage = reading
                        .stage
                        .filter(|(s, _)| s == index)
                        .map(|(_, line)| line);
                    let script = stop::script(&key, &bundle.stops[*index], stage, t);
                    if stage.is_some() {
                        script
                    } else {
                        let stop = *index;
                        script.on_press(pressed(tile, move |state, tile, message, tx| {
                            let Some(bundle) = message.review.as_ref() else {
                                return;
                            };
                            let parts = document::parts(&message.content, bundle);
                            apply(
                                state,
                                tile,
                                message,
                                &parts,
                                None,
                                Some(Move::Stage(stop, None)),
                                tx,
                            );
                        }))
                    }
                }
                Part::Stop(index) => {
                    let first = reading.places.iter().position(on).unwrap_or(0);
                    let row = current.map(|i| i - first);
                    let s = &bundle.stops[*index];
                    let colors = reviews.colors(&s.path, &s.file_hash);
                    let rows = reading.rows_of(*index);
                    let on = marks_on(&s.path);
                    let selected_places = current
                        .filter(|_| review.select_from.is_some())
                        .and_then(|c| selected_places(&reading, review, c))
                        .map(|(a, b)| (a - first, b - first));
                    let selected = current
                        .filter(|_| review.select_from.is_some())
                        .and_then(|c| selected_rows(&reading, review, c))
                        .map(|(_, a, b)| (a, b));
                    let marked: Vec<_> = on
                        .iter()
                        .map(|(l, m)| (*l, m.id.clone(), m.text.clone(), m.answer.clone()))
                        .collect();
                    let version = (
                        revision,
                        row,
                        selected,
                        colors.is_some(),
                        rows.len(),
                        marked,
                        asking.clone(),
                        pictured,
                        *t,
                    );
                    crate::markdown::memo_reading(key.clone(), document, version, |document| {
                        if blocks::is_document(&s.path) {
                            let file = crate::markdown::Document {
                                path: in_repository(bundle, &s.path),
                                ..document.clone()
                            };
                            return blocks::view(
                                (tile, &key, host.is_none()),
                                s,
                                (&file, pictures),
                                (rows, &blocks::blocks(rows)),
                                (row, selected_places),
                                &on,
                                t,
                            );
                        }
                        stop::stop(
                            (tile, &key),
                            s,
                            rows,
                            (row, selected),
                            (&on, &asking),
                            colors.as_deref(),
                            t,
                        )
                    })
                }
                Part::NotShown => keys::not_shown(
                    (Some(tile), &key),
                    bundle,
                    current.map(|i| &reading.places[i].spot),
                    t,
                ),
                Part::Diagram(index) => {
                    let flow = &bundle.flows[*index];
                    let current = current.map(|i| reading.places[i].key.clone());
                    let drawn = memo(key.clone(), (revision, current.clone(), *t), || {
                        diagram::diagram(
                            &key,
                            flow,
                            &|m| {
                                let place = m.stop_line.map(|_| arrow_key(&key, m.line));
                                diagram::Mark {
                                    current: place.is_some() && place == current,
                                    place: place.map(|key| (tile.to_owned(), key)),
                                }
                            },
                            t,
                        )
                    });
                    let switch = (sides && flow.side.is_some())
                        .then(|| side_switch(&format!("{key}.side"), tile, reading.side, t));
                    Stack::tight().w_full().children(switch).child(drawn)
                }
            },
        ))
    });
    let moved = (!moved.is_empty()).then(|| {
        let notes = Stack::tight()
            .key(format!("{prefix}.moved"))
            .role("region")
            .label("Moved notes")
            .w_full()
            .child(words("Moved notes", Type::Name, t.text_primary))
            .child(
                words(
                    "The lines these were written on changed. They still go with the review, marked as moved.",
                    Type::Body,
                    t.text_secondary,
                )
                .wrap(),
            )
            .children(moved.iter().map(|m| marks::mark_row(m, t)));
        ((MOVED_ABOVE, 0.0), notes)
    });
    let card = Surface::document(
        col()
            .key(card_key(tile))
            .w_full()
            .children(Stack::flowing(parts.chain(moved))),
        padding,
        t,
    )
    .max_w(CARD_MAX_WIDTH)
    .children(marking);
    let mut document = Surface::gutter(
        attn_ui::system::holds_keys(col().key(view).role("document").label(title), held)
            .min_h(0.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            })
            .scroll_anchor(),
    )
    .items_center()
    .on_layout_tx({
        let (view, shows) = (
            view.to_owned(),
            crate::markdown::Shows::Tile(tile.to_owned()),
        );
        move |state: &mut State, [_, _, w, _], tx: &mut Tx| {
            state.readings.measured(&view, &shows, w, tx)
        }
    })
    .child(card);
    if let Some(key) = cursor_key {
        document = document.active_descendant(key);
    }
    let frame = match reading.frame {
        Frame::Map => map(
            tile,
            &reading,
            document
                .w_full()
                .grow(1.0)
                .scroll_bar_styled(attn_ui::scroll_bar(t)),
            revision,
            t,
        ),
        Frame::Walkthrough => {
            let script = (!review.filled).then(|| {
                document
                    .w_frac(SCRIPT_SHARE)
                    .max_w(SCRIPT_WIDTH)
                    .border_sides([0.0, 1.0, 0.0, 0.0], t.border)
                    .scroll_bar_styled(attn_ui::scroll_bar(t))
            });
            let stage = match review.files.last() {
                Some(open) => {
                    let notes: Vec<&attn_protocol::ReviewNote> = bundle
                        .stops
                        .iter()
                        .filter(|s| s.path == open.target.path)
                        .flat_map(|s| &s.notes)
                        .collect();
                    let colors = reviews.colors(&open.target.path, &open.hash);
                    file::view(
                        &prefix,
                        tile,
                        open,
                        &review.sideways,
                        (review.files.len(), true),
                        (&notes, marks_at(open)),
                        (colors, &asking),
                        t,
                    )
                    .grow(1.0)
                    .min_w(0.0)
                }
                None => col().grow(1.0),
            };
            row()
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .children(script)
                .child(stage)
        }
        Frame::Brief => document
            .w_full()
            .grow(1.0)
            .scroll_bar_styled(attn_ui::scroll_bar(t)),
    };
    let frame = match review
        .files
        .last()
        .filter(|_| reading.frame != Frame::Walkthrough)
    {
        None => frame,
        Some(open) => {
            let notes: Vec<&attn_protocol::ReviewNote> = bundle
                .stops
                .iter()
                .filter(|s| s.path == open.target.path)
                .flat_map(|s| &s.notes)
                .collect();
            let colors = reviews.colors(&open.target.path, &open.hash);
            let view = file::view(
                &prefix,
                tile,
                open,
                &review.sideways,
                (review.files.len(), false),
                (&notes, marks_at(open)),
                (colors, &asking),
                t,
            );
            let width = rune::memo::layout(&prefix).map_or(0.0, |r| r[2]);
            let view = if review.filled {
                view.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            } else {
                view.pin(None, Some(0.0), Some(0.0), Some(0.0))
                    .w(FILE_VIEW_WIDTH.min(width * FILE_VIEW_SHARE))
            };
            col().w_full().grow(1.0).min_h(0.0).child(frame).child(view)
        }
    };
    let offered = frames::offered(bundle, &BUILT);
    let read_only = reads_outside(review);
    col()
        .key(prefix.clone())
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(frame)
        .children(nav::note_line(tile, &review.nav, t).map(|n| {
            Tray::new(format!("{prefix}.nav.note"), "Finding")
                .push(n)
                .build(t)
        }))
        .children(review.nav.panel.as_ref().map(|p| {
            nav::panel_view(tile, p, t).pin(Some(0.0), Some(PANEL_INSET), Some(0.0), None)
        }))
        .child(keys::key_line(
            tile,
            (reading.frame, &offered),
            (
                sides,
                !review.files.is_empty() && reading.frame != Frame::Walkthrough,
                !read_only,
            ),
            (
                setup::states(tile, bundle, host, servers, t),
                review.keys_room,
            ),
            t,
        ))
        .children(
            review
                .help
                .then(|| floating(keys::sheet(&prefix, read_only, t), 0.10, 560.0, 0.90)),
        )
        .children(
            reviews
                .editing
                .as_ref()
                .filter(|e| e.tile == tile)
                .map(|e| {
                    edits::view(e, &reviews.edit_text, t).pin(
                        Some(0.0),
                        Some(PANEL_INSET),
                        Some(0.0),
                        None,
                    )
                }),
        )
        .children(
            reviews
                .composer
                .as_ref()
                .filter(|c| c.tile == tile)
                .map(|c| {
                    col()
                        .pin(
                            Some(PANEL_INSET),
                            Some(PANEL_INSET),
                            Some(PANEL_INSET),
                            None,
                        )
                        .child(marks::composer_view(c, &reviews.composer_text, t))
                }),
        )
        .children(review.sending.as_ref().map(|(verdict, destination)| {
            let carried: Vec<&attn_protocol::MarkdownAnnotation> = draft.iter().collect();
            let to = destination.as_ref().map(|d| match d {
                crate::markdown::drafts::To::Session(id) => marks::Recipient::Session(
                    servers
                        .sessions
                        .iter()
                        .find(|s| s.id.as_str() == id.as_str())
                        .map_or_else(
                            || id.clone(),
                            |s| crate::sidebar::model::display_name(s, servers.harnesses),
                        ),
                ),
                crate::markdown::drafts::To::Seed(seed) => marks::Recipient::Seed(seed.clone()),
            });
            let sheet = marks::sheet(tile, &carried, *verdict, to, sent, t);
            floating(sheet, 0.10, 640.0, 0.92)
        }))
        .children(reviews.search.as_ref().filter(|s| s.tile == tile).map(|s| {
            floating(
                search::view(s, &reviews.search_query, bundle, t),
                0.12,
                640.0,
                0.90,
            )
        }))
}

fn prose_width(block: document::Prose) -> f32 {
    match block {
        document::Prose::Other => f32::INFINITY,
        _ => attn_ui::blocks::DOCUMENT,
    }
}

fn floating(panel: El, down: f32, width: f32, share: f32) -> El {
    col()
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .items_center()
        .child(rune::el().h_frac(down))
        .child(panel.w_frac(share).max_w(width))
        .child(rune::el().h_frac(down))
}

fn side_switch(key: &str, tile: &str, side: Side, t: &Tokens) -> El {
    let tab = |s: Side, name: &str| {
        let on = s == side;
        words(
            name.to_owned(),
            Type::Control,
            if on { t.text_primary } else { t.text_tertiary },
        )
        .key(format!("{key}.{}", s.name()))
        .role("tab")
        .label(name.to_owned())
        .focus_selected(on)
        .on_press(pressed(tile, move |state, tile, _, tx| {
            pick_side(state, tile, s, tx)
        }))
    };
    Inline::loose()
        .role("tablist")
        .label("Sides")
        .child(tab(Side::Before, "Before"))
        .child(tab(Side::After, "After"))
        .child(words("b", Type::Small, t.text_tertiary))
}

fn map(tile: &str, reading: &Reading, document: El, revision: u64, t: &Tokens) -> El {
    let prefix = &prefix(tile);
    let bundle = reading.bundle;
    let list = frames::map_stops(bundle, reading.side);
    let (index, count) = reading.map.unwrap_or((0, 0));
    let current = list.get(index);
    let diagrams = bundle
        .flows
        .iter()
        .zip(0..)
        .filter(|(f, _)| frames::shows(bundle, f, reading.side))
        .map(|(flow, i)| {
            let key = format!("{prefix}.map.{i}");
            let at = current
                .filter(|c| std::ptr::eq(c.flow, flow))
                .map(|c| c.message.line);
            memo(key.clone(), (revision, at, *t), || {
                diagram::diagram(
                    &key,
                    flow,
                    &|m| diagram::Mark {
                        place: None,
                        current: Some(m.line) == at,
                    },
                    t,
                )
            })
        });
    let arrow = match current {
        Some(c) => {
            let sided = if frames::has_sides(bundle) {
                format!(" · {} the change", reading.side.name())
            } else {
                String::new()
            };
            let route = format!(
                "{} → {}",
                participant(c.flow, &c.message.from),
                participant(c.flow, &c.message.to)
            );
            Stack::tight()
                .key(format!("{prefix}.map.arrow"))
                .role("region")
                .label("The arrow")
                .child(words(
                    format!("Arrow {} of {count}{sided}", index + 1),
                    Type::Small,
                    t.text_tertiary,
                ))
                .child(words(c.message.text.clone(), Type::Name, t.text_primary).wrap())
                .child(words(route, Type::Small, t.text_secondary))
        }
        None => words(
            "No arrow in this diagram is tied to a stop.",
            Type::Body,
            t.text_tertiary,
        ),
    };
    let not_shown = (!bundle.not_shown.is_empty())
        .then(|| keys::not_shown((None, &format!("{prefix}.map.not-shown")), bundle, None, t));
    let sides = frames::has_sides(bundle)
        .then(|| side_switch(&format!("{prefix}.map.side"), tile, reading.side, t));
    let diagrams = Stack::apart()
        .children(sides)
        .children(diagrams)
        .children(not_shown);
    let map = |pane: Pane| pane.build(t).role("region").label("Map");
    let widest = bundle
        .flows
        .iter()
        .filter(|f| f.drawn)
        .map(diagram::width)
        .fold(0.0, f32::max);
    let width = rune::memo::layout(prefix).map_or(0.0, |r| r[2]);
    let step = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(Bar::new(format!("{prefix}.map.where")).lead(arrow).build(t))
        .child(document);
    let beside = width * DIAGRAM_SHARE;
    if beside - Pane::SIDES >= widest {
        row()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(map(
                Pane::new(format!("{prefix}.map"), diagrams).width(beside)
            ))
            .child(step)
    } else {
        col()
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .child(map(Pane::new(format!("{prefix}.map"), diagrams)
                .above(width.max(320.0) * 0.6)
                .ruled()))
            .child(step)
    }
}

fn participant(flow: &ReviewFlow, id: &str) -> String {
    let label = flow
        .participants
        .iter()
        .find(|p| p.id == id)
        .map_or(id, |p| p.label.as_str());
    let lower = label.to_ascii_lowercase();
    let end = lower.find("<br").unwrap_or(label.len());
    label[..end].trim().to_owned()
}

pub(crate) fn open_send(state: &mut State, tx: &mut Tx) -> bool {
    let Some((tile, _)) = held(state) else {
        return false;
    };
    open_sheet(state, &tile, tx)
}

pub(crate) fn open_sheet(state: &mut State, tile: &str, tx: &mut Tx) -> bool {
    let reviewing = state
        .facts
        .tile_contents
        .tiles
        .iter()
        .any(|(k, c)| k.tile == tile && c.message.review.is_some());
    if !reviewing {
        return false;
    }
    if state.readings.reviews.composer.is_some() {
        tx.focus_and_reveal(marks::FIELD, false);
        return true;
    }
    if state.readings.reviews.editing.is_some() {
        tx.focus_and_reveal(edits::FIELD, false);
        return true;
    }
    let Some((uri, to)) = crate::markdown::sending::destination_of(state, tile) else {
        return false;
    };
    let marked = state.drafts.get(&uri).is_some_and(|d| !d.marks.is_empty());
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.to_owned())
        .or_default();
    let verdict = review.verdict.unwrap_or(if marked {
        marks::Verdict::RequestChanges
    } else {
        marks::Verdict::Approve
    });
    review.sending = Some((verdict, to));
    state.readings.revision += 1;
    true
}

pub(crate) fn sent(state: &mut State, tile: &str) {
    if let Some(review) = state.readings.reviews.tiles.get_mut(tile) {
        review.sending = None;
        review.verdict = None;
    }
    state.readings.revision += 1;
}

fn held(
    state: &State,
) -> Option<(
    String,
    std::sync::Arc<attn_protocol::DesktopTileContentMessage>,
)> {
    let holder = state.window.keyboard.as_ref()?;
    let key = attn_client::TileKey {
        desktop: holder.desktop.clone(),
        tile: holder.pane.clone(),
    };
    let content = state.facts.tile_contents.get(&key)?;
    content.message.review.as_ref()?;
    Some((holder.pane.clone(), content.message.clone()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Motion {
    Down,
    Up,
    Left,
    Right,
    SidewaysLeft,
    SidewaysRight,
    HalfPageDown,
    HalfPageUp,
    PageDown,
    PageUp,
    Top,
    Bottom,
    VisualLine,
}

impl Motion {
    fn of(ev: &KeyEvent, step: vim::Step) -> Option<Motion> {
        if let vim::Step::Command(command) = step {
            return Some(match command {
                Command::LineDown => Motion::Down,
                Command::LineUp => Motion::Up,
                Command::Left | Command::PrevSection => Motion::Left,
                Command::Right | Command::NextSection => Motion::Right,
                Command::ShiftLeft => Motion::SidewaysLeft,
                Command::ShiftRight => Motion::SidewaysRight,
                Command::HalfPageDown => Motion::HalfPageDown,
                Command::HalfPageUp => Motion::HalfPageUp,
                Command::Top => Motion::Top,
                Command::Bottom => Motion::Bottom,
                Command::VisualLine => Motion::VisualLine,
                _ => return None,
            });
        }
        if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt {
            return None;
        }
        Some(match ev.key {
            Key::Down => Motion::Down,
            Key::Up => Motion::Up,
            Key::Left if ev.mods.shift => Motion::SidewaysLeft,
            Key::Right if ev.mods.shift => Motion::SidewaysRight,
            Key::Left => Motion::Left,
            Key::Right => Motion::Right,
            Key::PageDown => Motion::PageDown,
            Key::PageUp => Motion::PageUp,
            Key::Home => Motion::Top,
            Key::End => Motion::Bottom,
            _ => return None,
        })
    }
}

fn shift_selects(ev: &KeyEvent) -> bool {
    ev.mods.shift && matches!(ev.key, Key::Up | Key::Down)
}

pub(crate) fn surface_mode(state: &State) -> Option<bool> {
    let (tile, message) = held(state)?;
    message.review.as_ref()?;
    let overlay = state
        .readings
        .reviews
        .tiles
        .get(&tile)
        .is_some_and(|review| {
            review.sending.is_some() || review.nav.picking.is_some() || review.nav.panel.is_some()
        });
    Some(overlay)
}

pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused().is_some() {
        return false;
    }
    let Some((tile, message)) = held(state) else {
        return false;
    };
    let Some(bundle) = message.review.as_ref() else {
        return false;
    };
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.clone())
        .or_default();
    let reads_labels = review.sending.is_some() || review.nav.picking.is_some();
    let step = if reads_labels {
        vim::Step::None
    } else {
        vim::step(&mut state.window.ephemeral.vim_prefix, &tile, ev, tx)
    };
    if step == vim::Step::Pending {
        return true;
    }
    let scoped = if reads_labels || step != vim::Step::None {
        None
    } else {
        state
            .keymap
            .scoped_command(crate::keymap::CommandScope::Review, ev, tx)
    };
    let back_key = scoped == Some(crate::keymap::ScopedCommand::ReviewBack);
    let chord = ev.mods.cmd || ev.mods.ctrl || ev.mods.alt;
    let motion = Motion::of(ev, step);
    if chord && !back_key && motion.is_none() {
        return false;
    }
    let reading = Reading::new(&tile, &message.content, bundle, review);
    let cursor = reading.cursor(review);
    let typed = match &ev.key {
        Key::Text(typed) => typed.as_str(),
        _ => "",
    };
    if let Some((verdict, to)) = review.sending.clone() {
        let picked = marks::Verdict::of_key(typed);
        match ev.key {
            Key::Escape => review.sending = None,
            Key::Enter => send_review(state, &tile, &message, (verdict, to), tx),
            _ if let Some(picked) = picked => pick_verdict(review, picked),
            _ => {}
        }
        state.readings.revision += 1;
        return true;
    }
    if let Some(done) = nav_key(
        state,
        &tile,
        &message,
        &reading,
        (ev, typed),
        (step, motion),
        tx,
    ) {
        state.readings.revision += 1;
        return done;
    }
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.clone())
        .or_default();
    if back_key {
        let went = go_back(review, reading.frame == Frame::Walkthrough);
        state.readings.revision += 1;
        return went;
    }
    if reading.frame == Frame::Walkthrough && !review.help && typed != "?" {
        let stage = reading.stage.map(|(s, _)| s);
        match (motion, &ev.key) {
            (Some(Motion::Right | Motion::Left), _) => {
                let Some(at) = stage else { return true };
                let next = if motion == Some(Motion::Right) {
                    (at + 1).min(bundle.stops.len().saturating_sub(1))
                } else {
                    at.saturating_sub(1)
                };
                let to = (next != at).then_some(Move::Stage(next, None));
                apply(state, &tile, &message, &reading.parts, None, to, tx);
                return true;
            }
            (_, Key::Text(t)) if t == "z" => {
                review.filled = !review.filled;
                state.readings.revision += 1;
                return true;
            }
            (_, Key::Escape) if review.files.len() > 1 => {
                review.files.truncate(1);
                state.readings.revision += 1;
                return true;
            }
            (_, Key::Escape) if review.files.last().is_none_or(|f| f.select_from.is_none()) => {
                return false;
            }
            (Some(_), _) | (_, Key::Escape) => {
                let handled = file_key(review, &prefix(&tile), motion, ev, tx);
                state.readings.revision += 1;
                return handled;
            }
            _ => {}
        }
    }
    let viewing = !review.files.is_empty() && reading.frame != Frame::Walkthrough;
    if viewing && !review.help && typed != "?" && file_key(review, &prefix(&tile), motion, ev, tx) {
        state.readings.revision += 1;
        return true;
    }
    let extends = shift_selects(ev) || review.select_from.is_some();
    let to = match (&ev.key, typed) {
        (_, "?") => {
            review.help = !review.help;
            None
        }
        (Key::Escape, _) if review.help => {
            review.help = false;
            None
        }
        _ if review.help && motion.is_some_and(keys::scrolls_sheet) => {
            keys::scroll_sheet(&prefix(&tile), motion.unwrap_or(Motion::Top), tx);
            return true;
        }
        (Key::Escape, _) if review.select_from.is_some() => {
            review.select_from = None;
            None
        }
        _ if motion == Some(Motion::VisualLine) => {
            review.select_from = match review.select_from.take() {
                Some(_) => None,
                None => cursor.map(|i| reading.places[i].spot.clone()),
            };
            None
        }
        (_, "1" | "2" | "3") => {
            let Some((frame, _, _)) = Frame::ALL.iter().find(|(_, key, _)| *key == typed) else {
                return false;
            };
            to_frame(review, &reading, cursor, *frame)
        }
        (_, "b") if frames::has_sides(bundle) => {
            switch_side(review, &reading, cursor);
            Some(Move::Shown)
        }
        _ if let Some(line) = motion.and_then(|m| line_motion(&reading, cursor, m)) => {
            Some(Move::Line(line, extends))
        }
        _ if matches!(motion, Some(Motion::Right | Motion::Left))
            && reading.frame == Frame::Map =>
        {
            let (index, count) = reading.map.unwrap_or((0, 0));
            let next = if motion == Some(Motion::Right) {
                (index + 1).min(count.saturating_sub(1))
            } else {
                index.saturating_sub(1)
            };
            let list = frames::map_stops(bundle, reading.side);
            review.map = frames::map_place(bundle, &list, next);
            review.cursor = None;
            Some(Move::Arrow)
        }
        _ if motion == Some(Motion::Right) => Some(Move::Stop(next_stop(&reading, cursor, true))),
        _ if motion == Some(Motion::Left) => Some(Move::Stop(next_stop(&reading, cursor, false))),
        (Key::Enter, _) if cursor.is_some_and(|i| reading.places[i].spot == Spot::Facts) => {
            cursor.and_then(|i| open_place(review, &reading, i, false))
        }
        (Key::Enter, _) | (_, "z") if !viewing => {
            let fill = typed == "z";
            let folder = cursor.is_some_and(
                |i| matches!(&reading.places[i].spot, Spot::NotShown(p) if p.ends_with('/')),
            );
            match cursor.and_then(|i| open_place(review, &reading, i, fill)) {
                Some(to) => Some(to),
                None if ev.key == Key::Enter || folder => None,
                None => return false,
            }
        }
        (_, "/") => Some(Move::Search(String::new())),
        (_, "i" | "c" | "a") if viewing && reads_outside(review) => {
            let path = review
                .files
                .last()
                .map(|f| f.target.path.clone())
                .unwrap_or_default();
            state.window.notify(
                format!("{path} is outside the repository, so it takes no edits or notes."),
                tx,
            );
            return true;
        }
        (_, "o") if !viewing => match editable_document(&message, &reading, cursor) {
            Some(path) => Some(Move::Editor(path)),
            None => return false,
        },
        (_, "i") => Some(Move::Edit),
        (_, "u") => Some(Move::Undo),
        (_, "c" | "a") => Some(Move::Mark(if typed == "a" {
            marks::Kind::Question
        } else {
            marks::Kind::Note
        })),
        (_, "e") if !viewing => {
            let Some(stop) = cursor.and_then(|i| reading.places[i].stop) else {
                return true;
            };
            let s = &bundle.stops[stop];
            let extra = review
                .expansions
                .get(&(s.path.clone(), s.from))
                .map_or(0, |e| e.extra);
            Some(Move::Expand(stop, extra + MORE_LINES))
        }
        _ => return false,
    };
    apply(
        state,
        &tile,
        &message,
        &reading.parts,
        Some(&reading),
        to,
        tx,
    );
    true
}

fn line_motion(reading: &Reading, cursor: Option<usize>, motion: Motion) -> Option<usize> {
    let last = reading.places.len().saturating_sub(1);
    Some(match motion {
        Motion::Down => cursor.map_or(0, |i| i + 1),
        Motion::Up => cursor.map_or(0, |i| i.saturating_sub(1)),
        Motion::HalfPageDown => half_page(reading, cursor.unwrap_or(0), true),
        Motion::HalfPageUp => half_page(reading, cursor.unwrap_or(0), false),
        Motion::Top => 0,
        Motion::Bottom => last,
        _ => return None,
    })
}

fn half_page(reading: &Reading, at: usize, forward: bool) -> usize {
    let mut rows_left = file::PAGE_ROWS / 2;
    let mut i = at;
    while rows_left > 0 {
        let next = if forward { i + 1 } else { i.wrapping_sub(1) };
        let Some(place) = reading.places.get(next) else {
            break;
        };
        rows_left = rows_left.saturating_sub(place.rows.1.saturating_sub(place.rows.0) + 1);
        i = next;
    }
    i
}

impl Review {
    fn end_selection(&mut self) {
        self.select_from = None;
        if let Some(open) = self.files.last_mut() {
            open.select_from = None;
        }
    }
}

fn open_place(review: &mut Review, reading: &Reading, at: usize, fill: bool) -> Option<Move> {
    match &reading.places[at].spot {
        Spot::Facts if !fill => {
            review.files_shown = !review.files_shown;
            None
        }
        Spot::NotShown(folder) if folder.ends_with('/') => {
            (!fill).then(|| Move::Search(folder.clone()))
        }
        _ => target_of(reading, at).map(|target| Move::Open(target, fill)),
    }
}

fn to_frame(
    review: &mut Review,
    reading: &Reading,
    cursor: Option<usize>,
    frame: Frame,
) -> Option<Move> {
    if frame == reading.frame || !frames::offered(reading.bundle, &BUILT).contains(&frame) {
        return None;
    }
    Some(match switch_frame(review, reading, cursor, frame) {
        Some((stop, line)) => Move::Stage(stop, line),
        None => Move::Shown,
    })
}

fn apply(
    state: &mut State,
    tile: &str,
    message: &std::sync::Arc<attn_protocol::DesktopTileContentMessage>,
    parts: &[Part],
    reading: Option<&Reading>,
    to: Option<Move>,
    tx: &mut Tx,
) {
    let Some(bundle) = message.review.as_ref() else {
        return;
    };
    let moves = matches!(
        to,
        Some(Move::Line(..) | Move::Stop(_) | Move::Arrow | Move::Shown | Move::Stage(..))
    );
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.to_owned())
        .or_default();
    match to {
        Some(Move::Line(i, selecting)) => {
            let Some(reading) = reading.filter(|r| !r.places.is_empty()) else {
                return;
            };
            let i = i.min(reading.places.len() - 1);
            let cursor = reading.cursor(review);
            review.select_from = match (selecting, review.select_from.take()) {
                (false, _) => None,
                (true, Some(from)) => Some(from),
                (true, None) => cursor.map(|c| reading.places[c].spot.clone()),
            };
            let place = &reading.places[i];
            review.cursor = Some(place.spot.clone());
            review.at = i;
            tx.scroll_into_view(place.key.clone());
        }
        Some(Move::Stop(Some(i))) => {
            let Some(reading) = reading else { return };
            let place = &reading.places[i];
            review.cursor = Some(place.spot.clone());
            review.at = i;
            show_lead_in(tile, reading, place, tx);
        }
        Some(Move::Arrow | Move::Shown) => {
            let arrow = matches!(to, Some(Move::Arrow));
            show_moved(review, tile, &message.content, bundle, arrow, tx);
        }
        Some(Move::Open(target, fill)) => {
            open_file(state, tile, source_of(message), target, fill, tx);
        }
        Some(Move::Edit) => {
            let Some(reading) = reading else { return };
            let cursor = reading.cursor(review);
            match edit_target(state, tile, bundle, reading, cursor) {
                Ok(EditAt { path, at, doc_line }) => {
                    let uri = drafts_uri(message);
                    edits::begin(
                        state,
                        tile,
                        source_of(message),
                        &path,
                        at,
                        doc_line,
                        uri,
                        tx,
                    );
                }
                Err(why) => state.window.notify(why.to_owned(), tx),
            }
        }
        Some(Move::Editor(path)) => open_in_editor(state, tile, path, tx),
        Some(Move::Undo) => {
            let Some(reading) = reading else { return };
            let cursor = reading.cursor(review);
            if let Some(mark) = edit_under(state, tile, message, bundle, reading, cursor) {
                let uri = drafts_uri(message);
                edits::undo(state, (tile.to_owned(), source_of(message), uri), mark, tx);
            }
        }
        Some(Move::Mark(kind)) => {
            let Some(reading) = reading else { return };
            let cursor = reading.cursor(review);
            if let Some(anchor) = mark_target(state, tile, bundle, reading, cursor)
                && let Some((uri, to)) = crate::markdown::sending::destination_of(state, tile)
            {
                if kind == marks::Kind::Question && to.is_none() {
                    state.window.notify(
                        "No session takes a question: bind the document to a session first."
                            .to_owned(),
                        tx,
                    );
                    state.readings.revision += 1;
                    return;
                }
                marks::compose(
                    state,
                    marks::Composer {
                        tile: tile.to_owned(),
                        kind,
                        anchor,
                        uri,
                        to,
                    },
                    tx,
                );
            }
        }
        Some(Move::Search(query)) => {
            search::open(state, tile, source_of(message), &query, tx);
        }
        Some(Move::Stage(stop, line)) => {
            show_stage(state, tile, source_of(message), bundle, stop, line, tx);
            if let Some(at) = parts.iter().position(|p| *p == Part::Stop(stop)) {
                tx.scroll_into_view(format!("{}.part.{at}", prefix(tile)));
            }
        }
        Some(Move::Expand(stop, extra)) => {
            expand(
                state,
                tile,
                source_of(message),
                &bundle.stops[stop],
                extra,
                tx,
            );
        }
        _ => {}
    }
    if moves && let Some(review) = state.readings.reviews.tiles.get_mut(tile) {
        review.edited = None;
    }
    state.readings.revision += 1;
}

fn pressed(
    tile: &str,
    act: impl Fn(&mut State, &str, &std::sync::Arc<attn_protocol::DesktopTileContentMessage>, &mut Tx)
    + 'static,
) -> impl Fn(&mut State, &mut Tx) + 'static {
    let tile = tile.to_owned();
    move |state: &mut State, tx: &mut Tx| {
        let Some((held, message)) = held(state).filter(|(held, _)| *held == tile) else {
            return;
        };
        act(state, &held, &message, tx);
    }
}

pub(crate) fn place_press(el: El, tile: &str, key: String) -> El {
    el.on_press(press_place(tile, key, false))
}

/// [`place_press`] for an element that holds prose, where a press on a mark opens what it marks.
pub(crate) fn prose_press(
    el: El,
    tile: &str,
    key: String,
    document: &crate::markdown::Document,
) -> El {
    let place = press_place(tile, key, false);
    el.on_press(document.references().or_mark(place))
}

pub(crate) fn file_press(el: El, tile: &str, key: String) -> El {
    el.on_press(press_place(tile, key, true))
}

fn press_place(tile: &str, key: String, opens: bool) -> impl Fn(&mut State, &mut Tx) + 'static {
    pressed(tile, move |state, tile, message, tx| {
        let Some(bundle) = message.review.as_ref() else {
            return;
        };
        let review = state
            .readings
            .reviews
            .tiles
            .entry(tile.to_owned())
            .or_default();
        let reading = Reading::new(tile, &message.content, bundle, review);
        let Some(at) = reading.places.iter().position(|p| p.key == key) else {
            return;
        };
        let acts = opens
            || matches!(
                reading.places[at].spot,
                Spot::Facts | Spot::File(_) | Spot::NotShown(_)
            );
        let to = acts
            .then(|| open_place(review, &reading, at, false))
            .flatten();
        let parts = &reading.parts;
        let to_line = Some(Move::Line(at, false));
        apply(state, tile, message, parts, Some(&reading), to_line, tx);
        apply(state, tile, message, parts, Some(&reading), to, tx);
    })
}

pub(crate) fn frame_press(el: El, tile: &str, frame: Frame) -> El {
    el.on_press(pressed(tile, move |state, tile, message, tx| {
        let Some(bundle) = message.review.as_ref() else {
            return;
        };
        let review = state
            .readings
            .reviews
            .tiles
            .entry(tile.to_owned())
            .or_default();
        let reading = Reading::new(tile, &message.content, bundle, review);
        let cursor = reading.cursor(review);
        let to = to_frame(review, &reading, cursor, frame);
        apply(state, tile, message, &reading.parts, Some(&reading), to, tx);
    }))
}

pub(crate) fn file_row_press(el: El, tile: &str, id: u64, row: usize) -> El {
    el.on_press(pressed(tile, move |state, tile, _, tx| {
        let Some(review) = state.readings.reviews.tiles.get_mut(tile) else {
            return;
        };
        let Some(open) = review.files.iter_mut().find(|f| f.id == id) else {
            return;
        };
        open.put_cursor(row, false, &prefix(tile), tx);
        state.readings.revision += 1;
    }))
}

pub(crate) fn verdict_press(el: El, tile: &str, verdict: marks::Verdict) -> El {
    el.on_press(pressed(tile, move |state, tile, _, _| {
        if let Some(review) = state.readings.reviews.tiles.get_mut(tile) {
            pick_verdict(review, verdict);
        }
        state.readings.revision += 1;
    }))
}

pub(crate) fn send_press(el: El, tile: &str) -> El {
    el.on_press(pressed(tile, move |state, tile, message, tx| {
        let sending = state
            .readings
            .reviews
            .tiles
            .get(tile)
            .and_then(|r| r.sending.clone());
        if let Some(sending) = sending {
            send_review(state, tile, message, sending, tx);
        }
        state.readings.revision += 1;
    }))
}

fn send_review(
    state: &mut State,
    tile: &str,
    message: &attn_protocol::DesktopTileContentMessage,
    (verdict, to): (marks::Verdict, Option<crate::markdown::drafts::To>),
    tx: &mut Tx,
) {
    let (Some(to), Some(bundle)) = (to, message.review.as_ref()) else {
        return;
    };
    let moved = moved_marks(state, tile, message, bundle);
    let uri = drafts_uri(message);
    marks::send(state, (tile, &uri), to, verdict, moved, tx);
}

fn pick_verdict(review: &mut Review, verdict: marks::Verdict) {
    if let Some((picked, _)) = review.sending.as_mut() {
        *picked = verdict;
        review.verdict = Some(verdict);
    }
}

pub(crate) fn file_view_press(el: El, tile: &str, stage: bool, close: bool) -> El {
    el.on_press(pressed(tile, move |state, tile, _, _| {
        let Some(review) = state.readings.reviews.tiles.get_mut(tile) else {
            return;
        };
        if close {
            close_files(review);
        } else {
            go_back(review, stage);
        }
        state.readings.revision += 1;
    }))
}

fn go_back(review: &mut Review, stage: bool) -> bool {
    if stage && review.files.len() <= 1 {
        return false;
    }
    if review.files.pop().is_none() {
        return false;
    }
    if review.files.is_empty() {
        review.filled = false;
    }
    true
}

fn show_moved(
    review: &mut Review,
    tile: &str,
    source: &str,
    bundle: &ReviewBundle,
    arrow: bool,
    tx: &mut Tx,
) {
    let after = Reading::new(tile, source, bundle, review);
    if let Some(i) = after.cursor(review) {
        let place = &after.places[i];
        review.cursor = Some(place.spot.clone());
        review.at = i;
        if arrow || after.frame == Frame::Map {
            show_lead_in(tile, &after, place, tx);
            if let Some(key) = map_arrow_key(tile, &after) {
                tx.scroll_into_view(key);
            }
        } else {
            tx.scroll_center(place.key.clone());
        }
    }
}

fn pick_side(state: &mut State, tile: &str, side: Side, tx: &mut Tx) {
    let Some(message) = state
        .facts
        .tile_contents
        .tiles
        .iter()
        .find(|(k, _)| k.tile == tile)
        .map(|(_, c)| c.message.clone())
    else {
        return;
    };
    let Some(bundle) = message.review.as_ref() else {
        return;
    };
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.to_owned())
        .or_default();
    let reading = Reading::new(tile, &message.content, bundle, review);
    if reading.side == side {
        return;
    }
    let cursor = reading.cursor(review);
    switch_side(review, &reading, cursor);
    show_moved(review, tile, &message.content, bundle, false, tx);
    state.readings.revision += 1;
}

enum Move {
    Line(usize, bool),
    Stop(Option<usize>),
    Arrow,
    Shown,
    Open(file::Target, bool),
    Expand(usize, usize),
    Stage(usize, Option<i64>),
    Search(String),
    Mark(marks::Kind),
    Edit,
    Undo,
    Editor(String),
}

fn editable_document(
    message: &attn_protocol::DesktopTileContentMessage,
    reading: &Reading,
    cursor: Option<usize>,
) -> Option<String> {
    if source_of(message).0.is_some() {
        return None;
    }
    let stop = reading.places[cursor?].stop?;
    let path = &reading.bundle.stops[stop].path;
    blocks::is_document(path).then(|| path.clone())
}

pub(crate) fn open_in_editor(state: &mut State, tile: &str, path: String, tx: &mut Tx) {
    let Some(content) = state
        .facts
        .tile_contents
        .tiles
        .iter()
        .find(|(k, c)| k.tile == tile && c.message.review.is_some())
        .map(|(_, c)| c.message.clone())
    else {
        return;
    };
    if source_of(&content).0.is_some() {
        return;
    }
    let bundle = content.review.as_ref().expect("filtered on a review");
    let params = crate::notebook::Params {
        root: Some(bundle.repository.clone()),
        path: Some(path),
        ..Default::default()
    };
    crate::notebook::open_tile_at(state, params, tx);
}

fn reads_outside(review: &Review) -> bool {
    review.files.last().is_some_and(|f| f.target.outside)
}

fn in_repository(bundle: &ReviewBundle, path: &str) -> String {
    if bundle.repository.is_empty() {
        return String::new();
    }
    format!("{}/{path}", bundle.repository.trim_end_matches('/'))
}

pub(crate) fn documents(
    reviews: &Reviews,
    tile: &str,
    bundle: &ReviewBundle,
) -> Vec<(String, String)> {
    let expansions = reviews.tiles.get(tile).map(|r| &r.expansions);
    bundle
        .stops
        .iter()
        .filter(|s| blocks::is_document(&s.path))
        .map(|s| {
            let rows = expansions
                .and_then(|e| e.get(&(s.path.clone(), s.from)))
                .map_or(&s.rows[..], |e| &e.rows[..]);
            let text = rows
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (in_repository(bundle, &s.path), text)
        })
        .collect()
}

fn map_arrow_key(tile: &str, reading: &Reading) -> Option<String> {
    let (index, _) = reading.map?;
    let list = frames::map_stops(reading.bundle, reading.side);
    let current = list.get(index)?;
    let flow = reading
        .bundle
        .flows
        .iter()
        .position(|f| std::ptr::eq(f, current.flow))?;
    Some(format!(
        "{}.map.{flow}.message.{}",
        prefix(tile),
        current.message.line
    ))
}

fn show_lead_in(tile: &str, reading: &Reading, place: &Place, tx: &mut Tx) {
    let lead = lead_in(reading, place.part);
    if let Some(last) = reading.places.last() {
        tx.scroll_into_view(last.key.clone());
    }
    tx.scroll_into_view(format!("{}.part.{lead}", prefix(tile)));
    tx.scroll_into_view(place.key.clone());
}

fn switch_frame(
    review: &mut Review,
    reading: &Reading,
    cursor: Option<usize>,
    frame: Frame,
) -> Option<(usize, Option<i64>)> {
    let here = reading.place(cursor);
    review.frame = Some(frame);
    review.files.clear();
    review.filled = false;
    if frame == Frame::Walkthrough {
        return Some(here.unwrap_or((0, None)));
    }
    if frame != Frame::Map {
        if let Some((stop, line)) = here {
            review.cursor = stop_spot(reading, stop, line);
        }
        return None;
    }
    let bundle = reading.bundle;
    let find = |side: Side| {
        let list = frames::map_stops(bundle, side);
        let index = here.and_then(|(stop, _)| list.iter().position(|m| m.stop == stop));
        (list, index)
    };
    let (mut list, mut index) = find(review.side);
    if index.is_none() && here.is_some() && frames::has_sides(bundle) {
        let (other, at) = find(review.side.other());
        if at.is_some() {
            review.side = review.side.other();
            (list, index) = (other, at);
        }
    }
    review.map = frames::map_place(bundle, &list, index.unwrap_or(0));
    review.cursor = match (index, here) {
        (Some(_), Some((stop, line))) => stop_spot(reading, stop, line),
        _ => None,
    };
    None
}

fn switch_side(review: &mut Review, reading: &Reading, cursor: Option<usize>) {
    let bundle = reading.bundle;
    let next = review.side.other();
    review.side = next;
    if reading.frame == Frame::Map {
        let (index, _) = reading.map.unwrap_or((0, 0));
        let was = frames::map_stops(bundle, reading.side)
            .get(index)
            .map(|m| m.stop);
        let list = frames::map_stops(bundle, next);
        let same = list.iter().position(|m| Some(m.stop) == was).unwrap_or(0);
        review.map = frames::map_place(bundle, &list, same);
        review.cursor = None;
        return;
    }
    let Some(at) = cursor.filter(|&i| reading.places[i].arrow.is_some()) else {
        return;
    };
    let stop = reading.places[at].arrow;
    let after = Reading::new("", reading.source, bundle, review);
    let arrows: Vec<&Place> = after.places.iter().filter(|p| p.arrow.is_some()).collect();
    let target = arrows
        .iter()
        .find(|p| p.arrow == stop)
        .or(arrows.first())
        .map(|p| p.spot.clone());
    match target {
        Some(spot) => review.cursor = Some(spot),
        None => {
            let before = reading.places[..at]
                .iter()
                .rev()
                .find(|p| p.arrow.is_none())
                .map(|p| p.spot.clone());
            review.cursor = before;
        }
    }
}

fn stop_spot(reading: &Reading, stop: usize, line: Option<i64>) -> Option<Spot> {
    let rows = reading.rows_of(stop);
    let row = line
        .and_then(|l| rows.iter().find(|r| r.now == Some(l)))
        .or(rows.first())?;
    Some(row_spot(&reading.bundle.stops[stop].path, row))
}

fn next_stop(reading: &Reading, cursor: Option<usize>, forward: bool) -> Option<usize> {
    let places = &reading.places;
    let here = cursor.and_then(|i| places[i].stop);
    let starts = places
        .iter()
        .enumerate()
        .filter(|(i, p)| p.stop.is_some() && (*i == 0 || places[i - 1].stop != p.stop))
        .map(|(i, _)| i);
    match (cursor, forward) {
        (None, true) => starts.into_iter().next(),
        (None, false) => None,
        (Some(at), true) => starts
            .into_iter()
            .find(|&i| i > at && places[i].stop != here),
        (Some(at), false) => starts
            .collect::<Vec<_>>()
            .into_iter()
            .rfind(|&i| i < at && places[i].stop != here),
    }
}

fn lead_in(reading: &Reading, at: usize) -> usize {
    let mut start = at;
    for i in (0..at).rev() {
        let part = &reading.parts[i];
        if matches!(part, Part::Stop(_)) || !reading.shows(i) {
            break;
        }
        start = i;
        if part.opens_step() {
            break;
        }
    }
    start
}

fn bundle_of<'a>(state: &'a State, tile: &str) -> Option<&'a ReviewBundle> {
    state
        .facts
        .tile_contents
        .tiles
        .iter()
        .find(|(key, _)| key.tile == tile)?
        .1
        .message
        .review
        .as_ref()
}

fn open_found(
    state: &mut State,
    tile: &str,
    source: (Option<String>, String),
    target: file::Target,
    tx: &mut Tx,
) {
    open_file(state, tile, source, target, false, tx);
    state.readings.revision += 1;
}

fn selected_rows(
    reading: &Reading,
    review: &Review,
    cursor: usize,
) -> Option<(usize, usize, usize)> {
    let stop = reading.places[cursor].stop?;
    let (a, b) = selected_places(reading, review, cursor)?;
    Some((stop, reading.places[a].rows.0, reading.places[b].rows.1))
}

fn selected_places(reading: &Reading, review: &Review, cursor: usize) -> Option<(usize, usize)> {
    let stop = reading.places[cursor].stop?;
    let from = review
        .select_from
        .as_ref()
        .and_then(|spot| {
            reading
                .places
                .iter()
                .enumerate()
                .filter(|(_, p)| &p.spot == spot && p.stop == Some(stop))
                .map(|(i, _)| i)
                .min_by_key(|i| i.abs_diff(cursor))
        })
        .unwrap_or(cursor);
    Some((from.min(cursor), from.max(cursor)))
}

fn mark_target(
    state: &State,
    tile: &str,
    bundle: &ReviewBundle,
    reading: &Reading,
    cursor: Option<usize>,
) -> Option<attn_protocol::MarkdownAnnotationAnchor> {
    let review = state.readings.reviews.tiles.get(tile)?;
    if let Some(Part::Prose { source, .. }) = cursor
        .filter(|_| review.files.is_empty() && reading.frame != Frame::Walkthrough)
        .map(|at| &reading.parts[reading.places[at].part])
    {
        return prose_anchor(state, tile, reading.source, source.start);
    }
    let doc_line = |path: &str, head: Option<i64>| {
        let stops: Vec<_> = bundle.stops.iter().filter(|s| s.path == path).collect();
        stops
            .iter()
            .find(|s| head.is_some_and(|h| h >= s.from && h <= s.to))
            .or(stops.first())
            .map_or(reading.source.lines().count() as i64 + 1, |s| {
                s.heading_line
            })
    };
    let viewing = !review.files.is_empty() && reading.frame != Frame::Walkthrough;
    if viewing || reading.frame == Frame::Walkthrough {
        let open = review.files.last()?;
        let rows = open.rows.as_deref()?;
        let (from, to) = open.selected();
        let picked = &rows[from..=to.min(rows.len().checked_sub(1)?)];
        let head = picked.iter().find_map(|r| r.head);
        return marks::anchor(
            &open.target.path,
            picked,
            &rows[to + 1..],
            doc_line(&open.target.path, head),
        );
    }
    let (stop, from, to) = selected_rows(reading, review, cursor?)?;
    let rows = reading.rows_of(stop);
    let s = &bundle.stops[stop];
    marks::anchor(&s.path, &rows[from..=to], &rows[to + 1..], s.heading_line)
}

fn prose_anchor(
    state: &State,
    tile: &str,
    source: &str,
    start: usize,
) -> Option<attn_protocol::MarkdownAnnotationAnchor> {
    let (uri, _) = crate::markdown::sending::destination_of(state, tile)?;
    let passages = state.drafts.get(&uri)?.passages.as_ref()?.1.clone();
    let line = source[..start].matches('\n').count() as i64 + 1;
    passages.anchor_of_block(line)
}

fn placements<'m>(
    review: &Review,
    bundle: &ReviewBundle,
    draft: &'m [attn_protocol::MarkdownAnnotation],
) -> Vec<(&'m attn_protocol::MarkdownAnnotation, String, marks::Placed)> {
    draft
        .iter()
        .filter(|m| matches!(m.r#type.as_str(), "comment" | "question" | "edit"))
        .filter_map(|m| {
            let anchor = m.anchor.as_ref()?;
            let path = anchor.file.as_deref()?;
            let lists: Vec<marks::Rows> = review
                .files
                .iter()
                .filter(|f| f.target.path == path)
                .filter_map(|f| f.rows.as_deref())
                .map(|rows| marks::Rows { rows, covers: None })
                .chain(bundle.stops.iter().filter(|s| s.path == path).map(|s| {
                    match review.expansions.get(&(s.path.clone(), s.from)) {
                        Some(e) => marks::Rows {
                            rows: &e.rows,
                            covers: Some((s.from - e.extra as i64, s.to + e.extra as i64)),
                        },
                        None => marks::Rows {
                            rows: &s.rows,
                            covers: Some((s.from, s.to)),
                        },
                    }
                }))
                .collect();
            let placed = if m.r#type == "edit" {
                let stands = (
                    m.edit_after_head.unwrap_or(0),
                    m.edit_before_head.unwrap_or(0),
                );
                let now = m.edit_now.as_deref().unwrap_or_default();
                lists.iter().find_map(|r| {
                    match edits::place(r.rows, stands, now, r.covers.is_none()) {
                        edits::Stands::At(line) => Some(marks::Placed::Line(line)),
                        edits::Stands::Moved => Some(marks::Placed::Moved),
                        edits::Stands::Unknown => None,
                    }
                })?
            } else {
                marks::place(anchor, &lists)?
            };
            Some((m, path.to_owned(), placed))
        })
        .collect()
}

struct EditAt {
    path: String,
    at: (i64, Option<(i64, i64)>, bool),
    doc_line: i64,
}

fn edit_target(
    state: &State,
    tile: &str,
    bundle: &ReviewBundle,
    reading: &Reading,
    cursor: Option<usize>,
) -> Result<EditAt, &'static str> {
    const REMOVED: &str = "This line was removed. i edits the code as it is now.";
    const NOT_CODE: &str = "Put the cursor on a line of code or a document stop to edit it.";
    let review = state.readings.reviews.tiles.get(tile).ok_or(NOT_CODE)?;
    let doc_line = |path: &str| {
        bundle
            .stops
            .iter()
            .find(|s| s.path == path)
            .map_or(reading.source.lines().count() as i64 + 1, |s| {
                s.heading_line
            })
    };
    let viewing = !review.files.is_empty() && reading.frame != Frame::Walkthrough;
    if viewing || reading.frame == Frame::Walkthrough {
        let open = review.files.last().ok_or(NOT_CODE)?;
        let rows = open
            .rows
            .as_deref()
            .ok_or("The file is still being read.")?;
        let line = rows.get(open.cursor).ok_or(NOT_CODE)?.now.ok_or(REMOVED)?;
        let (a, b) = open.selected();
        let lines: Vec<i64> = rows[a..=b.min(rows.len() - 1)]
            .iter()
            .filter_map(|r| r.now)
            .collect();
        let selection = (open.select_from.is_some() && !lines.is_empty())
            .then(|| (lines[0], lines[lines.len() - 1]));
        return Ok(EditAt {
            path: open.target.path.clone(),
            at: (line, selection, false),
            doc_line: doc_line(&open.target.path),
        });
    }
    let (stop, from, to) =
        selected_rows(reading, review, cursor.ok_or(NOT_CODE)?).ok_or(NOT_CODE)?;
    let rows = reading.rows_of(stop);
    let s = &bundle.stops[stop];
    let at = cursor.ok_or(NOT_CODE)?;
    let line = match &reading.places[at].spot {
        Spot::Row { now, .. } => now.ok_or(REMOVED)?,
        _ => return Err(NOT_CODE),
    };
    let lines: Vec<i64> = rows[from..=to].iter().filter_map(|r| r.now).collect();
    let block = blocks::is_document(&s.path);
    let selection = ((block || review.select_from.is_some()) && !lines.is_empty())
        .then(|| (lines[0], lines[lines.len() - 1]));
    Ok(EditAt {
        path: s.path.clone(),
        at: (line, selection, block),
        doc_line: s.heading_line,
    })
}

fn edit_under(
    state: &State,
    tile: &str,
    message: &attn_protocol::DesktopTileContentMessage,
    bundle: &ReviewBundle,
    reading: &Reading,
    cursor: Option<usize>,
) -> Option<attn_protocol::MarkdownAnnotation> {
    let review = state.readings.reviews.tiles.get(tile)?;
    let (path, line) = match (review.files.last(), reading.frame) {
        (Some(open), _) => (open.target.path.clone(), open.line()?),
        (None, _) => match (&reading.places[cursor?].spot, reading.places[cursor?].stop) {
            (Spot::Row { now: Some(now), .. }, Some(stop)) => {
                (bundle.stops[stop].path.clone(), *now)
            }
            _ => return None,
        },
    };
    let draft = state.drafts.get(&drafts_uri(message))?;
    placements(review, bundle, &draft.marks)
        .into_iter()
        .filter(|(m, p, _)| m.r#type == "edit" && *p == path)
        .filter(|(m, _, at)| {
            let count = m
                .edit_now
                .as_deref()
                .unwrap_or_default()
                .split('\n')
                .count() as i64;
            matches!(at, marks::Placed::Line(last) if line <= *last && line > last - count)
        })
        .map(|(m, _, _)| m.clone())
        .collect::<Vec<_>>()
        .pop()
}

fn moved_marks(
    state: &State,
    tile: &str,
    message: &attn_protocol::DesktopTileContentMessage,
    bundle: &ReviewBundle,
) -> Vec<String> {
    let Some(review) = state.readings.reviews.tiles.get(tile) else {
        return Vec::new();
    };
    let uri = drafts_uri(message);
    let Some(draft) = state.drafts.get(&uri) else {
        return Vec::new();
    };
    placements(review, bundle, &draft.marks)
        .into_iter()
        .filter(|(_, _, p)| *p == marks::Placed::Moved)
        .map(|(m, _, _)| m.id.clone())
        .collect()
}

fn drafts_uri(message: &attn_protocol::DesktopTileContentMessage) -> String {
    crate::markdown::drafts::Source::File {
        path: message.path.clone(),
        host: message.host.clone().filter(|h| !h.is_empty()),
    }
    .uri()
}

fn reread(
    state: &mut State,
    tile: &str,
    source: (Option<String>, String),
    path: &str,
    tx: &mut Tx,
) {
    let Some(review) = state.readings.reviews.tiles.get(tile) else {
        return;
    };
    let open: Vec<u64> = review
        .files
        .iter()
        .filter(|f| f.target.path == path)
        .map(|f| f.id)
        .collect();
    for id in open {
        load(
            state,
            tile,
            source.clone(),
            (id, path.to_owned()),
            Land::Refresh,
            tx,
        );
    }
    state.readings.revision += 1;
}

fn land_edit(state: &mut State, tile: &str, path: &str, line: i64) {
    let Some(review) = state.readings.reviews.tiles.get_mut(tile) else {
        return;
    };
    match review.files.last_mut() {
        Some(open) if open.target.path == path => open.edited = Some(line),
        Some(_) => {}
        None => review.edited = Some((path.to_owned(), line)),
    }
}

#[derive(Clone, Copy)]
enum Land {
    Line(Option<i64>),
    Refresh,
}

fn nav_of<'a>(state: &'a mut State, tile: &str) -> Option<&'a mut nav::Nav> {
    state.readings.revision += 1;
    state.readings.reviews.nav_mut(tile)
}

pub(crate) fn open_answer_place(state: &mut State, tile: &str, i: usize, tx: &mut Tx) {
    let Some(location) = nav_of(state, tile)
        .and_then(|nav| nav.panel.take())
        .and_then(|panel| panel.locations.get(i).cloned())
    else {
        return;
    };
    follow_location(state, tile, &location, tx);
}

pub(crate) fn close_panel(state: &mut State, tile: &str) {
    if let Some(nav) = nav_of(state, tile) {
        nav.panel = None;
    }
}

pub(crate) fn take_offer(state: &mut State, tile: &str, tx: &mut Tx) {
    let Some((answer, _)) = nav_of(state, tile).and_then(|nav| nav.offer.take()) else {
        return;
    };
    if answer.kind == nav::Kind::Definition && answer.locations.len() == 1 {
        follow_location(state, tile, &answer.locations[0], tx);
    } else if let Some(nav) = nav_of(state, tile) {
        nav.panel = Some(answer);
    }
}

pub(crate) fn drop_offer(state: &mut State, tile: &str) {
    if let Some(nav) = nav_of(state, tile) {
        nav.offer = None;
    }
}

fn nav_key(
    state: &mut State,
    tile: &str,
    message: &std::sync::Arc<attn_protocol::DesktopTileContentMessage>,
    reading: &Reading,
    (ev, typed): (&KeyEvent, &str),
    (step, motion): (vim::Step, Option<Motion>),
    tx: &mut Tx,
) -> Option<bool> {
    let source = source_of(message);
    let review = state.readings.reviews.tiles.get_mut(tile)?;
    let printable = typed.chars().count() == 1 && !ev.mods.cmd && !ev.mods.ctrl && !ev.mods.alt;
    if review.nav.picking.is_some() {
        if ev.key == Key::Escape {
            review.nav.picking = None;
            return Some(true);
        }
        if !printable {
            review.nav.picking = None;
            return Some(true);
        }
        if let Some(asked) = nav::pick(&mut review.nav, typed) {
            let place = place_of(state, tile).unwrap_or_default();
            nav::ask(state, tile, source, asked, place, tx);
        }
        return Some(true);
    }
    if let Some(panel) = review.nav.panel.as_mut() {
        if ev.key == Key::Escape {
            close_panel(state, tile);
            return Some(true);
        }
        if nav::panel_key(tile, panel, motion, ev, tx) {
            let i = panel.cursor;
            open_answer_place(state, tile, i, tx);
        }
        return Some(true);
    }
    if review.nav.offer.is_some() {
        match ev.key {
            Key::Enter => {
                take_offer(state, tile, tx);
                return Some(true);
            }
            Key::Escape => {
                drop_offer(state, tile);
                return Some(true);
            }
            _ => {}
        }
    }
    if ev.key == Key::Escape && review.nav.asking.is_some() {
        review.nav.asking = None;
        review.nav.note = None;
        return Some(true);
    }
    if let Some(Some(nav::Note::Status(_) | nav::Note::Alert(_))) = Some(&review.nav.note) {
        review.nav.note = None;
    }
    let setup = match typed {
        "s" if printable => Some(setup::start as fn(&mut State, &str, &mut Tx) -> bool),
        "x" if printable => Some(setup::toggle_offer as fn(&mut State, &str, &mut Tx) -> bool),
        _ => None,
    };
    if let Some(act) = setup
        && act(state, tile, tx)
    {
        return Some(true);
    }
    let review = state.readings.reviews.tiles.get_mut(tile)?;
    let kind = nav::Kind::of_step(step)?;
    let line = nav_line(review, reading, tile);
    let review = state.readings.reviews.tiles.get_mut(tile)?;
    if let Some(asked) = nav::start(&mut review.nav, kind, line) {
        let place = place_of(state, tile).unwrap_or_default();
        nav::ask(state, tile, source, asked, place, tx);
    }
    Some(true)
}

fn nav_line(review: &Review, reading: &Reading, tile: &str) -> Result<nav::Line, &'static str> {
    const REMOVED: &str = "This line was removed; ask about the code as it is now.";
    const NOT_CODE: &str = "Put the cursor on a line of code to ask about it.";
    let prefix = prefix(tile);
    let viewing = !review.files.is_empty() && reading.frame != Frame::Walkthrough;
    if viewing || reading.frame == Frame::Walkthrough {
        let open = review.files.last().ok_or(NOT_CODE)?;
        let row = open
            .rows
            .as_deref()
            .and_then(|r| r.get(open.cursor))
            .ok_or(NOT_CODE)?;
        return Ok(nav::Line {
            path: open.target.path.clone(),
            line: row.now.ok_or(REMOVED)?,
            text: row.text.clone(),
            row: file::row_key(&prefix, open.cursor),
        });
    }
    let at = reading.cursor(review).ok_or(NOT_CODE)?;
    let place = &reading.places[at];
    let stop = place
        .stop
        .filter(|s| !blocks::is_document(&reading.bundle.stops[*s].path))
        .ok_or(NOT_CODE)?;
    let Spot::Row { old, now, .. } = &place.spot else {
        return Err(NOT_CODE);
    };
    let line = now.ok_or(REMOVED)?;
    let text = reading
        .rows_of(stop)
        .iter()
        .find(|r| r.old == *old && r.now == Some(line))
        .map(|r| r.text.clone())
        .unwrap_or_default();
    Ok(nav::Line {
        path: reading.bundle.stops[stop].path.clone(),
        line,
        text,
        row: place.key.clone(),
    })
}

fn place_of(state: &State, tile: &str) -> Option<String> {
    let review = state.readings.reviews.tiles.get(tile)?;
    let file = review
        .files
        .last()
        .map(|f| format!("{}:{}", f.target.path, f.cursor));
    Some(format!(
        "{:?}|{:?}|{:?}|{}",
        review.frame,
        review.cursor,
        file,
        review.files.len()
    ))
}

fn source_of_tile(state: &State, tile: &str) -> Option<(Option<String>, String)> {
    let content = state
        .facts
        .tile_contents
        .tiles
        .iter()
        .find(|(k, c)| k.tile == tile && c.message.review.is_some())?
        .1;
    Some(source_of(&content.message))
}

fn follow_location(
    state: &mut State,
    tile: &str,
    location: &attn_protocol::CodeNavLocation,
    tx: &mut Tx,
) {
    let Some(source) = source_of_tile(state, tile) else {
        return;
    };
    if let Some(review) = state.readings.reviews.tiles.get_mut(tile) {
        review.nav.panel = None;
    }
    let target = file::Target {
        path: location.path.clone(),
        line: Some(location.line),
        range: None,
        outside: location.outside,
    };
    open_file(state, tile, source, target, false, tx);
    state.readings.revision += 1;
}

fn source_of(message: &attn_protocol::DesktopTileContentMessage) -> (Option<String>, String) {
    (
        message.host.clone().filter(|h| !h.is_empty()),
        message.path.clone(),
    )
}

fn open_file(
    state: &mut State,
    tile: &str,
    source: (Option<String>, String),
    target: file::Target,
    fill: bool,
    tx: &mut Tx,
) {
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.to_owned())
        .or_default();
    review.next_file += 1;
    let id = review.next_file;
    let line = target.line;
    let path = target.path.clone();
    review.files.push(file::OpenFile {
        id,
        target,
        ..file::OpenFile::default()
    });
    if fill {
        review.filled = true;
    }
    load(state, tile, source, (id, path), Land::Line(line), tx);
}

fn load(
    state: &mut State,
    tile: &str,
    (host, document): (Option<String>, String),
    (id, path): (u64, String),
    land: Land,
    tx: &mut Tx,
) {
    let Some(review) = state.readings.reviews.tiles.get_mut(tile) else {
        return;
    };
    review.asked += 1;
    let asked = review.asked;
    let Some(open) = review.files.iter_mut().find(|f| f.id == id) else {
        return;
    };
    open.asked = asked;
    let tile = tile.to_owned();
    let p = path.clone();
    file::read(
        state,
        (host, document, path),
        move |state, read, tx| {
            if let Ok(m) = &read
                && let (Some(rows), Some(hash)) = (m.rows.as_deref(), m.hash.as_deref())
            {
                state.readings.reviews.keep_colors(&p, hash, rows);
            }
            let prefix = prefix(&tile);
            let Some(review) = state.readings.reviews.tiles.get_mut(&tile) else {
                return;
            };
            let Some(open) = review
                .files
                .iter_mut()
                .find(|f| f.id == id && f.asked == asked)
            else {
                return;
            };
            let edited = open.edited.take();
            match read {
                Ok(m) => {
                    let rows: Rc<[ReviewRow]> = m.rows.unwrap_or_default().into();
                    let edited =
                        edited.and_then(|line| rows.iter().position(|r| r.now == Some(line)));
                    open.cursor = match (edited, land) {
                        (Some(at), _) => at,
                        (None, Land::Line(line)) => file::row_index_of(&rows, line),
                        (None, Land::Refresh) => file::row_index_after_refresh(&rows, open),
                    };
                    open.select_from = None;
                    open.rows = Some(rows);
                    open.hash = m.hash.unwrap_or_default();
                    open.problem = m.problem.filter(|p| !p.is_empty());
                    open.error = None;
                    tx.scroll_center(file::row_key(&prefix, open.cursor));
                }
                Err(why) => open.error = Some(why),
            }
            state.readings.revision += 1;
        },
        tx,
    );
}

fn show_stage(
    state: &mut State,
    tile: &str,
    source: (Option<String>, String),
    bundle: &ReviewBundle,
    stop: usize,
    line: Option<i64>,
    tx: &mut Tx,
) {
    let Some(s) = bundle.stops.get(stop) else {
        return;
    };
    let range = (s.now_from > 0).then_some((s.now_from, s.now_to));
    let target = file::Target {
        path: s.path.clone(),
        line: line.or_else(|| stage_line(s)),
        range,
        outside: false,
    };
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.to_owned())
        .or_default();
    review.stage = Some((s.path.clone(), s.from, stop));
    let kept = review
        .files
        .first()
        .filter(|f| f.target.path == s.path)
        .map(|f| (f.rows.clone(), f.hash.clone()));
    review.files.clear();
    review.next_file += 1;
    let id = review.next_file;
    let (rows, hash) = kept.unwrap_or_default();
    let cursor = rows
        .as_deref()
        .map_or(0, |r| file::row_index_of(r, target.line));
    let land = Land::Line(target.line);
    review.files.push(file::OpenFile {
        id,
        target,
        rows,
        hash,
        cursor,
        ..file::OpenFile::default()
    });
    load(state, tile, source, (id, s.path.clone()), land, tx);
}

fn widen(shown: &[ReviewRow], file: &[ReviewRow], lines: usize) -> Option<Rc<[ReviewRow]>> {
    let at = |r: &ReviewRow| file.iter().position(|f| f.old == r.old && f.now == r.now);
    let first = at(shown.first()?)?;
    let last = at(shown.last()?)?;
    Some(file[first.saturating_sub(lines)..(last + lines + 1).min(file.len())].into())
}

fn expand(
    state: &mut State,
    tile: &str,
    source: (Option<String>, String),
    stop: &attn_protocol::ReviewStop,
    extra: usize,
    tx: &mut Tx,
) {
    let key = (stop.path.clone(), stop.from);
    let review = state
        .readings
        .reviews
        .tiles
        .entry(tile.to_owned())
        .or_default();
    review.asked += 1;
    let asked = review.asked;
    review.widening.insert(key.clone(), asked);
    let (tile, shown, seen) = (tile.to_owned(), stop.rows.clone(), stop_seen(stop));
    let stop_path = stop.path.clone();
    let (host, document) = source;
    file::read(
        state,
        (host, document, stop.path.clone()),
        move |state, read, _| {
            if let Ok(m) = &read
                && let (Some(rows), Some(hash)) = (m.rows.as_deref(), m.hash.as_deref())
            {
                state.readings.reviews.keep_colors(&stop_path, hash, rows);
            }
            let Some(review) = state.readings.reviews.tiles.get_mut(&tile) else {
                return;
            };
            if review.widening.get(&key) != Some(&asked) {
                return;
            }
            review.widening.remove(&key);
            let Ok(m) = read else { return };
            let Some(rows) = widen(&shown, m.rows.as_deref().unwrap_or_default(), extra) else {
                return;
            };
            review.expansions.insert(
                key,
                Expansion {
                    rows,
                    extra,
                    stop: seen,
                },
            );
            state.readings.revision += 1;
        },
        tx,
    );
}

/// The lines `e` shows around a stop.
const MORE_LINES: usize = 10;

pub(crate) fn follow(state: &mut State, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let mut expired = false;
    for review in state.readings.reviews.tiles.values_mut() {
        if review
            .nav
            .offer
            .as_ref()
            .is_some_and(|(_, until)| *until <= now)
        {
            review.nav.offer = None;
            expired = true;
        }
    }
    if expired {
        state.readings.revision += 1;
    }
    let shown: Vec<(
        String,
        u64,
        std::sync::Arc<attn_protocol::DesktopTileContentMessage>,
    )> = state
        .facts
        .tile_contents
        .tiles
        .iter()
        .filter(|(_, c)| c.message.review.is_some())
        .map(|(key, c)| (key.tile.clone(), c.revision, c.message.clone()))
        .collect();
    for (tile, revision, message) in shown {
        let Some(bundle) = message.review.as_ref() else {
            continue;
        };
        let review = state
            .readings
            .reviews
            .tiles
            .entry(tile.clone())
            .or_default();
        let walkthrough = review
            .frame
            .filter(|f| frames::offered(bundle, &BUILT).contains(f))
            .unwrap_or_else(|| frames::opening(bundle, &BUILT))
            == Frame::Walkthrough;
        if walkthrough && review.files.is_empty() {
            if let Some(stop) = stage_stop(bundle, review.stage.as_ref()) {
                review.seen = revision;
                show_stage(state, &tile, source_of(&message), bundle, stop, None, tx);
                warm(state, &tile, &message, bundle, tx);
            }
            continue;
        }
        if review.seen == revision {
            continue;
        }
        review.seen = revision;
        if walkthrough && let Some(stop) = stage_stop(bundle, review.stage.as_ref()) {
            let s = &bundle.stops[stop];
            if review
                .files
                .first()
                .is_some_and(|f| f.target.path != s.path)
            {
                show_stage(state, &tile, source_of(&message), bundle, stop, None, tx);
                warm(state, &tile, &message, bundle, tx);
                continue;
            }
            review.stage = Some((s.path.clone(), s.from, stop));
            if let Some(stage) = review.files.first_mut() {
                stage.target.range = (s.now_from > 0).then_some((s.now_from, s.now_to));
            }
        }
        let files: Vec<(u64, String)> = review
            .files
            .iter()
            .map(|f| (f.id, f.target.path.clone()))
            .collect();
        review.expansions.retain(|(path, from), _| {
            bundle
                .stops
                .iter()
                .any(|s| &s.path == path && s.from == *from)
        });
        let widened: Vec<(attn_protocol::ReviewStop, usize)> = bundle
            .stops
            .iter()
            .filter_map(|s| {
                let e = review.expansions.get(&(s.path.clone(), s.from))?;
                (e.stop != stop_seen(s)).then(|| (s.clone(), e.extra))
            })
            .collect();
        for (id, path) in files {
            load(
                state,
                &tile,
                source_of(&message),
                (id, path),
                Land::Refresh,
                tx,
            );
        }
        for (stop, extra) in widened {
            expand(state, &tile, source_of(&message), &stop, extra, tx);
        }
        warm(state, &tile, &message, bundle, tx);
    }
    expired
}

fn warm(
    state: &mut State,
    tile: &str,
    message: &std::sync::Arc<attn_protocol::DesktopTileContentMessage>,
    bundle: &ReviewBundle,
    tx: &mut Tx,
) {
    let reviews = &state.readings.reviews;
    let widening = |path: &str| {
        reviews
            .tiles
            .get(tile)
            .is_some_and(|r| r.widening.keys().any(|(p, _)| p == path))
    };
    let mut wanted: Vec<(String, String)> = Vec::new();
    for stop in &bundle.stops {
        let key = (stop.path.clone(), stop.file_hash.clone());
        if !stop.file_hash.is_empty()
            && !reviews.colored(&key.0, &key.1)
            && !widening(&stop.path)
            && !wanted.contains(&key)
        {
            wanted.push(key);
        }
    }
    let Some(review) = state.readings.reviews.tiles.get_mut(tile) else {
        return;
    };
    if wanted.iter().all(|w| review.warming.1.contains(w)) {
        return;
    }
    review.warming = (review.warming.0 + 1, wanted.clone());
    let round = review.warming.0;
    warm_next(state, tile.to_owned(), round, source_of(message), tx);
}

fn warm_next(
    state: &mut State,
    tile: String,
    round: u64,
    source: (Option<String>, String),
    tx: &mut Tx,
) {
    let reviews = &mut state.readings.reviews;
    let Some(review) = reviews
        .tiles
        .get_mut(&tile)
        .filter(|r| r.warming.0 == round)
    else {
        return;
    };
    let known = |(path, hash): &(String, String)| {
        reviews
            .colors
            .iter()
            .any(|((p, h), _)| p == path && h == hash)
            || reviews.oversize.iter().any(|(p, h)| p == path && h == hash)
    };
    let pending: Vec<(String, String)> = review
        .warming
        .1
        .iter()
        .filter(|w| !known(w))
        .cloned()
        .collect();
    review.warming.1 = pending;
    let Some((path, wanted)) = review.warming.1.first().cloned() else {
        return;
    };
    let (host, document) = source.clone();
    file::read(
        state,
        (host, document, path.clone()),
        move |state, read, tx| {
            if let Ok(m) = read
                && let (Some(rows), Some(hash)) = (m.rows.as_deref(), m.hash.as_deref())
            {
                state.readings.reviews.keep_colors(&path, hash, rows);
                state.readings.revision += 1;
            }
            if let Some(review) = state.readings.reviews.tiles.get_mut(&tile)
                && review.warming.0 == round
            {
                review.warming.1.retain(|w| w.0 != path || w.1 != wanted);
            }
            warm_next(state, tile, round, source, tx);
        },
        tx,
    );
}

fn target_of(reading: &Reading, at: usize) -> Option<file::Target> {
    let place = &reading.places[at];
    let stop_target = |stop: usize, line: Option<i64>| {
        let s = &reading.bundle.stops[stop];
        let range = (s.now_from > 0).then_some((s.now_from, s.now_to));
        file::Target {
            path: s.path.clone(),
            line: line.or(range.map(|r| r.0)),
            range,
            outside: false,
        }
    };
    match &place.spot {
        Spot::Row { now, .. } => place.stop.map(|s| stop_target(s, *now)),
        Spot::Arrow(_) => place.arrow.map(|s| stop_target(s, None)),
        Spot::File(path) => Some(file::Target {
            path: path.clone(),
            ..file::Target::default()
        }),
        Spot::NotShown(path) if !path.ends_with('/') => Some(file::Target {
            path: path.clone(),
            ..file::Target::default()
        }),
        _ => None,
    }
}

fn file_key(
    review: &mut Review,
    prefix: &str,
    motion: Option<Motion>,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    let Some(open) = review.files.last_mut() else {
        return false;
    };
    let rows = open.rows.clone();
    let count = rows.as_ref().map_or(0, |r| r.len());
    let to = |n: isize| n.clamp(0, count.saturating_sub(1) as isize) as usize;
    let cursor = open.cursor as isize;
    let page = file::PAGE_ROWS as isize;
    let next = match (motion, &ev.key) {
        (Some(Motion::SidewaysLeft | Motion::SidewaysRight), _) => {
            let toward = if motion == Some(Motion::SidewaysRight) {
                1.0
            } else {
                -1.0
            };
            let half = review.sideways.half_view() * toward;
            tx.scroll_to_x(file::body_key(prefix), review.sideways.offset() + half);
            return true;
        }
        (Some(Motion::VisualLine), _) => {
            open.select_from = match open.select_from {
                Some(_) => None,
                None => Some(open.cursor),
            };
            return true;
        }
        (Some(Motion::Down), _) => Some(to(cursor + 1)),
        (Some(Motion::Up), _) => Some(to(cursor - 1)),
        (Some(Motion::PageDown), _) => Some(to(cursor + page)),
        (Some(Motion::PageUp), _) => Some(to(cursor - page)),
        (Some(Motion::HalfPageDown), _) => Some(to(cursor + page / 2)),
        (Some(Motion::HalfPageUp), _) => Some(to(cursor - page / 2)),
        (Some(Motion::Top), _) => Some(0),
        (Some(Motion::Bottom), _) => Some(to(isize::MAX)),
        (Some(Motion::Right | Motion::Left), _) => {
            let starts = rows.as_deref().map(file::change_starts).unwrap_or_default();
            let at = open.cursor;
            Some(if motion == Some(Motion::Right) {
                starts.iter().copied().find(|&s| s > at).unwrap_or(at)
            } else {
                starts.iter().copied().rev().find(|&s| s < at).unwrap_or(at)
            })
        }
        (_, Key::Text(t)) if t == "z" => {
            review.filled = !review.filled;
            return true;
        }
        (_, Key::Escape) if open.select_from.is_some() => {
            open.select_from = None;
            return true;
        }
        (_, Key::Escape) => {
            close_files(review);
            return true;
        }
        _ => return false,
    };
    if let Some(next) = next.filter(|_| count > 0) {
        let selecting = shift_selects(ev) || open.select_from.is_some();
        open.put_cursor(next, selecting, prefix, tx);
    }
    true
}

fn close_files(review: &mut Review) {
    review.files.clear();
    review.filled = false;
}
