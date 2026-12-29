use attn_term::links::extent;
use attn_term::markdown::{Line, styled_markdown};
use attn_term::selection::{Anchor, Point, Selection, clean_lines, join_wrapped_lines, word_at};
use attn_term::{Mark, Overlay, OverlayKind, Vt};
use attn_ui::colors::TerminalColors;

use super::annotating::Miss;
use super::{Term, Terminals};

#[derive(Default)]
pub(super) struct View {
    selection: Option<Selection>,
    mark: Option<Mark>,
    pub(super) selected: Option<String>,
    anchor: Option<Anchor>,
    pub(super) selecting: Option<Selecting>,
    pub(super) block: Option<u64>,
    pub(super) hover: Option<super::links::Hover>,
    pub(super) ids: Option<Vec<super::ids::Found>>,
}

impl View {
    fn select(&mut self, selection: Option<Selection>, vt: &mut Vt) {
        self.mark = selection.and_then(|s| vt.mark(s.start.row, 0));
        self.selection = selection;
    }

    pub(super) fn select_command(
        &mut self,
        selection: Selection,
        command: Option<String>,
        vt: &mut Vt,
    ) {
        self.select(Some(selection), vt);
        self.selected = command;
    }

    fn selection(&mut self) -> Option<Selection> {
        let selection = self.selection?;
        let Some(row) = self
            .mark
            .as_ref()
            .map_or(Some(selection.start.row), Mark::row)
        else {
            self.selection = None;
            self.mark = None;
            return None;
        };
        let moved = |p: Point| Point {
            row: (i64::from(p.row) + i64::from(row) - i64::from(selection.start.row)).max(0) as u32,
            ..p
        };
        let now = Selection {
            start: moved(selection.start),
            end: moved(selection.end),
        };
        self.selection = Some(now);
        Some(now)
    }
}

pub(crate) enum Release {
    Nothing,
    Click,
    Copied(String),
    Opened(String),
    Anchored(super::annotating::Anchor),
    Missed(super::annotating::Miss, Option<String>),
}

pub(super) struct Selecting {
    from: (f32, f32),
    anchor_col: u16,
    dragged: bool,
    annotating: bool,
    on_mark: Option<String>,
}

impl Terminals {
    pub(crate) fn select_press(
        &mut self,
        id: &str,
        at: (f32, f32),
        clicks: u32,
        alt: bool,
    ) -> Option<String> {
        let metrics = self.metrics();
        let term = self.panes.get_mut(id)?;
        let (col, row) = selection_cell(term, &metrics, at)?;
        let row = term.vt.view_top() + u32::from(row);
        term.view.anchor = None;
        self.undrawn = true;
        let cols = term.vt.size().0;
        let selection = match clicks {
            2 => {
                let (start, end) = word_at(&term.vt.link_row(row).cells, col)?;
                Selection::at(row, start, end)
            }
            3 => {
                let total = term.vt.history() + u32::from(term.vt.size().1);
                let (first, last) = extent(row, total, |r| term.vt.row_continues(r));
                Selection {
                    start: Point { row: first, col: 0 },
                    end: Point {
                        row: last,
                        col: cols,
                    },
                }
            }
            _ => {
                let annotating = alt && term.marking.is_some();
                let on_mark = term
                    .marking
                    .as_mut()
                    .filter(|_| alt)
                    .and_then(|m| m.mark_at(&mut term.vt, row, col));
                term.view.selected = None;
                term.view.selecting = Some(Selecting {
                    from: at,
                    anchor_col: col,
                    dragged: false,
                    annotating,
                    on_mark,
                });
                term.view
                    .select(Some(Selection::at(row, col, col)), &mut term.vt);
                return None;
            }
        };
        term.view.selecting = None;
        term.view.select(Some(selection), &mut term.vt);
        let text = text_of(term, selection);
        term.view.selected = (!text.is_empty()).then(|| text.clone());
        term.view.selected.clone()
    }

    pub(crate) fn select_drag(&mut self, id: &str, at: (f32, f32)) {
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(id) else {
            return;
        };
        let Some(selecting) = &mut term.view.selecting else {
            return;
        };
        if !selecting.dragged {
            let (dx, dy) = (at.0 - selecting.from.0, at.1 - selecting.from.1);
            let threshold = metrics.cell_w * 0.5;
            if dx * dx + dy * dy < threshold * threshold {
                return;
            }
            selecting.dragged = true;
        }
        let anchor_col = selecting.anchor_col;
        let Some((col, row)) = selection_cell(term, &metrics, at) else {
            return;
        };
        let row = term.vt.view_top() + u32::from(row);
        if let Some(mut selection) = term.view.selection() {
            let anchor = Point {
                row: selection.start.row,
                col: anchor_col,
            };
            let current = Point { row, col };
            if current < anchor {
                selection.start.col = anchor.col.saturating_add(1);
                selection.end = current;
            } else {
                selection.start.col = anchor.col;
                selection.end = Point {
                    row: current.row,
                    col: current.col.saturating_add(1),
                };
            }
            term.view.selection = Some(selection);
            self.undrawn = true;
        }
    }

    pub(crate) fn select_release(&mut self, id: &str) -> Release {
        let Some(term) = self.panes.get_mut(id) else {
            return Release::Nothing;
        };
        let Some(selecting) = term.view.selecting.take() else {
            return Release::Nothing;
        };
        if !selecting.dragged {
            term.view.select(None, &mut term.vt);
            self.undrawn = true;
            return selecting.on_mark.map_or(Release::Click, Release::Opened);
        }
        let Some(selection) = term.view.selection() else {
            return Release::Nothing;
        };
        let miss = match term.marking.as_mut().filter(|_| selecting.annotating) {
            Some(marking) => match marking.anchor(&mut term.vt, selection) {
                Some(anchor) => {
                    term.view.select(None, &mut term.vt);
                    term.view.selected = None;
                    self.undrawn = true;
                    return Release::Anchored(anchor);
                }
                None if marking.has_messages() => Some(Miss::OutsideMessages),
                None => Some(Miss::NoMessages),
            },
            None => None,
        };
        let text = text_of(term, selection);
        term.view.selected = (!text.is_empty()).then(|| text.clone());
        match miss {
            Some(miss) => Release::Missed(miss, term.view.selected.clone()),
            None if text.is_empty() => Release::Click,
            None => Release::Copied(text),
        }
    }

    pub fn view_state(&mut self, id: &str) -> Option<serde_json::Value> {
        let term = self.current(id)?;
        let overlays: Vec<serde_json::Value> = term
            .grid
            .overlays()
            .iter()
            .map(|o| {
                serde_json::json!({
                    "row": o.row,
                    "cols": [o.cols.0, o.cols.1],
                    "kind": format!("{:?}", o.kind),
                    "color": attn_ui::colors::to_hex(o.color),
                    "alpha": o.alpha,
                })
            })
            .collect();
        let (images, top) = term.grid.images();
        let images: Vec<serde_json::Value> = images
            .iter()
            .map(|image| {
                let p = image.placed;
                serde_json::json!({
                    "image": p.image_id,
                    "placement": p.placement_id,
                    "generation": p.generation,
                    "row": i64::from(p.row) - i64::from(top),
                    "col": p.col,
                    "offset": p.offset,
                    "size": [p.pixel_width, p.pixel_height],
                    "source": p.source,
                    "z": p.z,
                    "pixels": [image.picture.width, image.picture.height],
                })
            })
            .collect();
        Some(serde_json::json!({
            "cursor": term.grid.cursor.map(|c| [c.col, c.row]),
            "caret": term.caret.get(),
            "overlays": overlays,
            "images": images,
            "scrolled_back": term.scrolled_back,
            "copies": term.view.selected,
            "block": term.view.block,
            "annotations": term.marking.as_ref().map(super::annotating::Marking::state),
        }))
    }

    pub(crate) fn copy_text(&mut self, id: &str) -> Option<String> {
        if let Some(text) = self.panes.get(id)?.view.selected.clone() {
            return Some(text);
        }
        let block = self.block_id(id)?;
        self.block_text(id, block, super::blocks::Part::Whole)
    }

    pub(crate) fn copy_markdown(&mut self, id: &str) -> Option<String> {
        let term = self.panes.get_mut(id)?;
        let selection = term.view.selection()?;
        let cols = term.vt.size().0;
        let lines: Vec<Line> = selection
            .rows(cols)
            .map(|(row, span)| {
                let wrapped = term.vt.row_continues(row);
                Line::of_cells(term.vt.row_looks(row, span), wrapped)
            })
            .collect();
        Some(styled_markdown(&lines)).filter(|text| !text.is_empty())
    }

    pub(crate) fn click(&mut self, id: &str, at: (f32, f32)) {
        let metrics = self.metrics();
        let Some(term) = self.panes.get_mut(id) else {
            return;
        };
        let Some((_, row)) = selection_cell(term, &metrics, at) else {
            return;
        };
        let row = term.vt.view_top() + u32::from(row);
        let before = term.view.block;
        Terminals::select_block_at(term, row);
        self.undrawn |= before != term.view.block || term.view.selection.is_some();
    }

    pub(super) fn scroll_view(term: &mut Term, lines: i32) -> bool {
        let back = term.vt.scrolled_back();
        let history = term.vt.history();
        let next = (i64::from(back) - i64::from(lines)).clamp(0, i64::from(history)) as u32;
        if (next == 0 && lines > 0) || (next == history && lines < 0) {
            term.pointer.wheel = Default::default();
        }
        if next == back {
            return false;
        }
        term.vt.scroll_back_to(next);
        Terminals::hover_moved(term);
        true
    }

    pub(super) fn anchor_selection(term: &mut Term) {
        if term.view.anchor.is_some() {
            return;
        }
        let Some(selection) = term.view.selection() else {
            return;
        };
        let text = text_of(term, selection);
        if text.is_empty() {
            return;
        }
        term.view.selected = Some(text);
        let cols = term.vt.size().0;
        let vt = &mut term.vt;
        term.view.anchor = Anchor::new(selection, |row| {
            vt.row_text(row, 0..cols).trim_end().to_owned()
        });
    }

    pub(super) fn wrote(term: &mut Term) {
        if let Some(marking) = term.marking.as_mut() {
            marking.wrote();
        }
        Terminals::hover_moved(term);
        Terminals::read_prompts(term);
        let Some(anchor) = &term.view.anchor else {
            return;
        };
        let (cols, rows) = term.vt.size();
        let top = term.vt.view_top();
        let lines: Vec<String> = (0..u32::from(rows))
            .map(|row| term.vt.row_text(top + row, 0..cols).trim_end().to_owned())
            .collect();
        let found = anchor.find(&lines, top, cols);
        term.view.select(found, &mut term.vt);
    }

    pub(super) fn forget_screen(term: &mut Term) {
        term.view = View::default();
        term.command_changed |= Terminals::command_runs(term);
        term.blocks = Default::default();
        term.placements = Default::default();
        if let Some(marking) = term.marking.as_mut() {
            marking.forget_rows();
        }
    }

    pub(super) fn overlays(
        term: &mut Term,
        theme: &TerminalColors,
        finding: Option<&super::find::Finding>,
    ) -> Vec<Overlay> {
        let mut overlays = Terminals::block_overlays(term, theme);
        overlays.extend(Terminals::find_overlays(term, finding, theme));
        overlays.extend(Terminals::selection_overlays(term, theme));
        overlays.extend(Terminals::link_overlays(term, theme));
        overlays.extend(Terminals::annotation_overlays(term, theme));
        overlays
    }

    fn selection_overlays(term: &mut Term, theme: &TerminalColors) -> Vec<Overlay> {
        let Some(selection) = term.view.selection() else {
            return Vec::new();
        };
        let (cols, rows) = term.vt.size();
        let top = term.vt.view_top();
        let color = theme.selection;
        selection
            .rows(cols)
            .filter(|(row, _)| (top..top + u32::from(rows)).contains(row))
            .map(|(row, span)| Overlay {
                row: (row - top) as u16,
                cols: (span.start, span.end),
                color,
                alpha: 255,
                kind: OverlayKind::Wash,
            })
            .collect()
    }
}

pub(super) fn selection_cell(
    term: &mut Term,
    metrics: &attn_term::Metrics,
    at: (f32, f32),
) -> Option<(u16, u16)> {
    let (slot, scale) = term.layout.slot?;
    metrics.cell_in(term.vt.size(), slot, scale, at)
}

fn text_of(term: &mut Term, selection: Selection) -> String {
    let cols = term.vt.size().0;
    let lines = join_wrapped_lines(
        selection
            .rows(cols)
            .map(|(row, span)| (term.vt.row_text(row, span), term.vt.row_continues(row))),
    );
    clean_lines(&lines).join("\n")
}
