use std::ops::Range;

use rune::{El, ShownLink, Tx};
use rune_kit::TextLink;

use crate::State;
use crate::desktop::header_pop::{self, Place};
use crate::terminal::{Known, Mark, Subject};

pub(crate) const HREF: &str = "attn-";
const SEED: &str = "attn-seed:";
const SESSION: &str = "attn-session:";

pub(crate) fn href(target: &Subject) -> String {
    match target {
        Subject::Seed(id) => format!("{SEED}{id}"),
        Subject::Session(id) => format!("{SESSION}{id}"),
    }
}

pub(crate) fn subject(href: &str) -> Option<Subject> {
    let seed = || Some(Subject::Seed(href.strip_prefix(SEED)?.to_owned()));
    let session = || Some(Subject::Session(href.strip_prefix(SESSION)?.to_owned()));
    seed().or_else(session)
}

pub(crate) fn links(known: &Known, run: &str) -> Vec<(Range<usize>, String)> {
    let found = known.in_text(run).into_iter();
    found.map(|(at, target)| (at, href(&target))).collect()
}

/// `found` as links a document's prose shows.
pub(crate) fn in_prose(found: Vec<(Range<usize>, String)>) -> Vec<TextLink> {
    let links = found.into_iter();
    links.map(|(at, href)| TextLink::new(at, href)).collect()
}

pub(crate) fn follow(state: &mut State) {
    let known = state.terminals.known_ids();
    if state.readings.ids != *known {
        state.readings.ids = known.clone();
        state.readings.revision += 1;
    }
}

#[derive(Default)]
pub(crate) struct Pointed {
    inside: bool,
    links: Vec<ShownLink>,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Cards {
    All,
    Sessions,
}

impl Cards {
    fn shown_for(self, target: &Subject) -> bool {
        self == Cards::All || matches!(target, Subject::Session(_))
    }
}

pub(crate) fn pointed(reading: El, cards: Cards) -> El {
    reading
        .on_pointer_move_local(move |state: &mut State, p, tx: &mut Tx| {
            let at = (!p.pressing).then_some([p.window_x, p.window_y]);
            if state.window.ephemeral.words.inside {
                if !point(state, at, cards, tx) {
                    tx.live_only();
                }
                return;
            }
            state.window.ephemeral.words.inside = true;
            tx.find_links(HREF, move |state: &mut State, links, tx| {
                state.window.ephemeral.words.links = links;
                point(state, at, cards, tx);
            });
        })
        .on_hover_change(move |state: &mut State, inside, tx: &mut Tx| {
            if !inside {
                state.window.ephemeral.words = Pointed::default();
                point(state, None, cards, tx);
            }
            tx.live_only();
        })
}

fn point(state: &mut State, at: Option<[f32; 2]>, cards: Cards, tx: &mut Tx) -> bool {
    let links = state.window.ephemeral.words.links.iter();
    let mark = at.and_then(|at| {
        links
            .filter_map(|link| mark_under(link, at))
            .find(|mark| cards.shown_for(&mark.target))
    });
    header_pop::point_at_words(state, mark, tx)
}

fn mark_under(link: &ShownLink, [x, y]: [f32; 2]) -> Option<Mark> {
    let holds = |[left, top, w, h]: &&[f32; 4]| {
        (*left..left + w).contains(&x) && (*top..top + h).contains(&y)
    };
    let line = *link.lines.iter().find(holds)?;
    Some(mark(subject(&link.id)?, line))
}

fn mark(target: Subject, line: [f32; 4]) -> Mark {
    Mark {
        target,
        at: line.map(f32::to_bits),
    }
}

pub(crate) fn open(state: &mut State, target: Subject, tx: &mut Tx) {
    if !state.terminals.knows(&target) {
        tx.live_only();
        return;
    }
    tx.find_links(href(&target), move |state: &mut State, links, tx| {
        let pressed = links.iter().find(|link| link.hovered);
        let pressed = pressed.or_else(|| links.iter().find(|link| link.focused));
        let line = pressed
            .or(links.first())
            .and_then(|link| link.lines.first());
        let mark = mark(target, line.copied().unwrap_or_default());
        header_pop::open_mark(state, Place::words(state), mark, tx);
    });
}

pub(crate) fn followed(state: &State) -> bool {
    let window = &state.window;
    window.ephemeral.words.inside || window.ephemeral.hints.on() || header_pop::hovers_words(state)
}

pub(crate) fn drawn(state: &mut State, links: Vec<ShownLink>) -> bool {
    let shown = |mark: &Mark| {
        let at = mark.at.map(f32::from_bits);
        let mut same = links
            .iter()
            .filter(|link| subject(&link.id).as_ref() == Some(&mark.target));
        same.any(|link| link.lines.contains(&at))
    };
    let let_go = header_pop::words_drawn(state, shown);
    if state.window.ephemeral.words.inside {
        state.window.ephemeral.words.links = links;
    }
    let_go
}
