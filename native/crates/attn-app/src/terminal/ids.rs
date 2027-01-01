use std::sync::Arc;

use attn_client::Facts;
use attn_protocol::{
    GardenSeedsLookupMessage, GardenSeedsLookupResultMessage, ResolveSessionsMessage,
    ResolveSessionsResultMessage, Seed,
};
use attn_term::links::{Line, Span};
use attn_term::mouse;
use attn_term::{Metrics, Overlay, OverlayKind, Sprite};
use attn_ui::colors::TerminalColors;
use rune::{Mods, Tx};

use super::{Term, Terminals};
use crate::State;
use crate::references::words::{Ends, SESSION, scanned, words};
use crate::references::{Known, Lookup, Mark, Part, Subject, subject};
use crate::requests::Scope;

/// The app's accent, which an id attn knows is washed and underlined in.
const WASH: u8 = 26;
const WASH_PREVIEWING: u8 = 46;
const LINE: u8 = 184;
const LINE_PREVIEWING: u8 = 255;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Found {
    target: Subject,
    part: Part,
    icon: Option<Sprite>,
    rows: Vec<(u32, u16, u16)>,
}

/// An id, the mark before it, or a link's words, on one row of a terminal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Reference {
    /// Where the row's cells are, in the terminal's slot.
    pub(crate) mark: Mark,
    pub(crate) part: Part,
}

/// A press that attn keeps from the program, as it was on a reference.
#[derive(Debug)]
pub(super) struct Pressed {
    at: (f32, f32),
    mods: Mods,
    reference: Reference,
}

impl Found {
    fn row_at(&self, (row, col): (u32, u16)) -> Option<(u32, u16, u16)> {
        self.rows
            .iter()
            .copied()
            .find(|&(r, start, end)| r == row && (start..end).contains(&col))
    }

    fn part_at(&self, cell: (u32, u16), cursor: Option<(u32, u16)>) -> Part {
        let on = |(_, row, (start, end)): (Sprite, u32, (u16, u16))| {
            cell.0 == row && (start..end).contains(&cell.1)
        };
        match self.shown_icon(cursor).is_some_and(on) {
            true => Part::Name,
            false => self.part,
        }
    }

    /// The icon, which gives way to the cursor while that is on its cells.
    fn shown_icon(&self, cursor: Option<(u32, u16)>) -> Option<(Sprite, u32, (u16, u16))> {
        self.icon_cells().filter(|&(_, row, (start, end))| {
            !cursor.is_some_and(|(r, col)| r == row && (start..end).contains(&col))
        })
    }

    fn icon_cells(&self) -> Option<(Sprite, u32, (u16, u16))> {
        let &(row, start, end) = self.rows.first()?;
        let after = start + SESSION.len() as u16;
        let sprite = self.icon.filter(|_| after < end)?;
        Some((sprite, row, (start, after)))
    }
}

struct Placed {
    metrics: Metrics,
    size: (u16, u16),
    slot: (f32, f32),
    scale: f32,
    top: u32,
}

impl Placed {
    fn of(term: &mut Term, metrics: &Metrics) -> Option<Placed> {
        let (slot, scale) = term.layout.slot?;
        Some(Placed {
            metrics: *metrics,
            size: term.vt.size(),
            slot,
            scale,
            top: term.vt.view_top(),
        })
    }

    fn mark(&self, found: &Found, (row, start, end): (u32, u16, u16)) -> Option<Mark> {
        let row = row.checked_sub(self.top)? as u16;
        if row >= self.size.1 {
            return None;
        }
        let [x, y, w, h] = self
            .metrics
            .cell_rect(self.size, self.slot, self.scale, (start, row));
        let wide = w * f32::from(end - start);
        Some(Mark {
            target: found.target.clone(),
            at: [x, y, wide, h].map(f32::to_bits),
        })
    }
}

#[derive(Default)]
pub(super) struct Ids {
    lookup: Lookup,
    asking: bool,
    asking_seeds: bool,
    previewing: Option<(String, Subject)>,
}

impl Ids {
    fn asks_sessions(&self) -> bool {
        !self.asking && self.lookup.wonders_about_sessions()
    }

    fn asks_seeds(&self) -> bool {
        !self.asking_seeds && self.lookup.wonders_about_seeds()
    }
}

impl Terminals {
    pub(crate) fn reset_profile(&mut self, profile: &str) {
        self.ids = Ids {
            lookup: self.ids.lookup.of_profile(profile),
            ..Ids::default()
        };
        self.mark_again();
    }

    pub(crate) fn know_seeds(&mut self, pushed: &[Arc<Seed>], total: i64, full_push: u64) {
        if self.ids.lookup.know_seeds(pushed, total, full_push) {
            self.mark_again();
        }
    }

    pub(crate) fn know_sessions(&mut self, facts: &Facts) {
        if self.ids.lookup.follow(facts) {
            self.mark_again();
        }
    }

    fn mark_again(&mut self) {
        for term in self.panes.values_mut() {
            term.view.ids = None;
        }
        self.undrawn = true;
    }

    pub(crate) fn references(&self) -> &Lookup {
        &self.ids.lookup
    }

    pub(crate) fn draws(&self, runtime: &str) -> bool {
        self.panes.contains_key(runtime)
    }

    pub(crate) fn preview(&mut self, card: Option<(&str, &Subject)>) {
        let previewing = self.ids.previewing.as_ref().map(|(r, t)| (r.as_str(), t));
        if previewing != card {
            self.ids.previewing = card.map(|(r, t)| (r.to_owned(), t.clone()));
            self.undrawn = true;
        }
    }

    pub(crate) fn mark_under_pointer(&mut self, runtime: &str) -> Option<Mark> {
        self.current(runtime)?;
        let cell = self.panes.get(runtime)?.view.hover.as_ref()?.cell;
        Some(self.reference_in_cell(runtime, cell)?.mark)
    }

    pub(super) fn points_at_mark(&mut self, runtime: &str) -> bool {
        self.mark_under_pointer(runtime).is_some()
    }

    /// Whether a press of `button` is attn's own, which the program never hears: one on a
    /// reference, or one holding the accelerator on a link. Alt leaves the press to a selection.
    pub(crate) fn keeps_press(
        &mut self,
        runtime: &str,
        button: u8,
        at: (f32, f32),
        mods: Mods,
    ) -> bool {
        let opens = button == mouse::PRIMARY && super::accelerator(mods);
        let acts = opens || (!mods.alt && matches!(button, mouse::PRIMARY | mouse::SECONDARY));
        let reference = acts.then(|| self.reference_at(runtime, at)).flatten();
        let keeps = reference.is_some() || (opens && self.presses_link(runtime, at));
        if let Some(term) = self.panes.get_mut(runtime) {
            term.pointer.pressed = reference.map(|reference| Pressed {
                at,
                mods,
                reference,
            });
        }
        keeps
    }

    /// Takes the reference the pointer went down on and the modifiers held then, unless the
    /// terminal has since moved it away.
    pub(crate) fn take_pressed(&mut self, runtime: &str) -> Option<(Reference, Mods)> {
        let pressed = self.panes.get_mut(runtime)?.pointer.pressed.take()?;
        let now = self.reference_at(runtime, pressed.at);
        (now.as_ref() == Some(&pressed.reference)).then_some((pressed.reference, pressed.mods))
    }

    fn reference_at(&mut self, runtime: &str, at: (f32, f32)) -> Option<Reference> {
        if self.shows_link_at(runtime, at) {
            return None;
        }
        self.current(runtime)?;
        let metrics = self.metrics();
        let cell = super::links::screen_cell(self.panes.get_mut(runtime)?, &metrics, at)?;
        self.reference_in_cell(runtime, cell)
    }

    fn reference_in_cell(&mut self, runtime: &str, cell: (u32, u16)) -> Option<Reference> {
        let metrics = self.metrics();
        let term = self.panes.get_mut(runtime)?;
        let placed = Placed::of(term, &metrics)?;
        let cursor = cursor(term);
        let (found, row) = marks(term, self.ids.lookup.known())
            .iter()
            .find_map(|found| Some((found, found.row_at(cell)?)))?;
        Some(Reference {
            mark: placed.mark(found, row)?,
            part: found.part_at(cell, cursor),
        })
    }

    /// Every row that `target` is on, in the terminal's slot.
    pub(crate) fn lines_of(&mut self, runtime: &str, target: &Subject) -> Vec<[f32; 4]> {
        self.current(runtime);
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(runtime) else {
            return Vec::new();
        };
        let Some(placed) = Placed::of(term, &metrics) else {
            return Vec::new();
        };
        marks(term, self.ids.lookup.known())
            .iter()
            .filter(|found| found.target == *target)
            .flat_map(|found| found.rows.iter().filter_map(|row| placed.mark(found, *row)))
            .map(|mark| mark.at.map(f32::from_bits))
            .collect()
    }

    /// What the screen last drawn refers to, each thing once, for a screen reader to act on.
    pub(crate) fn read_references(&self, runtime: &str) -> Vec<Subject> {
        let listened = self.reads().and_then(|_| self.panes.get(runtime));
        let mut read: Vec<Subject> = Vec::new();
        for found in listened
            .into_iter()
            .flat_map(|t| t.view.ids.iter().flatten())
        {
            if !read.contains(&found.target) {
                read.push(found.target.clone());
            }
        }
        read
    }

    pub(crate) fn marks_on_screen(&mut self, runtime: &str) -> Vec<Mark> {
        self.current(runtime);
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(runtime) else {
            return Vec::new();
        };
        let Some(placed) = Placed::of(term, &metrics) else {
            return Vec::new();
        };
        marks(term, self.ids.lookup.known())
            .iter()
            .filter_map(|found| found.rows.iter().find_map(|row| placed.mark(found, *row)))
            .collect()
    }

    pub(crate) fn has_unresolved_ids(&self) -> bool {
        self.ids.asks_sessions() || self.ids.asks_seeds()
    }

    pub(super) fn id_overlays(
        id: &str,
        term: &mut Term,
        ids: &mut Ids,
        theme: &TerminalColors,
    ) -> Vec<Overlay> {
        let rows = u32::from(term.vt.size().1);
        let top = term.vt.view_top();
        let mut overlays = Vec::new();
        marks(term, ids.lookup.known());
        let cursor = cursor(term);
        let previewing = ids.previewing.as_ref().filter(|(r, _)| r == id);
        for found in term.view.ids.iter().flatten() {
            let bright = previewing.is_some_and(|(_, target)| *target == found.target);
            let icon = found.shown_icon(cursor);
            let named = found.part == Part::Name;
            for &(row, start, end) in &found.rows {
                if !(top..top + rows).contains(&row) {
                    continue;
                }
                let icon = icon.filter(|&(_, on, _)| on == row);
                let row = (row - top) as u16;
                let mut start = start;
                if let Some((sprite, _, cols)) = icon {
                    start = cols.1;
                    overlays.push(Overlay {
                        row,
                        cols,
                        color: theme.accent,
                        alpha: 255,
                        kind: OverlayKind::Sprite(sprite),
                    });
                }
                if bright || !named {
                    overlays.push(Overlay {
                        row,
                        cols: (start, end),
                        color: theme.seed,
                        alpha: if bright { WASH_PREVIEWING } else { WASH },
                        kind: OverlayKind::Wash,
                    });
                }
                overlays.push(Overlay {
                    row,
                    cols: (start, end),
                    color: if named { theme.fg } else { theme.seed },
                    alpha: if bright { LINE_PREVIEWING } else { LINE },
                    kind: OverlayKind::Underline,
                });
            }
        }
        overlays
    }
}

pub(crate) fn ask_about_unresolved(state: &mut State, tx: &mut Tx) {
    if state.terminals.ids.asks_sessions() {
        let ids = &mut state.terminals.ids;
        ids.asking = true;
        let refs = ids.lookup.take_wondered_sessions();
        let asked = refs.clone();
        let scope = Scope {
            profile: Some(state.current_profile_gen()),
            slot: None,
        };
        state.ask_scoped(
            scope,
            |request_id| ResolveSessionsMessage {
                request_id: Some(request_id),
                refs,
                ..ResolveSessionsMessage::new()
            },
            move |state, answer, tx| {
                let terminals = &mut state.terminals;
                terminals.ids.asking = false;
                let retry = !matches!(
                    answer,
                    crate::requests::Answer::NotSent | crate::requests::Answer::Dropped
                );
                let reply = answer
                    .parse::<ResolveSessionsResultMessage>()
                    .filter(|r| r.success);
                let told = reply.is_some();
                if let Some(reply) = reply
                    && terminals.ids.lookup.learn_sessions(asked, reply.found)
                {
                    terminals.mark_again();
                }
                crate::markdown::ids::answered(state, told, tx);
                if retry {
                    ask_about_unresolved(state, tx);
                }
            },
            tx,
        );
    }

    if state.terminals.ids.asks_seeds() {
        let ids = &mut state.terminals.ids;
        ids.asking_seeds = true;
        let asked = ids.lookup.take_wondered_seeds();
        let (seeds, slugs) = (asked.ids.clone(), asked.slugs.clone());
        let scope = Scope {
            profile: Some(state.current_profile_gen()),
            slot: None,
        };
        state.ask_scoped(
            scope,
            |request_id| GardenSeedsLookupMessage {
                request_id,
                ids: seeds,
                slugs: (!slugs.is_empty()).then_some(slugs),
                ..GardenSeedsLookupMessage::new()
            },
            move |state, answer, tx| {
                let terminals = &mut state.terminals;
                terminals.ids.asking_seeds = false;
                let retry = !matches!(
                    answer,
                    crate::requests::Answer::NotSent | crate::requests::Answer::Dropped
                );
                let reply = answer
                    .parse::<GardenSeedsLookupResultMessage>()
                    .filter(|r| r.success)
                    .filter(|_| terminals.ids.lookup.still_asks(&asked));
                let told = reply.is_some();
                if let Some(reply) = reply
                    && terminals.ids.lookup.learn_seeds(
                        asked,
                        reply.seeds,
                        reply.resolved_slugs.unwrap_or_default(),
                    )
                {
                    terminals.mark_again();
                    state.window.garden.revision += 1;
                }
                crate::markdown::ids::answered(state, told, tx);
                if retry {
                    ask_about_unresolved(state, tx);
                }
            },
            tx,
        );
    }
}

fn cursor(term: &mut Term) -> Option<(u32, u16)> {
    let top = term.vt.view_top();
    let cursor = term.grid.cursor.as_ref()?;
    Some((top + u32::from(cursor.row), cursor.col))
}

fn marks<'a>(term: &'a mut Term, known: &Known) -> &'a [Found] {
    if term.view.ids.is_none() {
        term.view.ids = Some(find(term, known));
    }
    term.view.ids.as_deref().unwrap_or_default()
}

fn find(term: &mut Term, known: &Known) -> Vec<Found> {
    let grid = &term.grid;
    let vt = &mut term.vt;
    let (cols, rows) = (grid.cols, u32::from(grid.rows));
    let rows_shown = rows;
    if cols == 0 || rows == 0 {
        return Vec::new();
    }
    let top = vt.view_top();
    let mut outside: Vec<(u32, Vec<Ends>)> = Vec::new();
    let mut first = top;
    if top > 0 && vt.row_continues(top) {
        first = top - 1;
        outside.push((first, screen_row(vt, first)));
    }
    let mut last = top + rows - 1;
    if vt.scrolled_back() > 0 && vt.row_continues(last + 1) {
        last += 1;
        outside.push((last, screen_row(vt, last)));
    }
    let width = usize::from(cols);
    let mut found = Vec::new();
    let mut cells: Vec<u8> = Vec::new();
    let mut start = first;
    while start <= last {
        let mut end = start;
        while end < last && vt.row_continues(end + 1) {
            end += 1;
        }
        cells.clear();
        for row in start..=end {
            match row.checked_sub(top).filter(|r| *r < rows) {
                Some(r) => cells.extend(
                    grid.row(r as usize)
                        .iter()
                        .map(|cell| scanned(grid.ends(cell.grapheme))),
                ),
                None => cells.extend(
                    outside
                        .iter()
                        .filter(|(r, _)| *r == row)
                        .flat_map(|(_, cells)| cells.iter().copied().map(scanned)),
                ),
            }
            cells.resize((row - start + 1) as usize * width, 0);
        }
        let line = Line {
            first_row: start,
            row_count: end - start + 1,
            cols,
            ..Line::default()
        };
        let on_screen = |rows: &[(u32, u16, u16)]| {
            rows.iter()
                .any(|(r, ..)| (top..top + rows_shown).contains(r))
        };
        let links = linked(vt, &line);
        for (span, target) in &links {
            let rows = line.rows(*span);
            if let Some(target) = known.linked(target).found()
                && on_screen(&rows)
            {
                let said = std::str::from_utf8(&cells[span.start..span.end]).unwrap_or_default();
                let is_id = [Some(target.id()), target.short().as_deref()].contains(&Some(said))
                    || known.word(said).found().as_ref() == Some(&target);
                found.push(Found {
                    part: if is_id { Part::Id } else { Part::Name },
                    icon: None,
                    target,
                    rows,
                });
            }
        }
        words(&cells, |span, word| {
            if (links.iter()).any(|(link, _)| span.start < link.end && link.start < span.end) {
                return true;
            }
            let target = known.answer(&word).found();
            let named = target.is_some();
            let rows = line.rows(span);
            if let Some(target) = target
                && on_screen(&rows)
            {
                found.push(Found {
                    part: Part::Id,
                    icon: known.icon(&word, &target),
                    target,
                    rows,
                });
            }
            named
        });
        start = end + 1;
    }
    found
}

/// The links of `line` that name a seed or a session, whether or not it is known.
fn linked(vt: &mut attn_term::Vt, line: &Line) -> Vec<(Span, Subject)> {
    let mut links: Vec<(Span, String)> = Vec::new();
    for row in 0..line.row_count {
        let before = (row * u32::from(line.cols)) as usize;
        for (run, uri) in vt.row_links(line.first_row + row) {
            let start = before + usize::from(run.start);
            let end = before + usize::from(run.end);
            match links.last_mut() {
                Some((span, last)) if span.end == start && *last == uri => span.end = end,
                _ => links.push((Span { start, end }, uri)),
            }
        }
    }
    let named = links.into_iter();
    named
        .filter_map(|(span, uri)| Some((span, subject(&uri)?)))
        .collect()
}

fn screen_row(vt: &mut attn_term::Vt, row: u32) -> Vec<Ends> {
    vt.row_cells(row)
        .iter()
        .map(|t| Some((t.chars().next()?, t.chars().next_back()?)))
        .collect()
}
