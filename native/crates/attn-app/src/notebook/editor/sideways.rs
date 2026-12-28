use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use attn_ui::system::{Reading, SideScroll};

use super::{CODE_BAND_INSET, Editor, LineKind, view};

const CARET_ROOM: f32 = 2.0;
const BESIDE_CARET: f32 = 24.0;
const WIDEST_CHARACTER: f32 = 2.5;
const TAB: f32 = 4.0;

/// How far each code or diagram block is scrolled sideways, by the id of its first line.
#[derive(Clone, Debug, Default)]
pub(super) struct Sideways(RefCell<HashMap<u64, Block>>);

#[derive(Clone, Debug, Default)]
struct Block {
    scroll: SideScroll,
    widest: Option<Widest>,
}

#[derive(Clone, Copy, Debug)]
struct Widest {
    revision: u64,
    character: f32,
    width: f32,
}

impl Sideways {
    pub(super) fn keep_only(&mut self, ids: &[u64]) {
        let blocks = self.0.get_mut();
        if !blocks.is_empty() {
            blocks.retain(|id, _| ids.contains(id));
        }
    }
}

impl Editor {
    fn slides(&self, i: usize) -> bool {
        matches!(
            self.kinds()[i],
            LineKind::Fence { .. } | LineKind::Code { .. } | LineKind::Mermaid { fence: false, .. }
        )
    }

    fn code_box_width(&self, i: usize) -> f32 {
        let band = match self.kinds()[i] {
            LineKind::Mermaid { .. } => self.width,
            _ => view::wide_block_width(self),
        };
        (band - 2.0 * CODE_BAND_INSET).max(1.0)
    }

    pub(super) fn code_text_width(&self, i: usize) -> f32 {
        let room = self.code_box_width(i);
        if !self.slides(i) {
            return room;
        }
        let composing = self.preedit.as_deref().map_or(0.0, |typed| {
            rune::text::advance(typed, Reading::Code.written())
        });
        room.max(self.widest_line(self.code_block(i)) + composing + CARET_ROOM)
    }

    pub(super) fn block_scroll(&self, i: usize) -> SideScroll {
        let block = self.code_block(i);
        let content = block
            .clone()
            .find(|&line| self.slides(line))
            .map_or(0.0, |line| self.code_text_width(line));
        let scroll = self
            .sideways
            .0
            .borrow_mut()
            .entry(self.doc.id(block.start))
            .or_default()
            .scroll
            .clone();
        scroll.fit(self.code_box_width(i), content);
        scroll
    }

    pub(super) fn side_scroll(&self, i: usize) -> Option<SideScroll> {
        self.slides(i).then(|| self.block_scroll(i))
    }

    pub(crate) fn scroll_caret_into_box(&self) {
        let line = self.doc.caret.line;
        let Some(scroll) = self.side_scroll(line) else {
            return;
        };
        let composing = self.preedit.as_deref().map_or(0.0, |typed| {
            rune::text::advance(typed, Reading::Code.written())
        });
        let x = self.caret_rect()[0] + composing;
        let beside = if self.dragging { 0.0 } else { BESIDE_CARET };
        scroll.show(x, x + CARET_ROOM, beside);
    }

    fn widest_line(&self, block: Range<usize>) -> f32 {
        let style = Reading::Code.written();
        let character = rune::text::advance("0", style);
        let revision = self.doc.revision;
        let mut blocks = self.sideways.0.borrow_mut();
        let known = blocks.entry(self.doc.id(block.start)).or_default();
        if let Some(widest) = known.widest
            && widest.revision == revision
            && widest.character == character
        {
            return widest.width;
        }
        let measured = |line: &str| rune::text::layout(line, &[], style, None).size().0.ceil();
        let plain = |line: &&String| line.is_ascii() && !line.contains('\t');
        let lines = || {
            block
                .clone()
                .filter(|&i| self.slides(i))
                .map(|i| &self.doc.lines()[i])
        };
        let longest = lines().filter(plain).max_by_key(|line| line.len());
        let mut width = longest.map_or(0.0, |line| measured(line));
        for line in lines().filter(|line| !plain(line)) {
            let tabs = line.matches('\t').count() as f32;
            let at_most = line.chars().count() as f32 * WIDEST_CHARACTER + tabs * TAB;
            if at_most * character > width {
                width = width.max(measured(line));
            }
        }
        known.widest = Some(Widest {
            revision,
            character,
            width,
        });
        width
    }
}
