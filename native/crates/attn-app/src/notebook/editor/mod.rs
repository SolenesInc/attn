//! The markdown editor of the notebook and the editor tile: an editor of attn's own on Rune's
//! text stack. The document is one line per row, rows are built near the viewport only, the
//! caret moves on the Parley layout Rune draws each row with, and undo keeps edits.

pub(crate) mod attribution;
pub(crate) mod doc;
pub(crate) mod find;
mod keys;
pub(crate) mod margin;
pub(crate) mod markdown;
mod table;
mod view;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use attn_ui::system::Reading;
use rune::text::Span;
use rune::text::parley::editing::{Cursor, Selection};
use rune::text::parley::layout::{Affinity, Cluster};
use rune_kit::syntax::Highlight;

pub(crate) use doc::{Doc, Kind, Pos};
pub(crate) use keys::{on_key, paste};
pub(crate) use view::view;

use markdown::{LineKind, Marks, Shown};

/// A move of the caret to an edge of its row, read in the source: the line's start stands before
/// the marks the row hangs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Along {
    LineStart,
    LineEnd,
}

/// A move of the caret by a word within its row: `Left` and `Right` as the row is drawn, which in
/// right-to-left text runs against the source, and `Back` and `Forward` in the source, as a word
/// deletion reaches. The marks a row hangs are one word, drawn beside the start of its text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    Left,
    Right,
    Back,
    Forward,
}

/// The marks a row hangs beside its text: their source, where they draw within the row, `[x, y]`
/// of their left edge, and whether they run right to left, hung after the start of a
/// right-to-left row.
#[derive(Debug)]
pub(crate) struct Hanging {
    pub(crate) source: std::ops::Range<usize>,
    pub(crate) at: [f32; 2],
    pub(crate) rtl: bool,
}

/// How far a code block's band reaches past its text on each side.
pub(crate) const CODE_BAND_INSET: f32 = 16.0;

/// The height in which `lines` of the note's body always show whole, wherever it is scrolled:
/// a line cut at one edge leaves its rest at the other.
pub(crate) fn room_for_whole_lines(lines: f32) -> f32 {
    (lines + 1.0) * Reading::Text.written().line_px()
}

#[derive(Clone, Debug)]
pub(crate) struct Editor {
    pub(crate) doc: Doc,
    pub(crate) focused: bool,
    /// The width rows wrap at, in points, as the editor last laid out.
    pub(crate) width: f32,
    /// The full width of the editor's page container, in points, as last laid out.
    pub(crate) page_width: f32,
    /// The room the page leaves before the lines, where the caret's block hangs its marks when
    /// they fit; none on a page too narrow for a gutter. Set with `width`, as laid out.
    pub(crate) gutter: f32,
    /// What an input method is composing at the caret, drawn there and never saved.
    pub(crate) preedit: Option<String>,
    /// A press that toggled a task box: the rest of its gesture moves nothing.
    pub(crate) toggling: bool,
    /// The notes the links point at that the daemon said are missing, and every note asked
    /// about since files last changed, by path from the root.
    pub(crate) missing: std::collections::BTreeSet<String>,
    /// The note's folder, which its links resolve from.
    dir: String,
    pub(crate) checked: std::collections::BTreeSet<String>,
    /// The document revision whose links were last looked at.
    pub(crate) links_revision: Option<u64>,
    /// Rises when files on disk change, which asks again about every note linked, while the
    /// marks stay until the answers come; an answer asked before the latest change is dropped.
    pub(crate) links_generation: u64,
    /// The find bar's query, while it is open.
    pub(crate) find: Option<find::Find>,
    /// Who wrote what, in a live note.
    pub(crate) attribution: attribution::Attribution,
    /// The suggestions beside a live note, and the refinements of its selection.
    pub(crate) margin: margin::Margin,
    kinds: (u64, Vec<LineKind>),
    code_highlights: RefCell<CodeHighlightCache>,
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
    by_line: HashMap<usize, Rc<[LineMark]>>,
}

impl AnnotationCache {
    fn clear(&mut self) {
        self.key = None;
        self.painted.clear();
        self.by_line.clear();
    }

    fn carry(&mut self, edits: Option<Vec<(usize, usize, usize)>>, lines: &[String]) {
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
        for (at, del, ins) in edits {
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

impl Editor {
    pub(crate) fn new(text: &str) -> Editor {
        let doc = Doc::new(text);
        let kinds = (doc.revision, markdown::kinds(doc.lines()));
        Editor {
            doc,
            focused: false,
            width: 600.0,
            page_width: 600.0,
            gutter: 0.0,
            preedit: None,
            toggling: false,
            missing: Default::default(),
            dir: String::new(),
            checked: Default::default(),
            links_revision: None,
            links_generation: 0,
            find: None,
            attribution: attribution::Attribution::default(),
            margin: margin::Margin::default(),
            kinds,
            code_highlights: RefCell::new(CodeHighlightCache::default()),
            annotation_cache: RefCell::new(AnnotationCache::default()),
        }
    }

    /// The editor of a note in folder `dir`.
    pub(crate) fn in_folder(mut self, dir: &str) -> Editor {
        self.dir = dir.to_owned();
        self
    }

    pub(crate) fn text(&self) -> String {
        self.doc.text()
    }

    /// What each line is; read again after the text changes.
    pub(crate) fn kinds(&self) -> &[LineKind] {
        &self.kinds.1
    }

    pub(crate) fn refresh(&mut self) {
        if self.kinds.0 != self.doc.revision {
            self.kinds = (self.doc.revision, markdown::kinds(self.doc.lines()));
            let edits = self.doc.take_edits();
            self.annotation_cache
                .borrow_mut()
                .carry(edits, self.doc.lines());
        }
        if margin::selected_range(self).is_none() {
            self.margin.menu = None;
        }
    }

    /// Whether line `i` shows its source: the caret's lines while the editor has the keyboard.
    pub(crate) fn active(&self, i: usize) -> bool {
        let (a, b) = self.doc.range();
        self.focused && a.line <= i && i <= b.line
    }

    /// How line `i` shows, its source when `active` with its block's marks hung where the
    /// page leaves room, else its markdown with a link to a missing note marked broken.
    fn shown(&self, i: usize, active: bool) -> Shown {
        let line = self.doc.line(i);
        let marks = match (active, self.gutter > 0.0) {
            (false, _) => Marks::Hidden,
            (true, false) => Marks::Inline,
            (true, true) => Marks::Hung,
        };
        let mut shown = markdown::shown(line, marks);
        if let Some(hung) = &shown.hung
            && !self.hang_fits(&line[hung.source.clone()], i)
        {
            shown = markdown::shown(line, Marks::Inline);
        }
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

    /// The role a markdown line is written in: its heading's, footnote definition's, or the text's.
    fn role(shown: &Shown) -> Reading {
        match (shown.heading, shown.footnote_def) {
            (Some(1), _) => Reading::Title,
            (Some(2), _) => Reading::Heading,
            (Some(_), _) => Reading::Subheading,
            (None, true) => Reading::Item,
            (None, false) => Reading::Text,
        }
    }

    /// What text row `i` draws: its text, spans in `t`'s colours when given, and type. Code,
    /// fences and front matter show their source in mono; other lines show their markdown.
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
        let body_start = block.start + 1;
        if i < body_start {
            return Vec::new();
        }
        let Some(lang) = markdown::fence_lang(self.doc.line(block.start)) else {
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
            let highlights = rune_kit::syntax::highlight(Some(lang), &source);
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
            self.doc.set_track_edits(false);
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

    pub(crate) fn range_mark_tone(
        &self,
        draft: Option<&crate::markdown::drafts::Draft>,
        lines: std::ops::Range<usize>,
        glow: Option<&str>,
    ) -> Option<(bool, bool)> {
        if !self.ensure_marks(draft) {
            return None;
        }
        let cache = self.annotation_cache.borrow();
        let mut found = false;
        let mut glowing = false;
        let mut deletion = false;
        for row in lines {
            if let Some(marks) = cache.by_line.get(&row) {
                for m in marks.iter() {
                    found = true;
                    glowing |= glow == Some(m.id.as_str());
                    deletion |= m.deletion;
                }
            }
        }
        found.then_some((glowing, deletion))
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

    /// How fence line `i` shows: nothing while the caret is outside its code block, which then
    /// draws it as the block's edge; inside, its source, hung before the line when the page
    /// leaves room.
    fn fence(&self, i: usize) -> Shown {
        let line = self.doc.line(i);
        match (self.touches(&self.code_block(i)), self.hang_fits(line, i)) {
            (false, _) => Shown::hidden(line),
            (true, false) => Shown::raw(line),
            (true, true) => Shown::hung_whole(line),
        }
    }

    /// Whether `marks` of line `i` fit in the gutter, clear of the line's edge.
    fn hang_fits(&self, marks: &str, i: usize) -> bool {
        let needs = rune::text::advance(marks, attn_ui::system::written_mark())
            + attn_ui::system::WRITTEN_MARK_GAP
            + self.edge_before(i);
        self.gutter > 0.0 && needs <= self.gutter
    }

    /// The lines of the code block line `i` is in, its fences with them; an unclosed block
    /// runs to the note's end.
    pub(crate) fn code_block(&self, i: usize) -> std::ops::Range<usize> {
        match &self.kinds()[i] {
            LineKind::Fence { lines, .. }
            | LineKind::Code { lines }
            | LineKind::Mermaid { lines, .. } => lines.clone(),
            _ => i..i + 1,
        }
    }

    /// The marks line `i` hangs beside its start, clear of its edge: before it in a
    /// left-to-right row, after it in a right-to-left one.
    pub(crate) fn hung_mark(&self, i: usize) -> Option<Hanging> {
        let (layout, shown) = self.laid_out(i, self.active(i));
        let hung = shown.hung.as_ref()?;
        let mark = attn_ui::system::written_mark();
        let before = Selection::from(Cursor::from_byte_index(
            &layout,
            hung.before,
            Affinity::Downstream,
        ))
        .focus()
        .geometry(&layout, 1.0)
        .x0 as f32;
        let beside = self.edge_before(i) + attn_ui::system::WRITTEN_MARK_GAP;
        let rtl = layout.is_rtl();
        let x = match rtl {
            true => before + beside,
            false => before - beside - self.marks_advance(i, hung.source.clone()),
        };
        let line = layout.lines().next().map_or(mark.line_px(), |l| {
            let m = l.metrics();
            m.block_max_coord - m.block_min_coord
        });
        Some(Hanging {
            source: hung.source.clone(),
            at: [x, (line - mark.line_px()) / 2.0],
            rtl,
        })
    }

    /// The x a caret at `col` among the marks `m` of line `i` draws at.
    fn mark_x(&self, i: usize, m: &Hanging, col: usize) -> f32 {
        match m.rtl {
            true => m.at[0] + self.marks_advance(i, col..m.source.end),
            false => m.at[0] + self.marks_advance(i, m.source.start..col),
        }
    }

    /// How wide `cols` of line `i` stand, set as its hung marks are.
    fn marks_advance(&self, i: usize, cols: std::ops::Range<usize>) -> f32 {
        match cols.is_empty() {
            true => 0.0,
            false => rune::text::advance(&self.doc.line(i)[cols], attn_ui::system::written_mark()),
        }
    }

    /// The column of the marks row `i` hangs that a press at `x` lands on; none when the press
    /// is on the text's side of them.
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

    /// The source columns of line `i` the selection covers.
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

    /// How tall row `i` stands as it draws now.
    pub(crate) fn row_height(&self, i: usize) -> f32 {
        self.laid_out(i, self.active(i)).0.height()
    }

    /// How far before its text a row draws its own edge, which its hung marks stand clear of: a
    /// code block's band.
    pub(crate) fn edge_before(&self, i: usize) -> f32 {
        match self.kinds()[i] {
            LineKind::Fence { .. }
            | LineKind::Code { .. }
            | LineKind::Mermaid { .. }
            | LineKind::Callout { .. } => CODE_BAND_INSET,
            _ => 0.0,
        }
    }

    /// The caret rect `[x, y, w, h]` when it stands among the marks line `p.line` hangs: on the
    /// marks' own letters, before the line.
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

    /// Line `line` laid out as its row draws it, showing its source when `active`.
    fn laid_out(
        &self,
        line: usize,
        active: bool,
    ) -> (
        std::rc::Rc<rune::text::parley::Layout<rune::text::Ink>>,
        Shown,
    ) {
        let (shown, spans, role) = self.text_as(line, active, None);
        (
            rune::text::layout_styled(
                &shown.text,
                &spans,
                &attn_ui::system::written_faces(&spans),
                role.written(),
                Some(self.width),
            ),
            shown,
        )
    }

    fn cursor(
        &self,
        p: Pos,
    ) -> (
        Selection,
        std::rc::Rc<rune::text::parley::Layout<rune::text::Ink>>,
    ) {
        let (layout, shown) = self.laid_out(p.line, true);
        let at = shown.to_display(p.col);
        (
            Selection::from(Cursor::from_byte_index(&layout, at, Affinity::Downstream)),
            layout,
        )
    }

    /// The caret rect `[x, y, w, h]` within its row.
    pub(crate) fn caret_rect(&self) -> [f32; 4] {
        self.rect_at(self.doc.caret)
    }

    /// The rect `[x, y, w, h]` a caret at `p` draws within its row.
    fn rect_at(&self, p: Pos) -> [f32; 4] {
        if let Some(rect) = self.hung_caret(p) {
            return rect;
        }
        let (selection, layout) = self.cursor(p);
        let r = selection.focus().geometry(&layout, 2.0);
        [
            r.x0 as f32,
            r.y0 as f32,
            (r.x1 - r.x0) as f32,
            (r.y1 - r.y0) as f32,
        ]
    }

    /// The document offsets where the caret's row wraps, as it is drawn: a screen reader then
    /// reads the drawn line the caret is on.
    pub(crate) fn caret_row_wraps(&self) -> Vec<usize> {
        let line = self.doc.caret.line;
        let (layout, shown) = self.laid_out(line, self.active(line));
        let start = self.doc.offset(Pos::new(line, 0));
        layout
            .lines()
            .skip(1)
            .map(|l| start + shown.to_source(l.text_range().start))
            .collect()
    }

    /// Moves the caret a visual line up or down, into the next row at the same x.
    pub(crate) fn vertical(&mut self, lines: isize, extend: bool) {
        let caret = self.doc.caret;
        let (selection, layout) = self.cursor(caret);
        let x = self
            .doc
            .goal_x
            .unwrap_or_else(|| selection.focus().geometry(&layout, 1.0).x0 as f32);
        let moved = selection.move_lines(&layout, lines, false);
        let same_row = line_of(&layout, moved.focus()) != line_of(&layout, selection.focus());
        let target = if same_row {
            let (_, shown) = self.laid_out(caret.line, true);
            Pos::new(caret.line, shown.to_source(moved.focus().index()))
        } else {
            let next = caret.line as isize + lines.signum();
            if next < 0 {
                Pos::new(0, 0)
            } else if next as usize >= self.doc.len() {
                self.doc.end()
            } else {
                let line = next as usize;
                let (layout, shown) = self.laid_out(line, true);
                let y = if lines > 0 {
                    1.0
                } else {
                    layout.height() - 1.0
                };
                let found = Selection::from_point(&layout, x, y);
                Pos::new(line, shown.to_source(found.focus().index()))
            }
        };
        self.move_to(target, extend);
        self.doc.goal_x = Some(x);
    }

    /// Moves the caret `along` its row, extending the selection when `extend`.
    pub(crate) fn move_along(&mut self, along: Along, extend: bool) {
        let to = self.along(along, extend);
        self.move_to(to, extend);
    }

    /// Where a move `along` the caret's row takes it: Parley moves over the row as drawn, and
    /// the hung marks, which are not in it, take their part in the source.
    pub(crate) fn along(&self, along: Along, extend: bool) -> Pos {
        let caret = self.doc.caret;
        let (layout, shown) = self.laid_out(caret.line, true);
        let from = Selection::from(Cursor::from_byte_index(
            &layout,
            shown.to_display(caret.col),
            Affinity::Downstream,
        ));
        let moved = match along {
            Along::LineStart => from.line_start(&layout, extend),
            Along::LineEnd => from.line_end(&layout, extend),
        };
        let col = shown.to_source(moved.focus().index());
        match (along, shown.hung) {
            (Along::LineStart, Some(hung)) if col == hung.source.end => {
                Pos::new(caret.line, hung.source.start)
            }
            _ => Pos::new(caret.line, col),
        }
    }

    /// Where a `word` move from the caret takes it within its row; the caret itself when the row
    /// holds no further word that way. Parley moves `Left` and `Right` over the row as drawn,
    /// and such a move it ends where the caret does not draw further that way goes nowhere: a
    /// source column stands for both sides of a break between directions, and the start of a hung
    /// line's text for both sides of its marks. `Back` and `Forward` move over the text, to the
    /// start of the word behind the caret or the end of the word ahead of it.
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
            _ => {}
        }
        let from =
            Cursor::from_byte_index(&layout, shown.to_display(caret.col), Affinity::Downstream);
        let to = |index: usize| at(shown.to_source(index));
        match word {
            Word::Back => to(start_of_word_behind(&layout, from.index())),
            Word::Forward => to(end_of_word_ahead(&layout, from.index())),
            Word::Left | Word::Right => {
                let moved = match left {
                    true => from.previous_visual_word(&layout),
                    false => from.next_visual_word(&layout),
                };
                let to = to(moved.index());
                if self.draws_beyond(caret, to, left) {
                    to
                } else {
                    caret
                }
            }
        }
    }

    /// Whether a caret at `to` draws past one at `from` on the left, or on the right: further
    /// along their visual line, or on another.
    fn draws_beyond(&self, from: Pos, to: Pos, left: bool) -> bool {
        let drawn = |p: Pos| {
            let (layout, _) = self.laid_out(p.line, true);
            let [x, y, _, _] = self.rect_at(p);
            let row = layout
                .lines()
                .position(|l| y < l.metrics().block_max_coord - 0.5)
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
    }

    /// Where a press at `(x, y)` in row `line` lands, in the source: x before the row's start
    /// lands among the marks it hangs there.
    pub(crate) fn hit(&self, line: usize, x: f32, y: f32) -> Pos {
        if let Some(col) = self.hit_marks(line, x) {
            return Pos::new(line, col);
        }
        let (layout, shown) = self.laid_out(line, self.active(line));
        let found = Selection::from_point(&layout, x, y);
        Pos::new(line, shown.to_source(found.focus().index()))
    }

    /// The word around `p`, as a double click selects it.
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

    /// Toggles the task box under `(x, y)` in row `line`, leaving the caret where it is; false
    /// when the press is not on a box.
    pub(crate) fn toggle_task(&mut self, line: usize, x: f32, y: f32, now: f64) -> bool {
        if self.active(line) {
            return false;
        }
        let (layout, shown) = self.laid_out(line, false);
        let Some((range, checked)) = shown.task.clone() else {
            return false;
        };
        let at = Selection::from_point(&layout, x, y).focus().index();
        let Some(glyph) = shown.task_glyph.clone() else {
            return false;
        };
        if at < glyph.start || at > glyph.end {
            return false;
        }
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

    /// Whether the selection touches any of `lines` while the editor has the keyboard.
    pub(crate) fn touches(&self, lines: &std::ops::Range<usize>) -> bool {
        let (a, b) = self.doc.range();
        self.focused && a.line < lines.end && b.line >= lines.start
    }

    /// Whether the caret is in the front matter, which then shows as YAML.
    pub(crate) fn editing_front_matter(&self) -> bool {
        let (a, _) = self.doc.range();
        self.focused && matches!(self.kinds().get(a.line), Some(LineKind::FrontMatter { .. }))
    }

    /// The link under `(x, y)` in row `line`, as it shows.
    pub(crate) fn link_at(&self, line: usize, x: f32, y: f32) -> Option<String> {
        let (layout, shown) = self.laid_out(line, self.active(line));
        let at = Selection::from_point(&layout, x, y).focus().index();
        shown
            .links
            .iter()
            .find(|(r, _)| r.start <= at && at <= r.end)
            .map(|(_, href)| href.clone())
    }

    /// The note a link in a note in folder `dir` points at, by path from the root; `None` for a
    /// link out of the notebook.
    pub(crate) fn note_of(href: &str, dir: &str) -> Option<String> {
        match crate::notebook::links::resolve(href, dir) {
            crate::notebook::links::NoteLink::Note { path, .. } => Some(path),
            _ => None,
        }
    }

    /// The image files the note shows on lines of their own, by path from its folder.
    pub(crate) fn images(&self) -> Vec<String> {
        self.kinds()
            .iter()
            .filter_map(|k| match k {
                LineKind::Image { src, .. } => Editor::note_of(src, &self.dir),
                _ => None,
            })
            .collect()
    }

    /// The notes the document's links point at that nobody asked about yet.
    pub(crate) fn unchecked_links(&self) -> Vec<String> {
        let mut paths = std::collections::BTreeSet::new();
        for line in self.doc.lines().iter().filter(|l| l.contains("](")) {
            for (_, href) in markdown::shown(line, Marks::Inline).links {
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

/// Where the word behind `index` in `layout`'s text starts, past any space after it.
fn start_of_word_behind(
    layout: &rune::text::parley::Layout<rune::text::Ink>,
    index: usize,
) -> usize {
    let mut cluster = index
        .checked_sub(1)
        .and_then(|i| Cluster::from_byte_index(layout, i));
    while let Some(space) = cluster.filter(|c| c.is_space_or_nbsp()) {
        cluster = space.previous_logical();
    }
    let Some(mut cluster) = cluster else {
        return 0;
    };
    while !cluster.is_word_boundary() {
        let Some(before) = cluster.previous_logical() else {
            break;
        };
        cluster = before;
    }
    cluster.text_range().start
}

/// Where the word ahead of `index` in `layout`'s text ends, past any space before it.
fn end_of_word_ahead(layout: &rune::text::parley::Layout<rune::text::Ink>, index: usize) -> usize {
    let mut cluster = Cluster::from_byte_index(layout, index);
    while let Some(space) = cluster.filter(|c| c.is_space_or_nbsp()) {
        cluster = space.next_logical();
    }
    cluster
        .and_then(|c| c.next_logical_word())
        .map_or(layout.text_len(), |c| c.text_range().start)
}

fn line_of(layout: &rune::text::parley::Layout<rune::text::Ink>, cursor: Cursor) -> usize {
    let y = cursor.geometry(layout, 1.0).y0 as f32;
    layout
        .lines()
        .position(|l| {
            let m = l.metrics();
            y >= m.block_min_coord - 0.5 && y < m.block_max_coord - 0.5
        })
        .unwrap_or(0)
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

fn index_painted_by_line(
    lines: &[String],
    painted: &[crate::markdown::drafts::Painted],
) -> HashMap<usize, Rc<[LineMark]>> {
    let max_end = painted
        .iter()
        .flat_map(|p| &p.source)
        .map(|r| r.end)
        .max()
        .unwrap_or(0);
    if max_end == 0 || lines.is_empty() {
        return HashMap::new();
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
        cache.carry(Some(vec![(0, 0, "prefix ".len())]), &shifted_lines);
        assert!(cache.key.is_some());
        assert_eq!(cache.by_line[&0][0].cols, 13..17);
        assert_eq!(cache.by_line[&2][0].cols, 0..3);
    }
}
