use attn_protocol::AttachBlock;
use attn_term::blocks::{Block, Blocks};
use attn_term::selection::{Point, Selection, join_wrapped_lines};
use attn_term::{Mark, Overlay, OverlayKind, Vt};
use attn_ui::colors::TerminalColors;

use super::{Term, Terminals};

pub(super) type TermBlocks = Blocks<Mark>;

/// The blue the selected block is washed and outlined in.
/// The selected block's wash, 0.08 of the blue, drawn only while its edges show.
const BLOCK_WASH: u8 = 20;
/// The selected block's outline, 0.9 of the blue.
const BLOCK_OUTLINE: u8 = 230;

pub(crate) struct MenuAt {
    pub(crate) block: Option<u64>,
    pub(crate) copies: bool,
    pub(crate) command: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Command,
    Output,
    Whole,
}

impl Terminals {
    pub(crate) fn runs_command(&self, id: &str) -> bool {
        self.panes.get(id).is_some_and(Terminals::command_runs)
    }

    pub(super) fn command_runs(term: &Term) -> bool {
        (term.blocks.pending()).is_some_and(|block| block.output.is_some())
    }

    pub(crate) fn last_exit(&self, id: &str) -> Option<(u64, Option<i32>)> {
        let block = self.panes.get(id)?.blocks.blocks().last()?;
        Some((block.id, block.exit_code))
    }

    pub(super) fn read_prompts(term: &mut Term) {
        let was = Terminals::command_runs(term);
        for event in term.vt.take_prompt_events() {
            let vt = &mut term.vt;
            term.blocks.apply(event.step, event.at, |at| again(vt, at));
        }
        term.command_changed |= was != Terminals::command_runs(term);
    }

    pub(super) fn seed_blocks(term: &mut Term, seeded: &[AttachBlock]) {
        drop(term.vt.take_prompt_events());
        let vt = &mut term.vt;
        let mut mark = |row: Option<i64>, col: Option<i64>| {
            let row = u32::try_from(row?).ok()?;
            vt.mark(row, col.and_then(|c| u16::try_from(c).ok()).unwrap_or(0))
        };
        let mut blocks = Vec::new();
        let mut pending = None;
        for b in seeded {
            let Some(prompt) = mark(Some(b.prompt_row), None) else {
                continue;
            };
            let block = Block {
                id: b.id as u64,
                prompt,
                input: mark(b.input_row, b.input_col),
                output: mark(b.output_start_row, None),
                end: mark(b.end_row, None),
                command: b.command.clone(),
                exit_code: b.exit_code.and_then(|c| i32::try_from(c).ok()),
            };
            if b.pending {
                pending = Some(block);
            } else if block.output.is_some() && block.end.is_some() {
                blocks.push(block);
            }
        }
        term.blocks.seed(blocks, pending);
        term.command_changed |= Terminals::command_runs(term);
    }

    pub(super) fn select_block_at(term: &mut Term, row: u32) {
        let found = (!term.vt.mouse_modes().alternate_screen)
            .then(|| term.blocks.block_at(row))
            .flatten();
        let Some(block) = found else {
            term.view.block = None;
            return;
        };
        term.view.block = Some(block.id);
        let Some(rows) = block.rows() else {
            return;
        };
        if let (Some((input_row, input_col)), true) = (rows.input, row < rows.output) {
            let command = block.command.clone().filter(|c| !c.is_empty());
            let last = rows.output.saturating_sub(1);
            let cols = term.vt.size().0;
            let width = term.vt.row_text(last, 0..cols).trim_end().chars().count() as u16;
            let selection = Selection {
                start: Point {
                    row: input_row,
                    col: input_col,
                },
                end: Point {
                    row: last,
                    col: width.max(input_col + 1),
                },
            };
            term.view.select_command(selection, command, &mut term.vt);
        }
    }

    pub(crate) fn menu_at(&mut self, id: &str, at: (f32, f32)) -> Option<MenuAt> {
        let metrics = self.metrics();
        let term = self.panes.get_mut(id)?;
        if term.vt.mouse_modes().tracking {
            return None;
        }
        let row = super::selection::selection_cell(term, &metrics, at)
            .map(|(_, row)| term.vt.view_top() + u32::from(row));
        let shell = !term.vt.mouse_modes().alternate_screen;
        let block = row
            .filter(|_| shell)
            .and_then(|row| term.blocks.block_at(row));
        let command = block.is_some_and(|b| b.command.as_deref().is_some_and(|c| !c.is_empty()));
        let block = block.map(|b| b.id);
        if block.is_some() && block != term.view.block {
            term.view.block = block;
            self.undrawn = true;
        }
        Some(MenuAt {
            block,
            copies: term.view.selected.is_some() || term.view.block.is_some(),
            command,
        })
    }

    pub(crate) fn block_id(&self, id: &str) -> Option<u64> {
        let term = self.panes.get(id)?;
        term.view.block.filter(|b| term.blocks.block(*b).is_some())
    }

    pub(super) fn block_output_rows(&mut self, id: &str, block: u64) -> Option<Vec<String>> {
        let term = self.panes.get_mut(id)?;
        let rows = term.blocks.block(block)?.rows()?;
        let cols = term.vt.size().0;
        let total = term.vt.history() + u32::from(term.vt.size().1);
        let mut lines: Vec<String> = (rows.output..rows.end.min(total))
            .map(|row| term.vt.row_text(row, 0..cols).trim_end().to_owned())
            .collect();
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        Some(lines)
    }

    pub(crate) fn block_text(&mut self, id: &str, block: u64, part: Part) -> Option<String> {
        let term = self.panes.get_mut(id)?;
        let found = term.blocks.block(block)?;
        let command = found.command.clone().unwrap_or_default();
        let rows = found.rows();
        let mut output = || {
            let rows = rows?;
            let cols = term.vt.size().0;
            let total = term.vt.history() + u32::from(term.vt.size().1);
            let mut lines: Vec<String> = join_wrapped_lines(
                (rows.output..rows.end.min(total))
                    .map(|row| (term.vt.row_text(row, 0..cols), term.vt.row_continues(row))),
            )
            .into_iter()
            .map(|line| line.trim_end().to_owned())
            .collect();
            while lines.last().is_some_and(String::is_empty) {
                lines.pop();
            }
            Some(lines.join("\n"))
        };
        match part {
            Part::Command => Some(command).filter(|c| !c.is_empty()),
            Part::Output => output(),
            Part::Whole => {
                let output = output()?;
                Some(if output.is_empty() {
                    command
                } else {
                    format!("{command}\n{output}")
                })
            }
        }
    }

    pub(crate) fn scroll_to_block(&mut self, id: &str, block: u64, top: bool) {
        let Some(term) = self.panes.get_mut(id) else {
            return;
        };
        let Some(rows) = term.blocks.block(block).and_then(Block::rows) else {
            return;
        };
        let screen = u32::from(term.vt.size().1);
        let first = if top {
            rows.prompt
        } else {
            rows.prompt.max(rows.end.saturating_sub(screen))
        };
        Terminals::scroll_to_row(term, first);
        self.undrawn = true;
    }

    pub(super) fn scroll_to_row(term: &mut Term, row: u32) {
        let history = term.vt.history();
        term.vt.scroll_back_to(history.saturating_sub(row));
        Terminals::hover_moved(term);
    }

    pub(super) fn block_overlays(term: &mut Term, theme: &TerminalColors) -> Vec<Overlay> {
        if term.vt.mouse_modes().alternate_screen {
            return Vec::new();
        }
        let Some(rows) = term
            .view
            .block
            .and_then(|id| term.blocks.block(id))
            .and_then(Block::rows)
        else {
            return Vec::new();
        };
        let (cols, screen) = term.vt.size();
        let top = term.vt.view_top();
        let (first, last) = (rows.prompt, rows.end.saturating_sub(1));
        let shown = top.max(first)..=(top + u32::from(screen) - 1).min(last);
        if shown.is_empty() {
            return Vec::new();
        }
        let spans = first <= top && last >= top + u32::from(screen) - 1;
        shown
            .flat_map(|row| {
                let at = (row - top) as u16;
                let wash = (!spans).then_some(Overlay {
                    row: at,
                    cols: (0, cols),
                    color: theme.block,
                    alpha: BLOCK_WASH,
                    kind: OverlayKind::Wash,
                });
                let outline = Overlay {
                    row: at,
                    cols: (0, cols),
                    color: theme.block,
                    alpha: BLOCK_OUTLINE,
                    kind: OverlayKind::Outline {
                        top: row == first,
                        bottom: row == last,
                    },
                };
                wash.into_iter().chain([outline])
            })
            .collect()
    }
}

fn again(vt: &mut Vt, at: &Mark) -> Option<Mark> {
    let (row, col) = at.point()?;
    vt.mark(row, col)
}
