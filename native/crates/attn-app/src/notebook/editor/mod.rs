pub(crate) mod attribution;
pub(crate) mod doc;
pub(crate) mod find;
mod keys;
pub(crate) mod margin;
pub(crate) mod markdown;
mod sideways;
mod table;
mod table_view;
mod view;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use attn_ui::system::Reading;
use rune::text::{Affinity, MeasuredLayout, Span};
use rune_kit::syntax::Highlight;

pub(crate) use doc::{Doc, Kind, Pos};
pub(crate) use keys::{on_key, paste};
pub(crate) use view::{press_outside, pressed, view};

use markdown::{BlockMarks, InlineMarks, LineKind, Marks, Shown};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Along {
    LineStart,
    LineEnd,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    Left,
    Right,
    Back,
    Forward,
}

#[derive(Debug)]
pub(crate) struct Hanging {
    pub(crate) source: std::ops::Range<usize>,
    pub(crate) at: [f32; 2],
    pub(crate) rtl: bool,
}

/// How far a code block's band reaches past its text on each side.
pub(crate) const CODE_BAND_INSET: f32 = 16.0;

/// How far a code block's band reaches above its text.
pub(crate) const CODE_BAND_TOP: f32 = 6.0;

pub(super) fn range_has_line(sorted: &[usize], lines: &std::ops::Range<usize>) -> bool {
    let idx = sorted.partition_point(|&l| l < lines.start);
    sorted.get(idx).is_some_and(|&l| l < lines.end)
}

pub(crate) fn room_for_whole_lines(lines: f32) -> f32 {
    (lines + 1.0) * Reading::Text.written().line_px()
}

#[derive(Clone, Copy)]
pub(crate) struct Fit {
    width: f32,
    page_width: f32,
    widest_block: f32,
    gutter: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Editor {
    pub(crate) doc: Doc,
    pub(crate) focused: bool,
    pub(crate) dragging: bool,
    pub(crate) drag_marks: Option<(usize, Marks)>,
    pub(crate) editing_block: Option<u64>,
    pub(crate) table_edit: Option<table::TableEdit>,
    pub(crate) width: f32,
    pub(crate) page_width: f32,
    pub(crate) widest_block: f32,
    pub(crate) laid_out: bool,
    pub(crate) gutter: f32,
    pub(crate) visible_rows: std::ops::Range<usize>,
    pub(crate) preedit: Option<String>,
    pub(crate) missing: std::collections::BTreeSet<String>,
    dir: String,
    pub(crate) checked: std::collections::BTreeSet<String>,
    pub(crate) links_revision: Option<u64>,
    pub(crate) links_generation: u64,
    pub(crate) find: Option<find::Find>,
    pub(crate) attribution: attribution::Attribution,
    pub(crate) margin: margin::Margin,
    /// What the text is written in when no document stands behind it, as in a part of a module's
    /// screen: there is nothing to comment on, review or share, and Tab leaves the editor.
    alone: Option<attn_tile::Language>,
    kinds: (u64, Vec<LineKind>, Vec<u8>, Option<String>),
    code_highlights: RefCell<CodeHighlightCache>,
    sideways: sideways::Sideways,
    annotation_cache: RefCell<AnnotationCache>,
}

const MAX_HIGHLIGHT_BYTES: usize = 128 * 1024; // matches rune-kit syntax MAX_SOURCE
const CODE_HIGHLIGHT_BLOCKS_CAP: usize = 16; // visible + recent code blocks per editor; evicts LRU on scroll

#[derive(Clone, Debug)]
struct CachedCodeBlock {
    lang: String,
    source: String,
    line_starts: Vec<usize>,
    highlights: Rc<[Highlight]>,
    last_used: u64,
}

#[derive(Clone, Debug, Default)]
struct CodeHighlightCache {
    tick: u64,
    blocks: HashMap<u64, CachedCodeBlock>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LineMark {
    pub(crate) id: String,
    pub(crate) cols: std::ops::Range<usize>,
    pub(crate) deletion: bool,
}

#[derive(Clone, Debug, Default)]
struct AnnotationCache {
    key: Option<(crate::markdown::drafts::Source, u64)>,
    painted: Vec<crate::markdown::drafts::Painted>,
    by_line: BTreeMap<usize, Rc<[LineMark]>>,
}

impl AnnotationCache {
    fn clear(&mut self) {
        self.key = None;
        self.painted.clear();
        self.by_line.clear();
    }

    fn carry(&mut self, edits: Option<&[(usize, usize, usize)]>, lines: &[String]) {
        if self.key.is_none() {
            return;
        }
        let Some(edits) = edits else {
            self.clear();
            return;
        };
        if edits.is_empty() {
            return;
        }
        let mut changed = false;
        for &(at, del, ins) in edits {
            for painted in &mut self.painted {
                for range in &mut painted.source {
                    if at + del <= range.start {
                        range.start = range.start - del + ins;
                        range.end = range.end - del + ins;
                        changed = true;
                    } else if at >= range.end {
                        continue;
                    } else if at >= range.start && at + del <= range.end {
                        range.end = range.end - del + ins;
                        if range.start >= range.end {
                            self.clear();
                            return;
                        }
                        changed = true;
                    } else {
                        self.clear();
                        return;
                    }
                }
            }
        }
        if changed {
            self.by_line = index_painted_by_line(lines, &self.painted);
        }
    }
}

fn kinds_of(
    doc: &Doc,
    alone: Option<attn_tile::Language>,
) -> (u64, Vec<LineKind>, Vec<u8>, Option<String>) {
    if let Some(attn_tile::Language::Code(_)) = alone {
        let all = 0..doc.len();
        let code = vec![LineKind::Code { lines: all.clone() }; all.len()];
        return (doc.revision, code, vec![0; all.len()], None);
    }
    let parsed = markdown::kinds(doc.lines());
    let depths = markdown::list_depths(doc.lines(), &parsed);
    let title = crate::sidebar::model::document_title_lines(doc.lines().iter().map(String::as_str));
    (doc.revision, parsed, depths, title)
}

impl Editor {
    pub(crate) fn new(text: &str) -> Editor {
        Editor::over(Doc::new(text), None)
    }

    pub(crate) fn alone(text: &str, language: attn_tile::Language) -> Editor {
        Editor::over(Doc::new(text), Some(language))
    }

    /// The same editor over another text, laid out as this one is.
    pub(crate) fn with_text(&self, text: &str) -> Editor {
        let mut editor = Editor::over(Doc::new(text), self.alone);
        if let Some(fit) = self.fit() {
            editor.fit_as(fit);
            editor.laid_out = true;
        }
        editor
    }

    fn over(doc: Doc, alone: Option<attn_tile::Language>) -> Editor {
        let kinds = kinds_of(&doc, alone);
        Editor {
            doc,
            focused: false,
            dragging: false,
            drag_marks: None,
            editing_block: None,
            table_edit: None,
            width: 600.0,
            page_width: 600.0,
            widest_block: f32::INFINITY,
            laid_out: false,
            gutter: 0.0,
            visible_rows: 0..0,
            preedit: None,
            missing: Default::default(),
            dir: String::new(),
            checked: Default::default(),
            links_revision: None,
            links_generation: 0,
            find: None,
            attribution: attribution::Attribution::default(),
            margin: margin::Margin::default(),
            alone,
            kinds,
            code_highlights: RefCell::new(CodeHighlightCache::default()),
            sideways: Default::default(),
            annotation_cache: RefCell::new(AnnotationCache::default()),
        }
    }

    pub(crate) fn in_folder(mut self, dir: &str) -> Editor {
        self.dir = dir.to_owned();
        self
    }

    pub(crate) fn text(&self) -> String {
        self.doc.text()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.doc.len() == 1 && self.doc.line(0).is_empty() && self.preedit.is_none()
    }

    pub(crate) fn is_document(&self) -> bool {
        self.alone.is_none()
    }

    /// The language of a text that is code from its first line to its last.
    pub(crate) fn code_language(&self) -> Option<Option<&'static str>> {
        match self.alone {
            Some(attn_tile::Language::Code(language)) => Some(language),
            _ => None,
        }
    }

    /// Whether what is selected shows: in a document also after the person left it.
    fn shows_selection(&self) -> bool {
        self.focused || self.is_document()
    }

    pub(crate) fn dir(&self) -> &str {
        &self.dir
    }

    /// The width its page was laid out at, once it was.
    pub(crate) fn fit(&self) -> Option<Fit> {
        self.laid_out.then_some(Fit {
            width: self.width,
            page_width: self.page_width,
            widest_block: self.widest_block,
            gutter: self.gutter,
        })
    }

    pub(crate) fn fit_as(&mut self, fit: Fit) {
        self.width = fit.width;
        self.page_width = fit.page_width;
        self.widest_block = fit.widest_block;
        self.gutter = fit.gutter;
    }

    pub(super) fn wide_width(&self) -> f32 {
        if self.page_width > 1.0 {
            self.page_width
        } else {
            attn_ui::system::WRITTEN_MEASURE
        }
        .min(self.widest_block)
        .floor()
    }

    pub(crate) fn kinds(&self) -> &[LineKind] {
        &self.kinds.1
    }

    pub(crate) fn list_depth(&self, line: usize) -> u8 {
        self.kinds.2.get(line).copied().unwrap_or(0)
    }

    pub(crate) fn document_title(&self) -> Option<&str> {
        self.kinds.3.as_deref()
    }

    pub(crate) fn refresh(&mut self) {
        if self.kinds.0 != self.doc.revision {
            self.kinds = kinds_of(&self.doc, self.alone);
            self.sideways.keep_only(&self.doc.ids());
            let edits = self.doc.take_edits();
            self.annotation_cache
                .borrow_mut()
                .carry(edits.as_deref(), self.doc.lines());
            let doc = &self.doc;
            self.margin
                .carry_edits(edits.as_deref(), |off| doc.offset(doc.pos(off)));
            if !self.margin.tracks_edits() && self.annotation_cache.borrow().key.is_none() {
                self.doc.set_track_edits(false);
            }
        }
        if margin::selected_range(self).is_none() {
            self.margin.menu = None;
        }
        self.sync_editing_block();
        self.sync_table_edit();
    }

    pub(crate) fn table_grid_active(&self) -> bool {
        self.table_edit
            .as_ref()
            .is_some_and(|te| self.editing_block == Some(te.block_id))
    }

    pub(crate) fn is_table_grid_shown(
        &self,
        lines: &std::ops::Range<usize>,
        match_lines: &[usize],
    ) -> bool {
        let block_id = self.doc.id(lines.start);
        self.editing_block == Some(block_id)
            && self
                .table_edit
                .as_ref()
                .is_some_and(|te| te.block_id == block_id)
            && !range_has_line(match_lines, lines)
    }

    pub(crate) fn table_edit_lines(&self) -> Option<std::ops::Range<usize>> {
        let block_id = self.table_edit.as_ref()?.block_id;
        let start = self.doc.ids().iter().position(|&id| id == block_id)?;
        match self.kinds().get(start)? {
            LineKind::Table { lines, .. } => Some(lines.clone()),
            _ => None,
        }
    }

    pub(crate) fn active_table_cell_key(&self, editor_key: &str) -> Option<String> {
        let te = self
            .table_edit
            .as_ref()
            .filter(|te| self.editing_block == Some(te.block_id))?;
        Some(table::cell_key(editor_key, te.block_id, te.row, te.col))
    }

    pub(crate) fn can_open_table_grid(&self, lines: &std::ops::Range<usize>) -> bool {
        !self.doc.read_only && table::TableModel::parse(&self.doc.lines()[lines.clone()]).is_some()
    }

    pub(crate) fn open_table_grid(&mut self, block_start: usize, row: usize, col: usize) -> bool {
        if self.doc.read_only {
            return false;
        }
        let Some(LineKind::Table { lines, .. }) = self.kinds().get(block_start).cloned() else {
            return false;
        };
        let Some(model) = table::TableModel::parse(&self.doc.lines()[lines.clone()]) else {
            return false;
        };
        let block_id = self.doc.id(lines.start);
        self.editing_block = Some(block_id);
        self.focused = false;
        let at = Pos::new(lines.start, 0);
        self.doc.select(at, at);
        let avail = self.wide_width();
        self.table_edit = Some(table::TableEdit::new(
            block_id,
            model,
            row,
            col,
            self.doc.revision,
            avail,
        ));
        true
    }

    pub(crate) fn open_table_raw(&mut self, block_start: usize, caret: Pos) {
        let clamped_start = block_start.min(self.doc.len().saturating_sub(1));
        self.table_edit = None;
        self.editing_block = Some(self.doc.id(clamped_start));
        self.focused = true;
        let caret = self.doc.clamp(caret);
        self.doc.select(caret, caret);
        self.sync_editing_block();
    }

    pub(crate) fn clear_table_cell_selection(&mut self) {
        if let Some(te) = self.table_edit.as_mut() {
            te.cell.anchor = te.cell.focus;
        }
    }

    pub(crate) fn realign_table(&mut self, now: f64) {
        let should = self.table_edit.as_ref().is_some_and(|te| te.dirty);
        if !should {
            return;
        }
        let Some(lines) = self.table_edit_lines() else {
            return;
        };
        if let Some(te) = self.table_edit.as_mut() {
            te.trim_active_cell();
            te.dirty = false;
        }
        table_view::write_back(self, lines, Kind::Typing, true, now);
    }

    pub(crate) fn commit_table_cell(&mut self, now: f64) -> bool {
        let Some(lines) = self.table_edit_lines() else {
            return false;
        };
        let avail = self.wide_width();
        let (r, c, value, merge) = {
            let Some(te) = self.table_edit.as_mut() else {
                return false;
            };
            if te.model.rows[te.row][te.col] == te.cell.text {
                return false;
            }
            let value = te.cell.text.clone();
            te.model.rows[te.row][te.col] = value.clone();
            te.bump_row(te.row);
            te.sync_active_raw_fit(avail);
            (te.row, te.col, value, te.cell_edited)
        };
        let line_idx = if r == 0 {
            lines.start
        } else {
            lines.start + r + 1
        };
        let prev_rev = self.doc.revision;
        let escaped = table::escape_cell(&value);
        let span = self
            .doc
            .lines()
            .get(line_idx)
            .and_then(|line| table::cell_spans(line).into_iter().nth(c));
        match span {
            Some(span) => {
                let start = Pos::new(lines.start, 0);
                self.doc.replace_minimal(
                    (Pos::new(line_idx, span.start), Pos::new(line_idx, span.end)),
                    &escaped,
                    start,
                    (Kind::Typing, merge),
                    now,
                );
                if let Some(te) = self.table_edit.as_mut() {
                    te.synced_rev = self.doc.revision;
                    if self.doc.revision != prev_rev {
                        te.cell_edited = true;
                        te.dirty = true;
                    }
                }
                self.refresh();
            }
            None => {
                table_view::write_back(self, lines, Kind::Typing, merge, now);
                if let Some(te) = self.table_edit.as_mut()
                    && self.doc.revision != prev_rev
                {
                    te.cell_edited = true;
                    te.dirty = false;
                }
            }
        }
        self.doc.revision != prev_rev
    }

    pub(crate) fn mutate_table(&mut self, now: f64, f: impl FnOnce(&mut table::TableEdit, f32)) {
        let Some(lines) = self.table_edit_lines() else {
            return;
        };
        let avail = self.wide_width();
        let Some(te) = self.table_edit.as_mut() else {
            return;
        };
        let trimmed = te.trim_active_cell();
        if te.cell_edited || trimmed {
            te.remeasure_active_cell();
            te.cell_edited = false;
        }
        f(te, avail);
        te.bump_structure();
        te.cell_edited = false;
        te.dirty = false;
        table_view::write_back(self, lines, Kind::Other, false, now);
    }

    pub(crate) fn table_cell_selection(&self) -> Option<std::ops::Range<usize>> {
        let te = self
            .table_edit
            .as_ref()
            .filter(|te| self.editing_block == Some(te.block_id))?;
        let (a, b) = (
            te.cell.anchor.min(te.cell.focus),
            te.cell.anchor.max(te.cell.focus),
        );
        if a >= b {
            return None;
        }
        let selected = te.cell.text.get(a..b)?;
        if !selected.chars().any(|c| !c.is_whitespace()) {
            return None;
        }
        let lead = te.cell.text.len() - te.cell.text.trim_start().len();
        let trimmed_len = te.cell.text.trim().len();
        let u_start = a.saturating_sub(lead).min(trimmed_len);
        let u_end = b.saturating_sub(lead).min(trimmed_len);
        let lines = self.table_edit_lines()?;
        let line_idx = if te.row == 0 {
            lines.start
        } else {
            lines.start + te.row + 1
        };
        let line = self.doc.lines().get(line_idx)?;
        let cols = table::cell_selection_in_line(line, te.col, u_start..u_end)?;
        let base = self.doc.offset(Pos::new(line_idx, 0));
        Some(base + cols.start..base + cols.end)
    }

    fn sync_table_edit(&mut self) {
        let Some((block_id, synced_rev, row, col)) = self
            .table_edit
            .as_ref()
            .map(|te| (te.block_id, te.synced_rev, te.row, te.col))
        else {
            return;
        };
        if self.editing_block != Some(block_id) {
            self.table_edit = None;
            return;
        }
        let Some(lines) = self.table_edit_lines() else {
            self.table_edit = None;
            return;
        };
        if synced_rev != self.doc.revision {
            match table::TableModel::parse(&self.doc.lines()[lines]) {
                Some(model) => {
                    if let Some(te) = self.table_edit.as_mut()
                        && te.matches_model(&model)
                    {
                        te.synced_rev = self.doc.revision;
                        return;
                    }
                    let avail = self.wide_width();
                    let mut next =
                        table::TableEdit::new(block_id, model, row, col, self.doc.revision, avail);
                    if let Some(prev) = self.table_edit.as_ref() {
                        next.col_rev = prev.col_rev.wrapping_add(1);
                    }
                    self.table_edit = Some(next);
                }
                None => self.table_edit = None,
            }
        }
    }

    pub(crate) fn composite_block(&self, line: usize) -> Option<std::ops::Range<usize>> {
        let kinds = self.kinds();
        match kinds.get(line)? {
            LineKind::FrontMatter { card: true, .. } => {
                let start = kinds[..=line]
                    .iter()
                    .rposition(|k| matches!(k, LineKind::FrontMatter { first: true, .. }))
                    .unwrap_or(0);
                let end = kinds[start..]
                    .iter()
                    .position(|k| !matches!(k, LineKind::FrontMatter { .. }))
                    .map_or(kinds.len(), |n| start + n);
                Some(start..end)
            }
            LineKind::Table { lines, .. }
            | LineKind::Details { lines, .. }
            | LineKind::Mermaid { lines, .. } => Some(lines.clone()),
            LineKind::Image { .. } | LineKind::Rule | LineKind::Callout { head: true, .. } => {
                Some(line..line + 1)
            }
            _ => None,
        }
    }

    pub(crate) fn block_open(&self, lines: &std::ops::Range<usize>) -> bool {
        let block_id = self.doc.id(lines.start);
        if self.editing_block == Some(block_id)
            && self
                .table_edit
                .as_ref()
                .is_some_and(|te| te.block_id == block_id)
        {
            return true;
        }
        (self.margin.annotates(self, lines) && !self.comments_on_drawing(lines))
            || (self.selection_in_use()
                && self.selection_meets(lines)
                && (self.doc.anchor != self.doc.caret || self.editing_block == Some(block_id)))
    }

    fn comments_on_drawing(&self, lines: &std::ops::Range<usize>) -> bool {
        !self.doc.has_selection()
            && matches!(
                self.kinds().get(lines.start),
                Some(LineKind::Mermaid { .. })
            )
            && self.margin.comment_range.as_ref() == Some(&self.bytes_of(lines))
    }

    fn bytes_of(&self, lines: &std::ops::Range<usize>) -> std::ops::Range<usize> {
        let last = lines.end.saturating_sub(1);
        let end = Pos::new(last, self.doc.line(last).len());
        self.doc.offset(Pos::new(lines.start, 0))..self.doc.offset(end)
    }

    pub(crate) fn selected_drawing(&self) -> Option<std::ops::Range<usize>> {
        let lines = self.collapsed_block_at(self.doc.caret.line)?;
        matches!(
            self.kinds().get(lines.start),
            Some(LineKind::Mermaid { .. })
        )
        .then(|| self.bytes_of(&lines))
    }

    pub(super) fn selection_in_use(&self) -> bool {
        self.focused || self.margin.control_focused || self.margin.menu.is_some()
    }

    pub(super) fn selection_meets(&self, lines: &std::ops::Range<usize>) -> bool {
        let (a, b) = self.doc.range();
        a.line < lines.end && b.line >= lines.start
    }

    pub(crate) fn is_composite_open(
        &self,
        lines: &std::ops::Range<usize>,
        match_lines: &[usize],
    ) -> bool {
        if self.block_open(lines) {
            return true;
        }
        match self.kinds().get(lines.start) {
            Some(LineKind::Table { .. }) => range_has_line(match_lines, lines),
            Some(LineKind::Details { .. }) => {
                self.attribution.shows_in(lines)
                    || self.margin.shows_in(self, lines)
                    || range_has_line(match_lines, lines)
            }
            _ => false,
        }
    }

    pub(crate) fn collapsed_block_at(&self, line: usize) -> Option<std::ops::Range<usize>> {
        let lines = self.composite_block(line)?;
        let match_lines = self.find_match_lines();
        (!self.is_composite_open(&lines, &match_lines)).then_some(lines)
    }

    pub(crate) fn block_selected(&self, lines: &std::ops::Range<usize>) -> bool {
        self.touches(lines) && !self.block_open(lines)
    }

    pub(crate) fn open_block_at(&mut self, block_start: usize, caret: Pos) {
        let clamped_start = block_start.min(self.doc.len().saturating_sub(1));
        if matches!(
            self.kinds().get(clamped_start),
            Some(LineKind::Table { .. })
        ) {
            let block_id = self.doc.id(clamped_start);
            let already_raw = self.editing_block == Some(block_id) && self.table_edit.is_none();
            if !already_raw && self.open_table_grid(clamped_start, 0, 0) {
                return;
            }
        }
        self.focused = true;
        self.editing_block = Some(self.doc.id(clamped_start));
        let caret = self.doc.clamp(caret);
        self.doc.select(caret, caret);
        self.sync_editing_block();
        self.sync_table_edit();
    }

    pub(crate) fn open_block_by_id(&mut self, block_id: u64) {
        if let Some(line) = self.doc.ids().iter().position(|&id| id == block_id) {
            self.open_block_at(line, Pos::new(line, 0));
        }
    }

    pub(crate) fn adopt_editing_block(&mut self) {
        if self.focused
            && self.doc.anchor == self.doc.caret
            && let Some(lines) = self.composite_block(self.doc.caret.line)
        {
            self.editing_block = Some(self.doc.id(lines.start));
        }
    }

    pub(crate) fn close_block(&mut self) -> bool {
        let Some(lines) = self.composite_block(self.doc.caret.line) else {
            return self.editing_block.take().is_some();
        };
        if self.editing_block != Some(self.doc.id(lines.start)) {
            return false;
        }
        self.editing_block = None;
        self.table_edit = None;
        let at = Pos::new(lines.start, 0);
        self.doc.select(at, at);
        true
    }

    pub(crate) fn enter_selected_block(&mut self) -> bool {
        if !self.focused || self.doc.anchor != self.doc.caret {
            return false;
        }
        let Some(lines) = self.collapsed_block_at(self.doc.caret.line) else {
            return false;
        };
        let caret = match self.kinds().get(lines.start) {
            Some(LineKind::FrontMatter { .. } | LineKind::Mermaid { .. }) => {
                Pos::new((lines.start + 1).min(lines.end.saturating_sub(1)), 0)
            }
            Some(LineKind::Callout { head: true, .. }) => {
                Pos::new(lines.start, self.doc.line(lines.start).len())
            }
            _ => Pos::new(lines.start, 0),
        };
        self.enter_block(lines.start, caret);
        true
    }

    pub(crate) fn enter_block(&mut self, block_start: usize, caret: Pos) {
        let marked = self.composite_block(block_start).and_then(|lines| {
            let cache = self.annotation_cache.borrow();
            let (&line, marks) = cache.by_line.range(lines).next()?;
            let start = marks.iter().map(|mark| mark.cols.start).min()?;
            Some(Pos::new(line, start))
        });
        self.open_block_at(block_start, marked.unwrap_or(caret));
    }

    pub(super) fn sync_editing_block(&mut self) {
        let Some(id) = self.editing_block else {
            self.table_edit = None;
            return;
        };
        let stays = (self.focused || self.table_grid_active())
            && self
                .composite_block(self.doc.caret.line)
                .is_some_and(|lines| self.doc.id(lines.start) == id);
        if !stays {
            self.editing_block = None;
            self.table_edit = None;
        }
    }

    fn in_block_prefix(&self, i: usize, line: &str, prefix_end: usize, on_caret: bool) -> bool {
        if matches!(self.kinds()[i], LineKind::Callout { head: true, .. })
            && self.block_open(&(i..i + 1))
        {
            return true;
        }
        if !on_caret || prefix_end == 0 {
            return false;
        }
        let col = self.doc.caret.col;
        col < prefix_end
            || (col == prefix_end
                && prefix_end == line.len()
                && markdown::heading_level(line).is_some())
    }

    pub(super) fn marks_for(&self, i: usize, active: bool) -> Marks {
        if let Some((row, locked)) = self.drag_marks
            && row == i
        {
            return locked;
        }
        if !active {
            return Marks::HIDDEN;
        }
        let on_caret =
            self.doc.anchor == self.doc.caret && !self.dragging && self.doc.caret.line == i;
        let inline = if on_caret {
            InlineMarks::Near(self.doc.caret.col)
        } else {
            InlineMarks::Hidden
        };
        let block = self.block_marks_uncached(i, on_caret);
        Marks { block, inline }
    }

    fn block_marks_uncached(&self, i: usize, on_caret: bool) -> BlockMarks {
        let line = self.doc.line(i);
        let prefix_end = markdown::block_prefix_end(line);
        let in_prefix = self.in_block_prefix(i, line, prefix_end, on_caret);
        if self.gutter > 0.0 {
            if prefix_end == 0 || self.hang_fits(&line[..prefix_end], i) {
                BlockMarks::Hung
            } else if in_prefix {
                BlockMarks::Inline
            } else {
                BlockMarks::Hidden
            }
        } else if in_prefix {
            BlockMarks::Inline
        } else {
            BlockMarks::Hidden
        }
    }

    pub(crate) fn block_marks_for(&self, i: usize, active: bool) -> BlockMarks {
        if let Some((row, locked)) = self.drag_marks
            && row == i
        {
            return locked.block;
        }
        if !active {
            return BlockMarks::Hidden;
        }
        let on_caret =
            self.doc.anchor == self.doc.caret && !self.dragging && self.doc.caret.line == i;
        self.block_marks_uncached(i, on_caret)
    }

    fn shows_block_inline(&self, i: usize, active: bool) -> bool {
        if let Some((row, locked)) = self.drag_marks
            && row == i
        {
            return locked.block == BlockMarks::Inline;
        }
        if !active {
            return false;
        }
        let on_caret =
            self.doc.anchor == self.doc.caret && !self.dragging && self.doc.caret.line == i;
        let explicit = matches!(self.kinds()[i], LineKind::Callout { head: true, .. })
            && self.block_open(&(i..i + 1));
        if !on_caret && !explicit {
            return false;
        }
        let line = self.doc.line(i);
        let prefix_end = markdown::block_prefix_end(line);
        if !self.in_block_prefix(i, line, prefix_end, on_caret) {
            return false;
        }
        self.gutter <= 0.0 || (prefix_end > 0 && !self.hang_fits(&line[..prefix_end], i))
    }

    pub(crate) fn active(&self, i: usize) -> bool {
        let (a, b) = self.doc.range();
        self.focused && a.line <= i && i <= b.line
    }

    fn shown(&self, i: usize, active: bool) -> Shown {
        let line = self.doc.line(i);
        let marks = self.marks_for(i, active);
        let mut shown = markdown::shown(line, marks);
        if !active {
            for link in 0..shown.links.len() {
                let (range, href) = shown.links[link].clone();
                if Editor::note_of(&href, &self.dir).is_some_and(|p| self.missing.contains(&p)) {
                    shown.mark_broken(range);
                }
            }
            self.attribution.put_pills(i, &mut shown);
            margin::put_added(self, i, &mut shown);
        }
        shown
    }

    fn role(shown: &Shown) -> Reading {
        match shown.heading {
            Some(1) => Reading::Title,
            Some(2) => Reading::Heading,
            Some(_) => Reading::Subheading,
            None => Reading::Text,
        }
    }

    pub(crate) fn row_text(
        &self,
        i: usize,
        t: Option<&attn_ui::Tokens>,
    ) -> (Shown, Vec<Span>, Reading) {
        self.text_as(i, self.active(i), t)
    }

    fn text_as(
        &self,
        i: usize,
        active: bool,
        t: Option<&attn_ui::Tokens>,
    ) -> (Shown, Vec<Span>, Reading) {
        match &self.kinds()[i] {
            LineKind::Fence { .. } | LineKind::Mermaid { fence: true, .. } => {
                (self.fence(i), Vec::new(), Reading::Code)
            }
            LineKind::Code { .. } => {
                let spans = t.map(|t| self.code_spans(i, t.dark)).unwrap_or_default();
                (Shown::raw(self.doc.line(i)), spans, Reading::Code)
            }
            LineKind::Mermaid { fence: false, .. } | LineKind::FrontMatter { .. } => {
                (Shown::raw(self.doc.line(i)), Vec::new(), Reading::Code)
            }
            kind => {
                let shown = self.shown(i, active);
                let role = Editor::role(&shown);
                let italic_quote = shown.quote && !matches!(kind, LineKind::Callout { .. });
                let spans = view::spans(&shown, italic_quote, t);
                (shown, spans, role)
            }
        }
    }

    fn code_spans(&self, i: usize, dark: bool) -> Vec<Span> {
        let block = self.code_block(i);
        let (body_start, lang) = match self.code_language() {
            Some(language) => (block.start, language),
            None => (
                block.start + 1,
                markdown::fence_lang(self.doc.line(block.start)),
            ),
        };
        if i < body_start {
            return Vec::new();
        }
        let Some(lang) = lang else {
            return Vec::new();
        };
        if !rune_kit::syntax::known(lang) {
            return Vec::new();
        }
        let kinds = self.kinds();
        let body_end = if matches!(
            kinds.get(block.end.saturating_sub(1)),
            Some(LineKind::Fence { open: false, .. })
        ) {
            block.end - 1
        } else {
            block.end
        };
        let body = &self.doc.lines()[body_start..body_end.max(body_start)];
        let open_id = self.doc.id(block.start);
        let mut cache = self.code_highlights.borrow_mut();
        cache.tick += 1;
        let tick = cache.tick;
        let hit = cache.blocks.get(&open_id).is_some_and(|entry| {
            entry.lang == lang && matches_capped_lines(&entry.source, body, MAX_HIGHLIGHT_BYTES)
        });
        if !hit {
            if cache.blocks.len() >= CODE_HIGHLIGHT_BLOCKS_CAP
                && let Some(&oldest) = cache
                    .blocks
                    .iter()
                    .min_by_key(|(_, b)| b.last_used)
                    .map(|(k, _)| k)
            {
                cache.blocks.remove(&oldest);
            }
            let (source, line_starts) = join_capped_lines(body, MAX_HIGHLIGHT_BYTES);
            let highlights =
                rune_kit::syntax::Highlighter::builtin().highlight(Some(lang), &source);
            cache.blocks.insert(
                open_id,
                CachedCodeBlock {
                    lang: lang.to_owned(),
                    source,
                    line_starts,
                    highlights,
                    last_used: tick,
                },
            );
        }
        let entry = cache.blocks.get_mut(&open_id).expect("inserted above");
        entry.last_used = tick;
        let rel = i - body_start;
        let Some(&start) = entry.line_starts.get(rel) else {
            return Vec::new();
        };
        let end = start + self.doc.line(i).len();
        let highlights = &entry.highlights;
        let first = highlights.partition_point(|(r, _)| r.end <= start);
        let mut within = Vec::new();
        for (range, paint) in &highlights[first..] {
            if range.start >= end {
                break;
            }
            if range.end > start {
                within.push((
                    range.start.max(start) - start..range.end.min(end) - start,
                    *paint,
                ));
            }
        }
        if within.is_empty() {
            return Vec::new();
        }
        attn_ui::colors::syntax(dark).spans(&within, 0)
    }

    fn ensure_marks(&self, draft: Option<&crate::markdown::drafts::Draft>) -> bool {
        let Some(draft) = draft.filter(|d| !d.marks.is_empty()) else {
            self.doc.set_track_edits(self.margin.tracks_edits());
            let mut cache = self.annotation_cache.borrow_mut();
            if cache.key.is_some() {
                cache.clear();
            }
            return false;
        };
        self.doc.set_track_edits(true);
        let mut cache = self.annotation_cache.borrow_mut();
        let same = cache
            .key
            .as_ref()
            .is_some_and(|(src, rev)| *rev == draft.revision && *src == draft.source);
        if !same {
            let text = self.doc.text();
            let painted = crate::markdown::place_marks(&text, &draft.marks);
            cache.by_line = index_painted_by_line(self.doc.lines(), &painted);
            cache.painted = painted;
            cache.key = Some((draft.source.clone(), draft.revision));
        }
        true
    }

    pub(crate) fn line_marks(
        &self,
        draft: Option<&crate::markdown::drafts::Draft>,
        line: usize,
    ) -> Option<Rc<[LineMark]>> {
        if !self.ensure_marks(draft) {
            return None;
        }
        self.annotation_cache.borrow().by_line.get(&line).cloned()
    }

    pub(crate) fn mark_at_caret(
        &self,
        draft: Option<&crate::markdown::drafts::Draft>,
    ) -> Option<String> {
        if !(self.focused || self.margin.control_focused) || self.doc.anchor != self.doc.caret {
            return None;
        }
        if !self.ensure_marks(draft) {
            return None;
        }
        let col = self.doc.caret.col;
        let cache = self.annotation_cache.borrow();
        let row = cache.by_line.get(&self.doc.caret.line)?;
        row.iter()
            .enumerate()
            .filter(|(_, m)| m.cols.start <= col && col < m.cols.end)
            .min_by_key(|(idx, m)| (m.cols.end - m.cols.start, std::cmp::Reverse(*idx)))
            .map(|(_, m)| m.id.clone())
    }

    pub(crate) fn block_highlights_hash(
        &self,
        draft: Option<&crate::markdown::drafts::Draft>,
        lines: std::ops::Range<usize>,
        glow: Option<&str>,
    ) -> u64 {
        use std::hash::{Hash, Hasher};
        if !self.ensure_marks(draft) {
            return 0;
        }
        let cache = self.annotation_cache.borrow();
        let mut iter = cache.by_line.range(lines.clone()).peekable();
        if iter.peek().is_none() {
            return 0;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for (&row, marks) in iter {
            (row - lines.start).hash(&mut h);
            marks.len().hash(&mut h);
            for mark in marks.iter() {
                (
                    mark.cols.start,
                    mark.cols.end,
                    glow == Some(mark.id.as_str()),
                    mark.deletion,
                )
                    .hash(&mut h);
            }
        }
        h.finish()
    }

    pub(crate) fn block_highlights(
        &self,
        draft: Option<&crate::markdown::drafts::Draft>,
        lines: std::ops::Range<usize>,
        table: bool,
        glow: Option<&str>,
        t: &attn_ui::Tokens,
    ) -> crate::markdown::Highlights {
        if !self.ensure_marks(draft) {
            return Vec::new();
        }
        let cache = self.annotation_cache.borrow();
        if cache.by_line.range(lines.clone()).next().is_none() {
            return Vec::new();
        }
        let slice = &self.doc.lines()[lines.clone()];
        let mut out = Vec::new();
        let mut offset = 0usize;
        for row in lines.clone() {
            let strip = block_line_strip(slice, table, row - lines.start);
            if let Some(marks) = cache.by_line.get(&row) {
                for mark in marks.iter() {
                    let start = mark.cols.start.saturating_sub(strip);
                    let end = mark.cols.end.saturating_sub(strip);
                    if end <= start {
                        continue;
                    }
                    let bg = crate::markdown::annotating::mark_wash(
                        glow == Some(mark.id.as_str()),
                        mark.deletion,
                        t,
                    );
                    let mut hl = attn_ui::system::passage_mark(bg);
                    if mark.deletion {
                        hl = hl.strike();
                    }
                    out.push((std::iter::once(offset + start..offset + end).collect(), hl));
                }
            }
            offset += self.doc.line(row).len() - strip + 1;
        }
        out
    }

    pub(crate) fn first_mark_pos(
        &self,
        draft: Option<&crate::markdown::drafts::Draft>,
        mark_id: &str,
    ) -> Option<Pos> {
        if !self.ensure_marks(draft) {
            return None;
        }
        let cache = self.annotation_cache.borrow();
        cache
            .by_line
            .iter()
            .filter_map(|(&line, marks)| {
                marks
                    .iter()
                    .find(|m| m.id == mark_id)
                    .map(|m| Pos::new(line, m.cols.start))
            })
            .min()
    }

    fn fence(&self, i: usize) -> Shown {
        let line = self.doc.line(i);
        match (self.touches(&self.code_block(i)), self.hang_fits(line, i)) {
            (false, _) => Shown::hidden(line),
            (true, false) => Shown::raw(line),
            (true, true) => Shown::hung_whole(line),
        }
    }

    fn hang_fits(&self, marks: &str, i: usize) -> bool {
        if self.gutter <= 0.0
            || matches!(
                self.kinds()[i],
                LineKind::Fence { .. } | LineKind::Code { .. }
            )
        {
            return false;
        }
        let needs = rune::text::advance(marks, attn_ui::system::written_mark())
            + attn_ui::system::WRITTEN_MARK_GAP
            + self.edge_before(i);
        needs <= self.gutter + self.row_indent_with(i, false)
    }

    pub(crate) fn code_block(&self, i: usize) -> std::ops::Range<usize> {
        match &self.kinds()[i] {
            LineKind::Fence { lines, .. }
            | LineKind::Code { lines }
            | LineKind::Mermaid { lines, .. } => lines.clone(),
            _ => i..i + 1,
        }
    }

    pub(crate) fn hung_mark(&self, i: usize) -> Option<Hanging> {
        let (layout, shown) = self.laid_out(i, self.active(i));
        let hung = shown.hung.as_ref()?;
        let mark = attn_ui::system::written_mark();
        let before = caret_box(&layout, hung.before, 1.0)[0];
        let beside = self.edge_before(i) + attn_ui::system::WRITTEN_MARK_GAP;
        let rtl = layout.is_rtl();
        let x = match rtl {
            true => before + beside,
            false => before - beside - self.marks_advance(i, hung.source.clone()),
        };
        let line = layout
            .lines()
            .first()
            .map_or(mark.line_px(), |l| l.block_max - l.block_min);
        Some(Hanging {
            source: hung.source.clone(),
            at: [x, (line - mark.line_px()) / 2.0],
            rtl,
        })
    }

    fn mark_x(&self, i: usize, m: &Hanging, col: usize) -> f32 {
        match m.rtl {
            true => m.at[0] + self.marks_advance(i, col..m.source.end),
            false => m.at[0] + self.marks_advance(i, m.source.start..col),
        }
    }

    fn marks_advance(&self, i: usize, cols: std::ops::Range<usize>) -> f32 {
        match cols.is_empty() {
            true => 0.0,
            false => rune::text::advance(&self.doc.line(i)[cols], attn_ui::system::written_mark()),
        }
    }

    fn hit_marks(&self, i: usize, x: f32) -> Option<usize> {
        let m = self.hung_mark(i)?;
        let past = x - m.at[0];
        let among = match m.rtl {
            true => past > 0.0,
            false => past < self.marks_advance(i, m.source.clone()),
        };
        if !among {
            return None;
        }
        let line = self.doc.line(i);
        let distance = |col: usize| (self.mark_x(i, &m, col) - x).abs();
        (m.source.start..=m.source.end)
            .filter(|&col| line.is_char_boundary(col))
            .min_by(|&a, &b| distance(a).total_cmp(&distance(b)))
    }

    pub(crate) fn selected_cols(&self, i: usize) -> Option<std::ops::Range<usize>> {
        let (a, b) = self.doc.range();
        let from = if a.line == i { a.col } else { 0 };
        let to = if b.line == i {
            b.col
        } else {
            self.doc.line(i).len()
        };
        (a != b && a.line <= i && i <= b.line).then_some(from..to)
    }

    pub(crate) fn row_height(&self, i: usize) -> f32 {
        self.laid_out(i, self.active(i)).0.size().1
    }

    pub(crate) fn row_indent(&self, i: usize, active: bool) -> f32 {
        self.row_indent_calc(i, || self.shows_block_inline(i, active))
    }

    pub(super) fn row_indent_with(&self, i: usize, block_inline: bool) -> f32 {
        self.row_indent_calc(i, || block_inline)
    }

    fn row_indent_calc(&self, i: usize, block_inline: impl FnOnce() -> bool) -> f32 {
        let line = self.doc.line(i);
        match self.kinds()[i] {
            LineKind::Callout { head: true, .. } => {
                attn_ui::system::ALERT_RAIL + attn_ui::system::QUOTE_PAD
            }
            LineKind::Callout { head: false, .. } => {
                let q = markdown::quote_prefix(line);
                let list_w = if markdown::list_prefix(&line[q..]).is_some() && !block_inline() {
                    (f32::from(self.list_depth(i)) + 1.0) * attn_ui::system::LIST_INDENT
                } else {
                    0.0
                };
                attn_ui::system::ALERT_RAIL + attn_ui::system::QUOTE_PAD + list_w
            }
            LineKind::Text => {
                let q = markdown::quote_prefix(line);
                let quote_w = if q > 0 {
                    attn_ui::system::QUOTE_RAIL + attn_ui::system::QUOTE_PAD
                } else {
                    0.0
                };
                let list_w = if markdown::list_prefix(&line[q..]).is_some() && !block_inline() {
                    (f32::from(self.list_depth(i)) + 1.0) * attn_ui::system::LIST_INDENT
                } else {
                    0.0
                };
                quote_w + list_w
            }
            LineKind::Fence { .. } | LineKind::Code { .. } | LineKind::Mermaid { .. } => {
                CODE_BAND_INSET
            }
            _ => 0.0,
        }
    }

    pub(super) fn row_x_origin(&self, i: usize, active: bool) -> f32 {
        let indent = self.row_indent(i, active);
        if matches!(
            self.kinds()[i],
            LineKind::Fence { .. } | LineKind::Code { .. } | LineKind::Table { .. }
        ) {
            indent - (view::wide_block_width(self) - self.width) / 2.0
        } else {
            indent
        }
    }

    pub(crate) fn row_text_width(&self, i: usize, active: bool) -> f32 {
        match self.kinds()[i] {
            LineKind::Fence { .. } | LineKind::Code { .. } | LineKind::Mermaid { .. } => {
                self.code_text_width(i)
            }
            LineKind::Table { .. } => view::wide_block_width(self).max(1.0),
            _ => (self.width - self.row_indent(i, active)).max(1.0),
        }
    }

    pub(crate) fn blank_row_height(&self, i: usize) -> f32 {
        let Some(prev) = i.checked_sub(1) else {
            return match self.is_document() {
                true => 16.0,
                false => Reading::Text.written().line_px(),
            };
        };
        match self.kinds()[prev] {
            LineKind::Text => {
                let prev_line = self.doc.line(prev);
                if let Some(level) = markdown::heading_level(prev_line) {
                    return match level {
                        1 => 16.0,
                        2 => 12.0,
                        _ => 8.0,
                    };
                }
                let pq = markdown::quote_prefix(prev_line);
                if let Some(prev_lp) = markdown::list_prefix(&prev_line[pq..])
                    && self
                        .doc
                        .lines()
                        .get(i + 1)
                        .zip(self.kinds().get(i + 1))
                        .is_some_and(|(next, kind)| {
                            let nq = markdown::quote_prefix(next);
                            *kind == LineKind::Text
                                && nq == pq
                                && markdown::list_prefix(&next[nq..])
                                    .is_some_and(|next_lp| prev_lp.ordered == next_lp.ordered)
                        })
                {
                    return attn_ui::system::LIST_GAP;
                }
                16.0
            }
            _ => 16.0,
        }
    }

    pub(crate) fn row_vertical_pad(&self, i: usize) -> (f32, f32) {
        let kinds = self.kinds();
        match &kinds[i] {
            LineKind::Callout { head, .. } => {
                let top = if *head { 8.0 } else { 0.0 };
                let last = !matches!(
                    kinds.get(i + 1),
                    Some(LineKind::Callout { head: false, .. })
                );
                let bottom = if last { 8.0 } else { 0.0 };
                (top, bottom)
            }
            LineKind::FrontMatter {
                card: true,
                first: true,
            } if !self.editing_front_matter() => {
                let end = kinds[i..]
                    .iter()
                    .position(|k| !matches!(k, LineKind::FrontMatter { .. }))
                    .map_or(kinds.len(), |n| i + n);
                let needs_gap = kinds
                    .get(end)
                    .is_some_and(|k| *k != LineKind::Text || !self.doc.line(end).is_empty());
                (0.0, if needs_gap { 16.0 } else { 0.0 })
            }
            LineKind::Text => {
                let line = self.doc.line(i);
                if line.is_empty() {
                    return (0.0, 0.0);
                }
                if let Some(level) = markdown::heading_level(line) {
                    let prev_blank =
                        i > 0 && kinds[i - 1] == LineKind::Text && self.doc.line(i - 1).is_empty();
                    let top = if i == 0 {
                        0.0
                    } else {
                        let target = match level {
                            1 => 24.0,
                            2 => 32.0,
                            3 => 24.0,
                            _ => 16.0,
                        };
                        let covered = if prev_blank {
                            self.blank_row_height(i - 1)
                        } else if matches!(kinds[i - 1], LineKind::FrontMatter { card: true, .. })
                            && !self.editing_front_matter()
                        {
                            16.0
                        } else {
                            0.0
                        };
                        (target - covered).max(0.0)
                    };
                    let next_non_empty = kinds
                        .get(i + 1)
                        .is_some_and(|k| *k == LineKind::Text && !self.doc.line(i + 1).is_empty());
                    let bottom = if next_non_empty {
                        match level {
                            1 => 16.0,
                            2 => 12.0,
                            _ => 8.0,
                        }
                    } else {
                        0.0
                    };
                    return (top, bottom);
                }
                let q = markdown::quote_prefix(line);
                if markdown::list_prefix(&line[q..]).is_some()
                    && i > 0
                    && kinds[i - 1] == LineKind::Text
                {
                    let prev = self.doc.line(i - 1);
                    let pq = markdown::quote_prefix(prev);
                    if pq == q && markdown::list_prefix(&prev[pq..]).is_some() {
                        return (attn_ui::system::LIST_GAP, 0.0);
                    }
                }
                (0.0, 0.0)
            }
            _ => (0.0, 0.0),
        }
    }

    pub(crate) fn edge_before(&self, i: usize) -> f32 {
        match self.kinds()[i] {
            LineKind::Fence { .. } | LineKind::Code { .. } | LineKind::Mermaid { .. } => {
                CODE_BAND_INSET
            }
            LineKind::Callout { .. } => self.row_indent_with(i, false),
            LineKind::Text if markdown::quote_prefix(self.doc.line(i)) > 0 => {
                self.row_indent_with(i, false)
            }
            _ => 0.0,
        }
    }

    fn hung_caret(&self, p: Pos) -> Option<[f32; 4]> {
        let (_, shown) = self.laid_out(p.line, true);
        let hung = shown.hung.as_ref()?;
        let line = self.doc.line(p.line);
        let at_end_of_bare_line = p.col == hung.source.end && hung.source.end == line.len();
        if p.col < hung.source.start || (p.col >= hung.source.end && !at_end_of_bare_line) {
            return None;
        }
        let m = self.hung_mark(p.line)?;
        let x = self.mark_x(p.line, &m, p.col);
        Some([x, m.at[1], 1.0, attn_ui::system::written_mark().line_px()])
    }

    fn laid_out(&self, line: usize, active: bool) -> (MeasuredLayout, Shown) {
        let (shown, spans, role) = self.text_as(line, active, None);
        (
            attn_ui::system::whole_code_layout(
                &shown.text,
                &spans,
                shown.code(),
                role.written(),
                self.row_text_width(line, active),
            ),
            shown,
        )
    }

    pub(crate) fn caret_rect(&self) -> [f32; 4] {
        self.rect_at(self.doc.caret)
    }

    pub(super) fn rect_at(&self, p: Pos) -> [f32; 4] {
        if let Some(rect) = self.hung_caret(p) {
            return rect;
        }
        let (layout, shown) = self.laid_out(p.line, true);
        caret_box(&layout, shown.to_display(p.col), 2.0)
    }

    pub(crate) fn caret_row_wraps(&self) -> Vec<usize> {
        let line = self.doc.caret.line;
        let (layout, shown) = self.laid_out(line, self.active(line));
        let start = self.doc.offset(Pos::new(line, 0));
        layout
            .lines()
            .iter()
            .skip(1)
            .map(|l| start + shown.to_source(l.range.start))
            .collect()
    }

    pub(crate) fn vertical(&mut self, lines: isize, extend: bool) {
        let caret = self.doc.caret;
        let collapsed_here = (!extend)
            .then(|| self.collapsed_block_at(caret.line))
            .flatten();
        let (layout, shown) = self.laid_out(caret.line, true);
        let at = shown.to_display(caret.col);
        let caret_origin = self.row_x_origin(caret.line, true);
        let x = self
            .doc
            .goal_x
            .unwrap_or_else(|| caret_origin + caret_box(&layout, at, 1.0)[0]);
        let within = match collapsed_here {
            Some(_) => None,
            None => rows_away(&layout, &shown.text, at, lines),
        };
        let target = if let Some(to) = within {
            Pos::new(caret.line, shown.to_source(to))
        } else {
            let next = match collapsed_here {
                Some(r) if lines > 0 => r.end as isize,
                Some(r) => r.start as isize - 1,
                None => caret.line as isize + lines.signum(),
            };
            if next < 0 {
                Pos::new(0, 0)
            } else if next as usize >= self.doc.len() {
                self.doc.end()
            } else {
                let line = next as usize;
                if !extend && let Some(dest) = self.collapsed_block_at(line) {
                    Pos::new(dest.start, 0)
                } else {
                    let (layout, shown) = self.laid_out(line, true);
                    let next_origin = self.row_x_origin(line, true);
                    let y = if lines > 0 {
                        1.0
                    } else {
                        layout.size().1 - 1.0
                    };
                    let (found, _) = layout.hit((x - next_origin).max(0.0), y);
                    Pos::new(line, shown.to_source(found))
                }
            }
        };
        self.move_to(target, extend);
        self.doc.goal_x = Some(x);
    }

    pub(crate) fn move_along(&mut self, along: Along, extend: bool) {
        let to = self.along(along);
        self.move_to(to, extend);
    }

    pub(crate) fn along(&self, along: Along) -> Pos {
        let caret = self.doc.caret;
        let (layout, shown) = self.laid_out(caret.line, true);
        let from = shown.to_display(caret.col);
        let end = matches!(along, Along::LineEnd);
        let (disp, _) = layout.line_edge(from, Affinity::Downstream, end);
        match along {
            Along::LineStart if disp == 0 => Pos::new(caret.line, 0),
            Along::LineEnd if disp == shown.text.len() => {
                Pos::new(caret.line, self.doc.line(caret.line).len())
            }
            _ => Pos::new(caret.line, shown.to_source(disp)),
        }
    }

    pub(crate) fn word_from_caret(&self, word: Word) -> Pos {
        let caret = self.doc.caret;
        let at = |col: usize| Pos::new(caret.line, col);
        let (layout, shown) = self.laid_out(caret.line, true);
        let left = match word {
            Word::Left => true,
            Word::Right => false,
            Word::Back => !layout.is_rtl(),
            Word::Forward => layout.is_rtl(),
        };
        let toward_marks = left != layout.is_rtl();
        match (toward_marks, shown.hung.as_ref().map(|h| h.source.clone())) {
            (true, Some(m)) if m.start < caret.col && caret.col <= m.end => return at(m.start),
            (false, Some(m)) if m.start <= caret.col && caret.col < m.end => return at(m.end),
            (true, None)
                if !shown.footnote_def
                    && shown.block_prefix_end > 0
                    && caret.col > 0
                    && caret.col <= shown.block_prefix_end =>
            {
                return at(0);
            }
            _ => {}
        }
        let from = shown.to_display(caret.col);
        let to = |index: usize| at(shown.to_source(index));
        match word {
            Word::Back => to(start_of_word_behind(&shown.text, from)),
            Word::Forward => to(end_of_word_ahead(&shown.text, from)),
            Word::Left | Word::Right => {
                let to = to(word_beside(&layout, &shown.text, from, left));
                if self.draws_beyond(caret, to, left) {
                    to
                } else {
                    caret
                }
            }
        }
    }

    fn draws_beyond(&self, from: Pos, to: Pos, left: bool) -> bool {
        let drawn = |p: Pos| {
            let (layout, _) = self.laid_out(p.line, true);
            let [x, y, _, _] = self.rect_at(p);
            let row = layout
                .lines()
                .iter()
                .position(|l| y < l.block_max - 0.5)
                .unwrap_or(0);
            (row, x)
        };
        let ((from_row, from_x), (to_row, to_x)) = (drawn(from), drawn(to));
        from_row != to_row || (left && to_x < from_x) || (!left && to_x > from_x)
    }

    pub(crate) fn move_to(&mut self, p: Pos, extend: bool) {
        let p = self.doc.clamp(p);
        let anchor = if extend { self.doc.anchor } else { p };
        self.doc.select(anchor, p);
        self.sync_editing_block();
    }

    pub(crate) fn hit(&self, line: usize, x: f32, y: f32) -> Pos {
        if let Some(col) = self.hit_marks(line, x) {
            return Pos::new(line, col);
        }
        let (layout, shown) = self.laid_out(line, self.active(line));
        Pos::new(line, shown.to_source(layout.hit(x, y).0))
    }

    pub(crate) fn word_at(&self, p: Pos) -> (Pos, Pos) {
        let line = self.doc.line(p.line);
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let start = line[..p.col]
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_word(*c))
            .last()
            .map_or(p.col, |(i, _)| i);
        let end = line[p.col..]
            .char_indices()
            .find(|(_, c)| !is_word(*c))
            .map_or(line.len(), |(i, _)| p.col + i);
        (Pos::new(p.line, start), Pos::new(p.line, end))
    }

    pub(crate) fn toggle_task_line(&mut self, line: usize, now: f64) -> bool {
        if self.active(line) && self.block_marks_for(line, true) != BlockMarks::Hidden {
            return false;
        }
        let shown = self.shown(line, false);
        let Some((range, checked)) = shown.task else {
            return false;
        };
        let kept = (self.doc.anchor, self.doc.caret);
        self.doc.select(
            Pos::new(line, range.start + 1),
            Pos::new(line, range.start + 2),
        );
        self.doc
            .replace(if checked { " " } else { "x" }, Kind::Other, now);
        self.doc.select(kept.0, kept.1);
        self.refresh();
        true
    }

    pub(crate) fn find_match_lines(&self) -> Rc<[usize]> {
        if self.query().is_none() {
            return Rc::from([]);
        }
        let mut lines: Vec<usize> = self
            .matches()
            .into_iter()
            .map(|(from, _)| from.line)
            .collect();
        lines.dedup();
        Rc::from(lines)
    }

    pub(crate) fn touches(&self, lines: &std::ops::Range<usize>) -> bool {
        self.focused && self.selection_meets(lines)
    }

    pub(crate) fn editing_front_matter(&self) -> bool {
        matches!(
            self.kinds().first(),
            Some(LineKind::FrontMatter { card: true, .. })
        ) && self
            .composite_block(0)
            .is_some_and(|lines| self.block_open(&lines))
    }

    pub(crate) fn link_at(&self, line: usize, x: f32, y: f32) -> Option<String> {
        let (layout, shown) = self.laid_out(line, self.active(line));
        let (at, _) = layout.hit(x, y);
        shown
            .links
            .iter()
            .find(|(r, _)| r.start <= at && at <= r.end)
            .map(|(_, href)| href.clone())
    }

    pub(crate) fn note_of(href: &str, dir: &str) -> Option<String> {
        match crate::notebook::links::resolve(href, dir) {
            crate::notebook::links::NoteLink::Note { path, .. } => Some(path),
            _ => None,
        }
    }

    pub(crate) fn images(&self) -> Vec<String> {
        self.kinds()
            .iter()
            .filter_map(|k| match k {
                LineKind::Image { src, .. } => Editor::note_of(src, &self.dir),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn image_sources(&self) -> impl Iterator<Item = &str> {
        self.kinds().iter().filter_map(|k| match k {
            LineKind::Image { src, .. } => Some(src.as_str()),
            _ => None,
        })
    }

    pub(crate) fn unchecked_links(&self) -> Vec<String> {
        let mut paths = std::collections::BTreeSet::new();
        for line in self.doc.lines().iter().filter(|l| l.contains("](")) {
            for (_, href) in markdown::shown(line, Marks::ALL).links {
                if let Some(path) =
                    Editor::note_of(&href, &self.dir).filter(|p| !self.checked.contains(p))
                {
                    paths.insert(path);
                }
            }
        }
        paths.into_iter().collect()
    }
}

fn caret_box(layout: &MeasuredLayout, at: usize, width: f32) -> [f32; 4] {
    layout.caret(at, Affinity::Downstream, width)
}

/// The caret `rows` visual rows below `at`, or above for less than none, under the same x: an end
/// of the text past its first or last row, and none when `at` is on that row.
fn rows_away(layout: &MeasuredLayout, text: &str, at: usize, rows: isize) -> Option<usize> {
    let lines = layout.lines();
    let (row, _) = layout.visual_line(at, Affinity::Downstream);
    let last = lines.len().saturating_sub(1);
    let (to_row, to) = match row.checked_add_signed(rows) {
        None => (0, 0),
        Some(to_row) if to_row > last => (last, text.len()),
        Some(to_row) => {
            let middle = (lines[to_row].block_min + lines[to_row].block_max) / 2.0;
            let [x, ..] = caret_box(layout, at, 0.0);
            (to_row, layout.hit(x, middle).0)
        }
    };
    (to_row != row).then_some(to)
}

fn is_space(c: char) -> bool {
    c == ' ' || c == '\u{a0}'
}

fn start_of_word_behind(text: &str, index: usize) -> usize {
    let end = text[..index].trim_end_matches(is_space).len();
    rune::text::segmenter::words(text)
        .into_iter()
        .take_while(|&boundary| boundary < end)
        .last()
        .unwrap_or(0)
}

fn end_of_word_ahead(text: &str, index: usize) -> usize {
    let start = text.len() - text[index..].trim_start_matches(is_space).len();
    rune::text::segmenter::words(text)
        .into_iter()
        .find(|&boundary| boundary > start)
        .unwrap_or(text.len())
}

/// The edge of the word drawn left or right of `from`: its start going back through the text, its
/// end going on, on the next visual line where this one has no more words.
fn word_beside(layout: &MeasuredLayout, text: &str, from: usize, left: bool) -> usize {
    let forward = left == layout.is_rtl();
    let at_word = |to: &usize| match forward {
        true => !text[..*to].ends_with(is_space),
        false => !text[*to..].starts_with(is_space),
    };
    layout
        .move_visually(from, Affinity::Downstream, !left, true)
        .map(|(to, _)| to)
        .filter(at_word)
        .unwrap_or_else(|| match forward {
            true => end_of_word_ahead(text, from),
            false => start_of_word_behind(text, from),
        })
}

fn join_capped_lines(lines: &[String], cap: usize) -> (String, Vec<usize>) {
    let mut out = String::new();
    let mut starts = Vec::new();
    for line in lines {
        let sep = usize::from(!starts.is_empty());
        if out.len() + sep + line.len() > cap {
            break;
        }
        if sep == 1 {
            out.push('\n');
        }
        starts.push(out.len());
        out.push_str(line);
    }
    (out, starts)
}

fn matches_capped_lines(joined: &str, lines: &[String], cap: usize) -> bool {
    let mut at = 0;
    for (count, line) in lines.iter().enumerate() {
        let sep = usize::from(count > 0);
        if at + sep + line.len() > cap {
            break;
        }
        if sep == 1 {
            if !joined[at..].starts_with('\n') {
                return false;
            }
            at += 1;
        }
        if !joined[at..].starts_with(line.as_str()) {
            return false;
        }
        at += line.len();
    }
    at == joined.len()
}

pub(crate) fn block_line_strip(slice: &[String], table: bool, row_in_slice: usize) -> usize {
    let line = &slice[row_in_slice];
    if table {
        return line
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
    }
    let open = slice.first().map_or("", String::as_str);
    let mut max_cols = 0usize;
    for b in open.bytes() {
        match b {
            b' ' => max_cols += 1,
            b'\t' => max_cols += 4 - (max_cols % 4),
            _ => break,
        }
    }
    if max_cols == 0 {
        return 0;
    }
    let mut cols = 0usize;
    let mut bytes = 0usize;
    for b in line.bytes() {
        let step = match b {
            b' ' => 1,
            b'\t' => 4 - (cols % 4),
            _ => break,
        };
        if cols + step > max_cols {
            break;
        }
        cols += step;
        bytes += 1;
    }
    bytes
}

fn index_painted_by_line(
    lines: &[String],
    painted: &[crate::markdown::drafts::Painted],
) -> BTreeMap<usize, Rc<[LineMark]>> {
    let max_end = painted
        .iter()
        .flat_map(|p| &p.source)
        .map(|r| r.end)
        .max()
        .unwrap_or(0);
    if max_end == 0 || lines.is_empty() {
        return BTreeMap::new();
    }
    let mut starts = Vec::new();
    let mut offset = 0;
    for line in lines {
        starts.push(offset);
        offset += line.len() + 1;
        if offset > max_end {
            break;
        }
    }
    let pos_of = |byte: usize| -> Pos {
        let idx = starts
            .partition_point(|&s| s <= byte)
            .saturating_sub(1)
            .min(lines.len() - 1);
        Pos::new(idx, byte.saturating_sub(starts[idx]).min(lines[idx].len()))
    };
    let mut grouped: HashMap<usize, Vec<LineMark>> = HashMap::new();
    for mark in painted {
        for range in &mark.source {
            if range.start >= range.end {
                continue;
            }
            let from = pos_of(range.start);
            let to = pos_of(range.end);
            for (row, line) in lines.iter().enumerate().take(to.line + 1).skip(from.line) {
                let start = if row == from.line { from.col } else { 0 };
                let end = if row == to.line { to.col } else { line.len() };
                if end > start {
                    grouped.entry(row).or_default().push(LineMark {
                        id: mark.id.clone(),
                        cols: start..end,
                        deletion: mark.deletion,
                    });
                }
            }
        }
    }
    grouped
        .into_iter()
        .map(|(row, marks)| (row, Rc::from(marks)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_text_highlights_multiline_code_blocks_and_updates_offsets_after_edit() {
        let mut editor = Editor::new(
            "```rust,no_run\n/* multi\nline comment */\nfn answer() -> usize { 42 }\n```\n\n```\nplain\n```\n\n```unknownlang\nhello\n```\n\n```go\nfunc open() {}",
        );
        let dark = crate::colors(&[("theme".into(), "dark".into())].into(), true).ui;
        let light = crate::colors(&[("theme".into(), "light".into())].into(), false).ui;

        let (_, comment_a, _) = editor.row_text(1, Some(&dark));
        let (_, comment_b, _) = editor.row_text(2, Some(&dark));
        assert!(!comment_a.is_empty());
        assert!(!comment_b.is_empty());
        assert_eq!(comment_a[0].color, comment_b[0].color);

        let color_at = |spans: &[Span], col: u32| {
            spans
                .iter()
                .find(|s| s.start <= col && col < s.end)
                .and_then(|s| s.color)
        };
        let dark_theme = attn_ui::colors::syntax(true);
        let light_theme = attn_ui::colors::syntax(false);
        let (_, dark_fn, _) = editor.row_text(3, Some(&dark));
        let (_, light_fn, _) = editor.row_text(3, Some(&light));
        assert_eq!(
            color_at(&dark_fn, 0),
            Some(dark_theme.color(rune_kit::syntax::Syntax::Keyword))
        );
        assert_eq!(
            color_at(&dark_fn, 3),
            Some(dark_theme.color(rune_kit::syntax::Syntax::Function))
        );
        assert_eq!(
            color_at(&light_fn, 0),
            Some(light_theme.color(rune_kit::syntax::Syntax::Keyword))
        );
        assert_ne!(color_at(&dark_fn, 0), color_at(&light_fn, 0));
        assert!(editor.row_text(7, Some(&dark)).1.is_empty());
        assert!(editor.row_text(11, Some(&dark)).1.is_empty());
        assert!(!editor.row_text(15, Some(&dark)).1.is_empty());

        editor
            .doc
            .replace_between(Pos::new(3, 0), Pos::new(3, 0), "pub ", Kind::Other, 0.0);
        editor.refresh();
        let (_, edited_fn, _) = editor.row_text(3, Some(&dark));
        assert_eq!(
            color_at(&edited_fn, 0),
            Some(dark_theme.color(rune_kit::syntax::Syntax::Keyword))
        );
        assert_eq!(
            color_at(&edited_fn, 4),
            Some(dark_theme.color(rune_kit::syntax::Syntax::Keyword))
        );
        assert_eq!(
            color_at(&edited_fn, 7),
            Some(dark_theme.color(rune_kit::syntax::Syntax::Function))
        );
    }

    #[test]
    fn annotation_index_splits_multiline_ranges_and_carries_across_edits() {
        let lines: Vec<String> = ["first line", "second line", "third line"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let start = "first ".len();
        let end = "first line\nsecond line\nthi".len();
        let painted = vec![crate::markdown::drafts::Painted {
            id: "m1".into(),
            deletion: true,
            source: std::iter::once(start..end).collect(),
        }];
        let indexed = index_painted_by_line(&lines, &painted);
        assert_eq!(indexed[&0][0].cols, 6..10);
        assert_eq!(indexed[&1][0].cols, 0..11);
        assert_eq!(indexed[&2][0].cols, 0..3);

        let mut cache = AnnotationCache {
            key: Some((
                crate::markdown::drafts::Source::File {
                    path: "/tmp/a.md".into(),
                    host: None,
                },
                1,
            )),
            painted,
            by_line: indexed,
        };
        let shifted_lines: Vec<String> = ["prefix first line", "second line", "third line"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        cache.carry(Some(&[(0, 0, "prefix ".len())]), &shifted_lines);
        assert!(cache.key.is_some());
        assert_eq!(cache.by_line[&0][0].cols, 13..17);
        assert_eq!(cache.by_line[&2][0].cols, 0..3);
    }
}
