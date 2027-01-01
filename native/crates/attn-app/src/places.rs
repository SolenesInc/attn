//! Where the reader left each document.
//!
//! [`follow`] runs at the end of every poll, when the state is what the next commit draws and the
//! window still holds what the last one drew. A read it asks for there sees a document that is
//! about to go, and a scroll it asks for there is in the frame that first draws one again.
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use attn_client::TileKey;
use rune::{El, ElementInfo, ScrollAnchor, ScrollPos, ScrollSource, Tx};
use serde::{Deserialize, Serialize};

use crate::State;
use crate::garden::SeedRead;
use crate::reads::Reads;

pub(crate) mod mark;

use mark::{Found, Mark, hash};

const PREF: &str = "reading.places";
const KEPT: usize = 100;
const REST_S: f64 = 0.3;
const INNER_SCROLLER: &str = "scroll";
const GLIDE_TAIL: f32 = 1.0;
const ROWS_READ: usize = 8;
const ROWS_AROUND: usize = 40;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct Spot {
    profile: String,
    desktop: String,
    tile: String,
}

impl Spot {
    fn of_tile(profile: &str, desktop: &str, tile: &str) -> Spot {
        Spot {
            profile: profile.to_owned(),
            desktop: desktop.to_owned(),
            tile: tile.to_owned(),
        }
    }

    fn of_window(state: &State, part: &str) -> Spot {
        Spot::of_tile(&state.facts.profiles.selected, "", part)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
enum Top {
    Line(Mark),
    Block { within: String, mark: Mark },
    Part(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Place {
    document: String,
    top: Top,
    into: f64,
    used: u64,
}

#[derive(Default)]
pub(crate) struct Kept {
    places: Option<BTreeMap<String, Place>>,
    unsaved: bool,
}

fn name(spot: &Spot) -> String {
    serde_json::to_string(&(&spot.profile, &spot.desktop, &spot.tile)).unwrap_or_default()
}

fn spot(name: &str) -> Option<Spot> {
    let (profile, desktop, tile) = serde_json::from_str(name).ok()?;
    Some(Spot {
        profile,
        desktop,
        tile,
    })
}

impl Kept {
    fn places(&mut self) -> &mut BTreeMap<String, Place> {
        self.places.get_or_insert_with(|| {
            crate::frame::pref_string(PREF)
                .and_then(|stored| serde_json::from_str(&stored).ok())
                .unwrap_or_default()
        })
    }

    fn of(&mut self, spot: &Spot, document: &str) -> Option<Place> {
        let place = self.places().get(&name(spot))?.clone();
        if place.document != document {
            self.keep(spot, document, None);
            return None;
        }
        Some(place)
    }

    fn keep(&mut self, spot: &Spot, document: &str, at: Option<(Top, f64)>) {
        let places = self.places();
        let Some((top, into)) = at else {
            self.unsaved |= places.remove(&name(spot)).is_some();
            return;
        };
        let used = places.values().map(|p| p.used).max().unwrap_or(0) + 1;
        let place = Place {
            document: document.to_owned(),
            top,
            into,
            used,
        };
        places.insert(name(spot), place);
        if places.len() > KEPT
            && let Some(oldest) = (places.iter())
                .min_by_key(|(_, place)| place.used)
                .map(|(name, _)| name.clone())
        {
            places.remove(&oldest);
        }
        self.unsaved = true;
    }

    fn save(&mut self) {
        if std::mem::take(&mut self.unsaved)
            && let Ok(json) = serde_json::to_string(self.places())
        {
            crate::frame::set_pref_string(PREF, &json);
        }
    }
}

#[derive(Clone)]
enum Body {
    Lines { editor: String },
    Page { plan: Option<(String, SeedRead)> },
}

#[derive(Clone)]
struct Drawn {
    spot: Spot,
    document: String,
    view: String,
    body: Body,
    edition: u64,
    ready: bool,
    laid: bool,
    fitted: bool,
    asked: bool,
    /// Whether it starts at its top when it has no place, and not where its view was scrolled
    /// with another document.
    from_top: bool,
    /// Until then its view scrolls because it lands, not because its reader moved.
    lands_until: Option<f64>,
    offset: Option<f32>,
    moved: bool,
    reading: bool,
}

impl Drawn {
    /// Whether its rows are as high as they stay: before, a place lands on heights still to change.
    fn at_its_size(&self) -> bool {
        self.laid && self.fitted
    }

    fn shows_what(&self, other: &Drawn) -> bool {
        self.spot == other.spot && self.document == other.document && self.view == other.view
    }
}

#[derive(Default)]
pub(crate) struct Places {
    drawn: Vec<Drawn>,
    sent: Vec<String>,
    scrolled_at: f64,
    rests_at: Option<f64>,
    pruned: usize,
}

/// Keeps the place of the document that scrolls in `view`, which is keyed `key`.
pub(crate) fn keeps_place(view: El, key: &str) -> El {
    let key = key.to_owned();
    view.on_scroll_offset_state(move |state: &mut State, at: ScrollPos, tx: &mut Tx| {
        tx.live_only();
        scrolled(state, &key, at, tx);
    })
}

fn scrolled(state: &mut State, view: &str, at: ScrollPos, tx: &mut Tx) {
    let offset = at.offset[1];
    let places = &mut state.places;
    let Some(drawn) = places.drawn.iter_mut().find(|d| d.view == view) else {
        return;
    };
    let was = drawn.offset.replace(offset);
    let Some(by) = was.map(|was| (was - offset).abs()).filter(|by| *by > 0.0) else {
        return;
    };
    if matches!(at.source, ScrollSource::Direct | ScrollSource::Momentum) {
        drawn.lands_until = None;
    }
    if drawn.lands_until.is_some_and(|until| tx.clock() < until) {
        return;
    }
    drawn.moved = true;
    if by < GLIDE_TAIL && places.rests_at.is_some() {
        return;
    }
    places.scrolled_at = tx.clock();
    if places.rests_at.is_none() {
        let at = tx.clock() + REST_S;
        places.rests_at = Some(at);
        tx.wake_at(at);
    }
}

/// The document scrolling in `view` is going where the reader asked, not where it was left.
pub(crate) fn sent(state: &mut State, view: String) {
    state.places.sent.push(view);
}

/// Reads the top line of each note that scrolled, while its editor is still held: a note's tile
/// can be gone by the end of the poll.
pub(crate) fn before_poll(state: &mut State, tx: &mut Tx) {
    if !state.places.drawn.iter().any(|d| d.moved) {
        return;
    }
    let mut drawn = std::mem::take(&mut state.places.drawn);
    for d in &mut drawn {
        d.moved &= d.at_its_size();
        if d.moved
            && let Body::Lines { editor } = &d.body
        {
            d.reading = read_line(state, d, editor, tx);
            d.moved = !d.reading;
        }
    }
    state.places.drawn = drawn;
}

fn read_line(state: &State, drawn: &Drawn, key: &str, tx: &mut Tx) -> bool {
    let Some(editor) = crate::notebook::editor_of(state, key) else {
        return false;
    };
    let lines = editor.doc.lines();
    let shown = &editor.visible_rows;
    let first = shown.start.saturating_sub(ROWS_AROUND).min(lines.len());
    let last = (shown.end + ROWS_AROUND).clamp(first, lines.len());
    let paragraphs: Vec<Option<u32>> = lines[first..last].iter().map(|l| hash(l)).collect();
    let rows: Vec<String> = (first..last)
        .map(|line| format!("{key}.line.{}", editor.doc.id(line)))
        .collect();
    let (spot, document) = (drawn.spot.clone(), drawn.document.clone());
    let shared = state.shared.clone();
    let at_top = drawn.offset.is_some_and(|offset| offset <= 0.5);
    tx.top_rows(format!("{key}.rows"), ROWS_READ, move |anchors, tx| {
        tx.live_only();
        let mut kept = shared.places.lock();
        let top = anchors.into_iter().find_map(|anchor| {
            let at = rows.iter().position(|row| *row == anchor.key)?;
            let mark = Mark::of(&paragraphs, at)?.within(first);
            Some((Top::Line(mark), anchor.local_offset))
        });
        if at_top || top.is_some() {
            kept.keep(&spot, &document, top.filter(|_| !at_top));
        }
    });
    true
}

fn read_page(state: &State, drawn: &Drawn, tx: &mut Tx) {
    let Body::Page { plan } = drawn.body.clone() else {
        return;
    };
    let (spot, document, view) = (
        drawn.spot.clone(),
        drawn.document.clone(),
        drawn.view.clone(),
    );
    let offset = drawn.offset.unwrap_or(0.0);
    let at_top = offset <= 0.5;
    let shared = state.shared.clone();
    tx.elements_alone(move |elements, tx| {
        tx.live_only();
        let mut kept = shared.places.lock();
        if at_top {
            kept.keep(&spot, &document, None);
        } else if let Some((part, into)) = top_part(elements, &view, offset) {
            let top = match part {
                Part::Named(key) => Top::Part(key.to_owned()),
                Part::Block { within, key } => (plan.as_ref())
                    .filter(|(plan, _)| within.contains(&plan.as_str()))
                    .and_then(|(plan, seed)| {
                        let blocks = blocks(seed.body());
                        let at = blocks.iter().position(|(block, _)| block == key)?;
                        let hashes: Vec<Option<u32>> = blocks.iter().map(|(_, h)| *h).collect();
                        Some(Top::Block {
                            within: plan.clone(),
                            mark: Mark::of(&hashes, at)?,
                        })
                    })
                    .unwrap_or_else(|| {
                        Top::Part(match within.last() {
                            Some(within) => format!("{within}/{key}"),
                            None => key.to_owned(),
                        })
                    }),
            };
            kept.keep(&spot, &document, Some((top, into)));
        }
    });
}

enum Part<'e> {
    Named(&'e str),
    Block { within: Vec<&'e str>, key: &'e str },
}

/// The part of the page in `view` that is at its top, and how far into it the page is scrolled.
fn top_part<'e>(elements: &'e [ElementInfo], view: &str, scrolled: f32) -> Option<(Part<'e>, f64)> {
    let [_, top, _, _] = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(view))?
        .target;
    let top = top + scrolled;
    let inside = format!("/{view}/");
    let own = format!("{view}.");
    let parts: Vec<_> = (elements.iter())
        .filter_map(|element| {
            let key = element.key.as_deref()?;
            let (_, path) = element.path.split_once(&inside)?;
            if element.exiting || key.starts_with(&own) || key == INNER_SCROLLER {
                return None;
            }
            let above = path.strip_suffix(key)?;
            let within: Vec<&str> = above
                .split('/')
                .filter(|step| !step.is_empty() && !step.starts_with('#'))
                .collect();
            if within.iter().any(|step| !step.contains('.')) {
                return None;
            }
            let [_, y, _, height] = element.target;
            (y + height > top + 0.5).then_some((y, key, within))
        })
        .collect();
    let holders: HashSet<&str> = (parts.iter())
        .flat_map(|(_, _, within)| within.iter().copied())
        .collect();
    let parts = parts
        .into_iter()
        .filter(|(_, key, _)| !holders.contains(key));
    let (y, key, within) = parts.reduce(|best, next| {
        let better = match (best.0 <= top + 0.5, next.0 <= top + 0.5) {
            (true, true) => next.0 >= best.0,
            (false, false) => next.0 < best.0,
            (reached, _) => !reached,
        };
        if better { next } else { best }
    })?;
    let part = if key.contains('.') {
        Part::Named(key)
    } else {
        Part::Block { within, key }
    };
    Some((part, f64::from(top - y)))
}

fn blocks(source: &str) -> Vec<(String, Option<u32>)> {
    crate::markdown::block_sources(source)
        .into_iter()
        .map(|(key, range)| (key, source.get(range).and_then(hash)))
        .collect()
}

/// Keeps the places of the documents this window stops drawing, and lands the ones it starts to.
pub(crate) fn follow(state: &mut State, now: f64, tx: &mut Tx) {
    let mut next = shown(state);
    let was = std::mem::take(&mut state.places.drawn);
    let rested = rested(&mut state.places, now, tx);
    let page = |d: &Drawn| matches!(d.body, Body::Page { .. });
    for d in was.iter().filter(|d| d.moved && d.ready && page(d)) {
        if rested || !next.iter().any(|n| n.shows_what(d)) {
            read_page(state, d, tx);
        }
    }
    let sent = std::mem::take(&mut state.places.sent);
    for d in &mut next {
        let before = was.iter().find(|w| w.shows_what(d));
        let landed = before.is_some_and(Drawn::at_its_size);
        d.asked = sent.contains(&d.view) || (!landed && before.is_some_and(|b| b.asked));
        if let Some(before) = before {
            d.offset = before.offset;
            d.lands_until = before.lands_until.filter(|_| !d.asked);
            d.moved = before.moved && !(rested && page(before));
            if landed && (before.edition == d.edition || before.moved || before.reading) {
                continue;
            }
        }
        if !d.laid || d.asked {
            continue;
        }
        if land(state, d, landed, tx) {
            d.lands_until = Some(now + REST_S);
        } else if before.is_none() && d.from_top {
            tx.scroll_to_y(d.view.as_str(), 0.0);
        }
    }
    state.places.drawn = next;
    forget_closed(state);
    if rested {
        save(state, tx);
    }
}

fn rested(places: &mut Places, now: f64, tx: &mut Tx) -> bool {
    if places.rests_at.is_none_or(|at| now < at) {
        return false;
    }
    let rests_at = places.scrolled_at + REST_S;
    let rested = now >= rests_at;
    places.rests_at = (!rested).then_some(rests_at);
    if !rested {
        tx.wake_at(rests_at);
    }
    rested
}

/// Saves the places once the reads asked for before it are answered.
fn save(state: &State, tx: &mut Tx) {
    let shared = state.shared.clone();
    tx.scrolled_to("", move |_, tx| {
        tx.live_only();
        shared.places.lock().save();
    });
}

pub(crate) fn quit(state: &mut State, tx: &mut Tx) {
    before_poll(state, tx);
    for d in &state.places.drawn {
        if d.moved && d.ready {
            read_page(state, d, tx);
        }
    }
    save(state, tx);
}

fn land(state: &State, drawn: &Drawn, again: bool, tx: &mut Tx) -> bool {
    let kept = (state.shared.places.lock()).of(&drawn.spot, &drawn.document);
    let Some(Place { top, into, .. }) = kept else {
        return false;
    };
    let landed = match (top, &drawn.body) {
        (Top::Line(mark), Body::Lines { editor: key }) => {
            let Some(editor) = crate::notebook::editor_of(state, key) else {
                return false;
            };
            let lines: Vec<Option<u32>> = editor.doc.lines().iter().map(|l| hash(l)).collect();
            if again && mark.holds(&lines) {
                return false;
            }
            (mark.find(&lines)).map(|at| (at, format!("{key}.line.{}", editor.doc.id(at.at()))))
        }
        (
            Top::Block { within, mark },
            Body::Page {
                plan: Some((_, seed)),
            },
        ) => {
            let blocks = blocks(seed.body());
            let hashes: Vec<Option<u32>> = blocks.iter().map(|(_, hash)| *hash).collect();
            (mark.find(&hashes)).map(|at| (at, format!("{within}/{}", blocks[at.at()].0)))
        }
        (Top::Part(key), Body::Page { .. }) => Some((Found::Same(0), key)),
        _ => None,
    };
    if let Some((at, key)) = landed {
        let local_offset = match at {
            Found::Same(_) => into,
            Found::Near(_) => 0.0,
        };
        tx.scroll_to_anchor(ScrollAnchor { key, local_offset });
        return true;
    }
    false
}

fn shown(state: &State) -> Vec<Drawn> {
    let vis = crate::visibility::SurfaceVisibility::layout(state);
    let mut shown = Vec::new();
    if let Some(desktop) = vis.desktop(&state.facts)
        && !vis.tiles_obscured
    {
        let profile = &state.facts.profiles.selected;
        for leaf in desktop.leaves() {
            if !vis.drawn_tiles.contains(&leaf.id) {
                continue;
            }
            let spot = || Spot::of_tile(profile, &desktop.id, &leaf.id);
            match leaf.tile() {
                Some(("notebook" | "markdown", _)) => {
                    let id = crate::notebook::SurfaceId::Tile(leaf.id.clone());
                    shown.extend(note(state, spot(), &id));
                }
                Some(("seed", seed)) => {
                    let view = crate::garden::tile_view(&leaf.id);
                    let plan = format!("seed-tile.{}.plan", leaf.id);
                    shown.extend(seed_page(state, spot(), seed, view, plan));
                }
                _ => {}
            }
        }
        for tile in &mut shown {
            tile.laid = vis.has_area;
        }
    }
    if state.window.tile.is_some() {
        return shown;
    }
    if let Some((seed, view, plan)) = crate::garden::read_here(state) {
        let spot = Spot::of_window(state, "garden");
        shown.extend(seed_page(state, spot, &seed, view, plan));
    }
    if let Some(ask) = crate::asks::panel::shown_ask(state) {
        let part = |part: &str| Spot::of_window(state, &format!("{part}:{ask}"));
        let page = |spot, document, view: &str| page(spot, document, view.to_owned(), None, 0);
        shown.push(Drawn {
            from_top: !crate::asks::is_begun(state, &ask),
            ..page(part("ask"), ask.clone(), crate::asks::view::ASK_VIEW)
        });
        if let Some((view, document)) = crate::asks::panel::shown_document(state) {
            let spot = part(&format!("beside:{document}"));
            shown.push(page(spot, document, view));
        }
        if let Some(seed) = crate::asks::panel::shown_seed(state) {
            let view = crate::garden::PANEL_VIEW.to_owned();
            let plan = "asks.panel.seed.plan".to_owned();
            shown.extend(seed_page(
                state,
                part(&format!("beside:{seed}")),
                &seed,
                view,
                plan,
            ));
        }
        if let Some(tile) = crate::asks::panel::shown_text(state) {
            let spot = part(&format!("beside:{tile}"));
            let id = crate::notebook::SurfaceId::Tile(tile);
            shown.extend(note(state, spot, &id));
        }
    }
    let fullscreen = crate::notebook::SurfaceId::Fullscreen;
    shown.extend(note(state, Spot::of_window(state, "notebook"), &fullscreen));
    shown
}

fn page(
    spot: Spot,
    document: String,
    view: String,
    plan: Option<(String, SeedRead)>,
    edition: u64,
) -> Drawn {
    Drawn {
        spot,
        document,
        view,
        body: Body::Page { plan },
        edition,
        ready: true,
        laid: true,
        fitted: true,
        asked: false,
        from_top: false,
        lands_until: None,
        offset: None,
        moved: false,
        reading: false,
    }
}

fn seed_page(state: &State, spot: Spot, id: &str, view: String, plan: String) -> Option<Drawn> {
    let seed = crate::garden::read_seed(state, id)?;
    let whole = matches!(seed, SeedRead::Whole(_));
    let page = page(spot, id.to_owned(), view, Some((plan, seed)), whole.into());
    Some(Drawn {
        ready: whole,
        ..page
    })
}

fn note(state: &State, spot: Spot, id: &crate::notebook::SurfaceId) -> Option<Drawn> {
    let read = crate::notebook::read_here(state, id)?;
    let page = Drawn {
        fitted: read.laid_out,
        ..page(spot, read.document, read.view, None, read.edition)
    };
    Some(match read.editor {
        Some(editor) => Drawn {
            body: Body::Lines { editor },
            ..page
        },
        None => page,
    })
}

pub(crate) fn moved(state: &State) {
    let mut kept = state.shared.places.lock();
    for (from, to) in state.facts.moved_tiles.iter() {
        let spot = |tile: &TileKey| {
            Spot::of_tile(&state.facts.profiles.selected, &tile.desktop, &tile.tile)
        };
        if let Some(place) = kept.places().remove(&name(&spot(from))) {
            kept.places().insert(name(&spot(to)), place);
            kept.unsaved = true;
        }
    }
}

fn forget_closed(state: &mut State) {
    let desktops = Arc::as_ptr(&state.facts.desktops) as usize;
    if state.window.tile.is_some()
        || state.facts.connection != attn_client::Connection::Connected
        || state.facts.desktops.is_empty()
        || desktops == state.places.pruned
    {
        return;
    }
    state.places.pruned = desktops;
    let mut kept = state.shared.places.lock();
    let before = kept.places().len();
    kept.places().retain(|name, _| {
        let Some(spot) = spot(name) else {
            return false;
        };
        spot.desktop.is_empty()
            || spot.profile != state.facts.profiles.selected
            || (state.facts.desktops.iter())
                .filter(|d| d.id == spot.desktop)
                .any(|d| d.leaves().into_iter().any(|leaf| leaf.id == spot.tile))
    });
    kept.unsaved |= kept.places().len() != before;
}
