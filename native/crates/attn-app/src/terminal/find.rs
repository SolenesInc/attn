use attn_term::{Found, Mark, Overlay, OverlayKind, Vt};
use attn_ui::colors::TerminalColors;
use rune::{TextEdit, Tx};

use super::{Term, Terminals};

/// The yellow find matches are washed in.
/// A match's wash, 0.28 of the yellow.
const MATCH_WASH: u8 = 71;
/// The focused match's wash, 0.6 of the yellow.
const FOCUSED_WASH: u8 = 153;

#[derive(Default)]
pub(crate) struct Finding {
    pub(crate) query: TextEdit,
    pub(crate) open: bool,
    pub(crate) case: bool,
    matches: Vec<Found>,
    focused: Option<usize>,
    focused_at: Option<Mark>,
    pub(crate) height: Option<f32>,
}

impl Finding {
    pub(crate) fn count(&self) -> String {
        match self.focused {
            Some(at) if !self.matches.is_empty() => format!("{}/{}", at + 1, self.matches.len()),
            _ => "0/0".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Shown {
    id: String,
    query: String,
    caret: (usize, usize),
    focused: bool,
    case: bool,
    count: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Toward {
    Older,
    Newer,
}

impl Terminals {
    pub(crate) fn open_find(&mut self, id: &str, tx: &mut Tx) {
        if !self.panes.contains_key(id) {
            return;
        }
        self.filters.remove(id);
        let finding = self.finds.entry(id.to_owned()).or_default();
        finding.open = true;
        finding.query.anchor = 0;
        finding.query.focus = finding.query.text.len();
        finding.query.focused = true;
        tx.focus_and_reveal(find_field_key(id), false);
        self.find_again(id, true);
    }

    pub(crate) fn finding(&self, id: &str) -> Option<&Finding> {
        self.finds.get(id).filter(|f| f.open)
    }

    pub(crate) fn bars_height(&self, id: &str) -> Option<f32> {
        self.finding(id)
            .and_then(|f| f.height)
            .or_else(|| self.filtering(id).and_then(|f| f.height))
    }

    pub(crate) fn bars_laid_out(&mut self, id: &str, height: f32) -> bool {
        let stood = if let Some(finding) = self.finds.get_mut(id).filter(|f| f.open) {
            &mut finding.height
        } else if let Some(filtering) = self.filters.get_mut(id).filter(|f| f.open) {
            &mut filtering.height
        } else {
            return false;
        };
        stood.replace(height) != Some(height)
    }

    pub(crate) fn find_bars(&self) -> Vec<Shown> {
        let mut bars: Vec<Shown> = self
            .finds
            .iter()
            .filter(|(_, f)| f.open)
            .map(|(id, f)| Shown {
                id: id.clone(),
                query: f.query.text.clone(),
                caret: (f.query.anchor, f.query.focus),
                focused: f.query.focused,
                case: f.case,
                count: f.count(),
            })
            .collect();
        bars.sort_by(|a, b| a.id.cmp(&b.id));
        bars
    }

    pub(crate) fn find_query(&mut self, id: &str) -> &mut TextEdit {
        &mut self.finds.entry(id.to_owned()).or_default().query
    }

    pub(crate) fn find_edited(&mut self, id: &str) {
        if let Some(finding) = self.finds.get_mut(id) {
            finding.focused = None;
            finding.focused_at = None;
        }
        self.find_again(id, true);
    }

    pub(crate) fn toggle_find_case(&mut self, id: &str) {
        if let Some(finding) = self.finds.get_mut(id) {
            finding.case = !finding.case;
            finding.focused = None;
            finding.focused_at = None;
        }
        self.find_again(id, true);
    }

    pub(crate) fn step_find(&mut self, id: &str, toward: Toward) {
        let (Some(finding), Some(term)) = (self.finds.get_mut(id), self.panes.get_mut(id)) else {
            return;
        };
        let len = finding.matches.len();
        if len == 0 {
            return;
        }
        let next = match (finding.focused, toward) {
            (None, _) => len - 1,
            (Some(at), Toward::Older) => (at + len - 1) % len,
            (Some(at), Toward::Newer) => (at + 1) % len,
        };
        focus(finding, &mut term.vt, Some(next));
        show(term, finding.matches[next]);
        self.undrawn = true;
    }

    pub(crate) fn close_find(&mut self, id: &str, tx: &mut Tx) {
        if let Some(finding) = self.finds.get_mut(id) {
            finding.open = false;
            finding.matches.clear();
            finding.focused = None;
            finding.focused_at = None;
        }
        if let Some(term) = self.panes.get_mut(id) {
            term.vt.find("");
        }
        self.undrawn = true;
        tx.blur();
    }

    pub(super) fn refind(&mut self) -> bool {
        let open: Vec<String> = self
            .finds
            .iter()
            .filter(|(_, f)| f.open)
            .map(|(id, _)| id.clone())
            .collect();
        let mut changed = false;
        for id in open {
            let before = self.finds.get(&id).map(Finding::count);
            self.find_again(&id, false);
            changed |= self.finds.get(&id).map(Finding::count) != before;
        }
        changed
    }

    fn find_again(&mut self, id: &str, show_focused: bool) {
        let (Some(finding), Some(term)) = (self.finds.get_mut(id), self.panes.get_mut(id)) else {
            return;
        };
        let query = finding.query.text.clone();
        term.vt.find(&query);
        let kept = finding.focused_at.as_ref().and_then(Mark::point);
        let mut matches = term.vt.found();
        matches.reverse();
        if finding.case {
            matches.retain(|m| text_of(&mut term.vt, *m) == query);
        }
        let newest = matches.len().checked_sub(1);
        let focused = kept
            .and_then(|(row, col)| {
                matches
                    .iter()
                    .position(|m| (m.start_row, m.start_col) == (row, col))
            })
            .or(newest);
        finding.matches = matches;
        focus(finding, &mut term.vt, focused);
        if show_focused && let Some(at) = finding.focused {
            show(term, finding.matches[at]);
        }
        self.undrawn = true;
    }

    pub(super) fn find_overlays(
        term: &mut Term,
        finding: Option<&Finding>,
        theme: &TerminalColors,
    ) -> Vec<Overlay> {
        let Some(finding) = finding.filter(|f| f.open) else {
            return Vec::new();
        };
        let (cols, rows) = term.vt.size();
        let top = term.vt.view_top();
        let shown = top..top + u32::from(rows);
        let mut overlays = Vec::new();
        for (i, m) in finding.matches.iter().enumerate() {
            if m.end_row < shown.start || m.start_row >= shown.end {
                continue;
            }
            let alpha = if finding.focused == Some(i) {
                FOCUSED_WASH
            } else {
                MATCH_WASH
            };
            for (row, span) in spans(*m, cols) {
                if shown.contains(&row) {
                    overlays.push(Overlay {
                        row: (row - top) as u16,
                        cols: span,
                        color: theme.find,
                        alpha,
                        kind: OverlayKind::Wash,
                    });
                }
            }
        }
        overlays
    }
}

fn focus(finding: &mut Finding, vt: &mut Vt, at: Option<usize>) {
    finding.focused = at;
    finding.focused_at = at
        .map(|at| finding.matches[at])
        .and_then(|m| vt.mark(m.start_row, m.start_col));
}

pub(crate) fn find_field_key(id: &str) -> String {
    format!("terminal.{id}.find.field")
}

fn spans(m: Found, cols: u16) -> impl Iterator<Item = (u32, (u16, u16))> {
    (m.start_row..=m.end_row).map(move |row| {
        let from = if row == m.start_row { m.start_col } else { 0 };
        let to = if row == m.end_row {
            m.end_col + 1
        } else {
            cols
        };
        (row, (from, to))
    })
}

fn text_of(vt: &mut Vt, m: Found) -> String {
    let cols = vt.size().0;
    spans(m, cols)
        .map(|(row, (from, to))| vt.row_text(row, from..to))
        .collect()
}

fn show(term: &mut Term, m: Found) {
    let rows = u32::from(term.vt.size().1);
    let top = term.vt.view_top();
    if (top..top + rows).contains(&m.start_row) {
        return;
    }
    Terminals::scroll_to_row(term, m.start_row);
}
