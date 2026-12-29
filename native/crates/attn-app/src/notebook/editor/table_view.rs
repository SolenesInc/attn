use std::borrow::Cow;
use std::ops::Range;

use attn_ui::Tokens;
use attn_ui::system::{
    Button, Look, Size, TABLE_CELL_PAD_X, Type, table_cell_font, table_ghost_row, table_grid_bar,
    table_grid_cell, table_grid_cell_input, table_grid_cell_text, table_grid_frame, table_grid_row,
    table_raw_overlay, words,
};
use rune::memo::memo;
use rune::text::Affinity;
use rune::{El, Key, KeyEvent, KeyPlatform, TextEdit, Tx, col, el, row};

use super::markdown::Style;
use super::table::{self, TableEdit};
use super::view::{Access, pressed};
use super::{Editor, Kind, Pos};
use crate::State;

pub(super) fn grid_key(editor_key: &str, block_id: u64) -> String {
    format!("{editor_key}.table.{block_id}.grid-view")
}

pub(super) fn raw_button_key(editor_key: &str, block_id: u64) -> String {
    format!("{editor_key}.table.{block_id}.raw")
}

pub(super) fn grid_button_key(editor_key: &str, block_id: u64) -> String {
    format!("{editor_key}.table.{block_id}.grid")
}

pub(super) fn collapsed_raw_toggle(
    editor_key: &str,
    block_id: u64,
    access: Access,
    t: &Tokens,
) -> El {
    let key = editor_key.to_owned();
    let btn = attn_ui::GlyphButton::new(&attn_ui::icon::CODE, "Edit table as markdown")
        .help("Edit table as markdown")
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if let Some(editor) = pressed(state, &key, access, tx)
                && let Some(line) = editor.doc.ids().iter().position(|&id| id == block_id)
            {
                editor.open_table_raw(line, Pos::new(line, 0));
                tx.focus(key.clone(), false);
            }
            crate::notebook::edited_editor(state, &key, tx);
        })
        .build(attn_ui::kit(t))
        .key(raw_button_key(editor_key, block_id));
    table_raw_overlay(btn).group_opacity(0.0, 1.0)
}

pub(super) fn raw_mode_bar(editor_key: &str, block_id: u64, access: Access, t: &Tokens) -> El {
    let key = editor_key.to_owned();
    let btn = Button::new("Grid")
        .size(Size::Compact)
        .look(Look::Quiet)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            let mut focus = None;
            if let Some(editor) = pressed(state, &key, access, tx)
                && let Some(line) = editor.doc.ids().iter().position(|&id| id == block_id)
                && editor.open_table_grid(line, 0, 0)
            {
                focus = editor.active_table_cell_key(&key);
            }
            if let Some(cell) = focus {
                tx.focus_when_shown_and_reveal(cell, false);
            }
            crate::notebook::edited_editor(state, &key, tx);
        })
        .build(t)
        .key(grid_button_key(editor_key, block_id))
        .label("Edit table as grid");
    table_grid_bar(
        row()
            .child(words("Markdown table", Type::Small, t.text_tertiary))
            .child(el().grow(1.0))
            .child(El::from(btn)),
    )
}

pub(super) fn grid(editor_key: &str, te: &TableEdit, width: f32, access: Access, t: &Tokens) -> El {
    let block_id = te.block_id;
    let cols = te.model.cols();
    let align_label = te
        .model
        .align
        .get(te.col)
        .copied()
        .unwrap_or(table::Align::Left)
        .label();
    let bar = table_grid_bar(
        row()
            .child(action_btn(
                format!("{editor_key}.table.{block_id}.align"),
                align_label,
                format!("Cycle column alignment ({align_label})"),
                false,
                editor_key,
                access,
                t,
                |editor, now| {
                    editor.mutate_table(now, |te, _| {
                        te.cycle_align();
                    });
                },
            ))
            .child(action_btn(
                format!("{editor_key}.table.{block_id}.add-row-below"),
                "+ Row",
                "Insert row below".to_owned(),
                false,
                editor_key,
                access,
                t,
                |editor, now| {
                    editor.mutate_table(now, |te, avail| {
                        let next = te.add_row(te.row + 1);
                        te.select_cell(next, te.col, avail);
                    });
                },
            ))
            .child(action_btn(
                format!("{editor_key}.table.{block_id}.add-col"),
                "+ Col",
                "Add column".to_owned(),
                false,
                editor_key,
                access,
                t,
                |editor, now| {
                    editor.mutate_table(now, |te, avail| {
                        let next = te.add_col(te.model.cols());
                        te.select_cell(te.row, next, avail);
                    });
                },
            ))
            .child(action_btn(
                format!("{editor_key}.table.{block_id}.del-row"),
                "− Row",
                "Delete current row".to_owned(),
                te.row == 0,
                editor_key,
                access,
                t,
                |editor, now| {
                    editor.mutate_table(now, |te, avail| {
                        let cur_col = te.col;
                        let cur_row = te.row;
                        if te.remove_row(cur_row) {
                            te.select_cell(cur_row.min(te.model.rows.len() - 1), cur_col, avail);
                        }
                    });
                },
            ))
            .child(action_btn(
                format!("{editor_key}.table.{block_id}.del-col"),
                "− Col",
                "Delete current column".to_owned(),
                cols <= 1,
                editor_key,
                access,
                t,
                |editor, now| {
                    editor.mutate_table(now, |te, avail| {
                        let cur_row = te.row;
                        let cur_col = te.col;
                        if te.remove_col(cur_col) {
                            te.select_cell(cur_row, cur_col.min(te.model.cols() - 1), avail);
                        }
                    });
                },
            ))
            .child(el().grow(1.0))
            .child({
                let key = editor_key.to_owned();
                El::from(
                    Button::new("</> md")
                        .size(Size::Compact)
                        .look(Look::Quiet)
                        .on_press(move |state: &mut State, tx: &mut Tx| {
                            if let Some(editor) = pressed(state, &key, access, tx)
                                && let Some(lines) = editor.table_edit_lines()
                            {
                                let start = lines.start;
                                editor.realign_table(tx.clock());
                                editor.open_table_raw(start, Pos::new(start, 0));
                                tx.focus(key.clone(), false);
                            }
                            crate::notebook::edited_editor(state, &key, tx);
                        })
                        .build(t),
                )
                .key(raw_button_key(editor_key, block_id))
                .label("Edit table as markdown")
            }),
    );
    let col_widths: Cow<'_, [f32]> =
        if te.col_widths.len() == cols && (te.layout_width - width).abs() <= 0.5 {
            Cow::Borrowed(&te.col_widths)
        } else {
            Cow::Owned(te.layout_columns(width))
        };
    let total_width: f32 = col_widths.iter().sum();
    let row_count = te.model.rows.len();
    let band_key = (
        te.open_rev,
        te.structure_rev,
        te.row,
        te.col_rev,
        width.to_bits(),
        t.dark,
    );
    let mut rows = col();
    if te.row > 0 {
        rows = rows.child(memo(
            format!("{editor_key}.table.{block_id}.before"),
            band_key,
            || {
                let mut band = col().w_full();
                for r in 0..te.row {
                    band = band.child(grid_line(editor_key, te, r, &col_widths, width, access, t));
                }
                band
            },
        ));
    }
    if te.row < row_count {
        rows = rows.child(grid_line(
            editor_key,
            te,
            te.row,
            &col_widths,
            width,
            access,
            t,
        ));
    }
    if te.row + 1 < row_count {
        rows = rows.child(memo(
            format!("{editor_key}.table.{block_id}.after"),
            band_key,
            || {
                let mut band = col().w_full();
                for r in te.row + 1..row_count {
                    band = band.child(grid_line(editor_key, te, r, &col_widths, width, access, t));
                }
                band
            },
        ));
    }
    rows = rows.child(ghost_row(editor_key, block_id, access, t));
    let scroll_key = format!("{editor_key}.table.{block_id}.scroll");
    table_grid_frame(bar, rows, total_width, width, scroll_key, t)
        .key(grid_key(editor_key, block_id))
        .role("grid")
        .label("Table editor")
}

fn grid_line(
    editor_key: &str,
    te: &TableEdit,
    r: usize,
    col_widths: &[f32],
    width: f32,
    access: Access,
    t: &Tokens,
) -> El {
    let block_id = te.block_id;
    let header = r == 0;
    if r == te.row {
        let mut line = row();
        for (c, value) in te.model.rows[r].iter().enumerate() {
            let active = c == te.col;
            let align = col_align(te, c);
            let col_w = col_widths.get(c).copied().unwrap_or(0.0);
            line = line.child(if active {
                table_grid_cell(
                    active_cell(editor_key, block_id, r, c, align, &te.cell, access, t),
                    col_w,
                    true,
                    c == 0,
                    t,
                )
            } else {
                inactive_cell(
                    editor_key,
                    block_id,
                    (r, c),
                    col_w,
                    value,
                    header,
                    align,
                    access,
                    t,
                )
            });
        }
        return table_grid_row(line, header, t);
    }
    let row_rev = te.row_revs.get(r).copied().unwrap_or(0);
    let memo_key = format!("{editor_key}.table.{block_id}.row.{r}");
    memo(
        memo_key,
        (te.open_rev, row_rev, te.col_rev, width.to_bits(), t.dark),
        || {
            let mut line = row();
            for (c, value) in te.model.rows[r].iter().enumerate() {
                let align = col_align(te, c);
                let col_w = col_widths.get(c).copied().unwrap_or(0.0);
                line = line.child(inactive_cell(
                    editor_key,
                    block_id,
                    (r, c),
                    col_w,
                    value,
                    header,
                    align,
                    access,
                    t,
                ));
            }
            table_grid_row(line, header, t)
        },
    )
}

fn col_align(te: &TableEdit, col: usize) -> rune::Align {
    te.model
        .align
        .get(col)
        .copied()
        .unwrap_or(table::Align::Left)
        .rune_align()
}

#[allow(clippy::too_many_arguments)]
fn inactive_cell(
    editor_key: &str,
    block_id: u64,
    (r, c): (usize, usize),
    col_w: f32,
    value: &str,
    header: bool,
    align: rune::Align,
    access: Access,
    t: &Tokens,
) -> El {
    let key = editor_key.to_owned();
    let shown = super::markdown::shown_inline(value);
    let spans = super::view::spans(&shown, false, Some(t));
    let strikes: Vec<_> = shown
        .styles
        .iter()
        .filter(|(_, style)| *style == Style::Strike)
        .map(|(range, _)| (range.start, range.end, None))
        .collect();
    table_grid_cell(
        table_grid_cell_text(shown.text, spans, strikes, header, align, t),
        col_w,
        false,
        c == 0,
        t,
    )
    .key(table::cell_key(editor_key, block_id, r, c))
    .label(cell_aria_label(r, c, value))
    .on_press(move |state: &mut State, tx: &mut Tx| {
        let mut focus = None;
        if let Some(editor) = pressed(state, &key, access, tx) {
            let avail = editor.wide_width();
            if let Some(te) = editor.table_edit.as_mut() {
                te.select_cell(r, c, avail);
                focus = Some(table::cell_key(&key, te.block_id, te.row, te.col));
            }
        }
        if let Some(cell) = focus {
            tx.focus_when_shown_and_reveal(cell, false);
        }
        state.notebook.revision += 1;
    })
}

fn ghost_row(editor_key: &str, block_id: u64, access: Access, t: &Tokens) -> El {
    let add_row_editor = editor_key.to_owned();
    table_ghost_row(el().child(words("+ Row", Type::Small, t.text_tertiary)), t)
        .key(format!("{editor_key}.table.{block_id}.add-row"))
        .role("button")
        .label("Add row")
        .on_press(move |state: &mut State, tx: &mut Tx| {
            let mut focus = None;
            if let Some(editor) = pressed(state, &add_row_editor, access, tx) {
                editor.mutate_table(tx.clock(), |te, avail| {
                    let next = te.add_row(te.model.rows.len());
                    te.select_cell(next, 0, avail);
                });
                focus = editor.active_table_cell_key(&add_row_editor);
            }
            if let Some(cell) = focus {
                tx.focus_when_shown_and_reveal(cell, false);
            }
            crate::notebook::edited_editor(state, &add_row_editor, tx);
        })
}

#[allow(clippy::too_many_arguments)]
fn action_btn(
    key: String,
    text: &'static str,
    aria: String,
    disabled: bool,
    editor_key: &str,
    access: Access,
    t: &Tokens,
    mutate: fn(&mut Editor, f64),
) -> El {
    let editor_key = editor_key.to_owned();
    El::from(
        Button::new(text)
            .size(Size::Compact)
            .look(Look::Quiet)
            .disabled(disabled)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                let mut focus = None;
                if let Some(editor) = pressed(state, &editor_key, access, tx) {
                    mutate(editor, tx.clock());
                    focus = editor.active_table_cell_key(&editor_key);
                }
                if let Some(cell) = focus {
                    tx.focus_when_shown_and_reveal(cell, false);
                }
                crate::notebook::edited_editor(state, &editor_key, tx);
            })
            .build(t),
    )
    .key(key)
    .label(aria)
}

fn cell_aria_label(row: usize, col: usize, value: &str) -> String {
    let kind = if row == 0 { "Header" } else { "Cell" };
    if value.is_empty() {
        format!("{kind} row {} column {}", row + 1, col + 1)
    } else {
        format!("{kind} row {} column {}: {value}", row + 1, col + 1)
    }
}

#[allow(clippy::too_many_arguments)]
fn active_cell(
    editor_key: &str,
    block_id: u64,
    r: usize,
    c: usize,
    align: rune::Align,
    cell: &TextEdit,
    access: Access,
    t: &Tokens,
) -> El {
    let edit_key = editor_key.to_owned();
    let change_key = editor_key.to_owned();
    let key_editor = editor_key.to_owned();
    let expected = table::cell_key(editor_key, block_id, r, c);
    let check_key = expected.clone();
    table_grid_cell_input(cell, r == 0, align, t)
        .key(expected)
        .label(cell_aria_label(r, c, &cell.text))
        .on_edit(move |state: &mut State| {
            let matches = access(state, &edit_key)
                .and_then(|e| e.table_edit.as_ref())
                .is_some_and(|te| te.block_id == block_id && te.row == r && te.col == c);
            if matches {
                return &mut access(state, &edit_key)
                    .expect("checked above")
                    .table_edit
                    .as_mut()
                    .expect("checked above")
                    .cell;
            }
            state.notebook.closed_input = TextEdit::default();
            &mut state.notebook.closed_input
        })
        .on_input_change(move |state: &mut State, tx: &mut Tx| {
            let mut changed = false;
            if let Some(editor) = access(state, &change_key) {
                changed = editor.commit_table_cell(tx.clock());
                if editor.active_table_cell_key(&change_key).as_deref() != Some(check_key.as_str())
                {
                    focus_after_table_change(editor, &change_key, tx);
                }
            }
            if changed {
                crate::notebook::edited_editor(state, &change_key, tx);
            } else {
                state.notebook.revision += 1;
            }
        })
        .on_input_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            cell_key(state, &key_editor, access, ev, tx)
        })
        .on_input_selection(|state: &mut State, _| {
            state.notebook.revision += 1;
        })
}

fn can_move_vertically_in_cell(te: &TableEdit, avail_width: f32, delta: isize) -> bool {
    let col_w = te
        .col_widths
        .get(te.col)
        .copied()
        .filter(|_| (te.layout_width - avail_width).abs() <= 0.5)
        .unwrap_or_else(|| {
            te.layout_columns(avail_width)
                .get(te.col)
                .copied()
                .unwrap_or(avail_width)
        });
    let inner_w = (col_w - 2.0 * TABLE_CELL_PAD_X).max(1.0);
    let font = table_cell_font(te.row == 0);
    let layout = rune::text::layout(&te.cell.text, &[], font, Some(inner_w));
    let at = te.cell.focus.min(te.cell.text.len());
    layout
        .move_line(at, Affinity::Downstream, delta > 0, None)
        .is_some()
}

fn cell_key(
    state: &mut State,
    editor_key: &str,
    access: Access,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    let m = ev.mods;
    let plain = !(m.cmd || m.ctrl || m.alt || m.shift);
    let shift_only = m.shift && !(m.cmd || m.ctrl || m.alt);
    if matches!(&ev.key, Key::Command('f')) && !m.shift {
        if let Some(editor) = access(state, editor_key) {
            super::find::open(editor, editor_key, tx);
            state.notebook.revision += 1;
            return true;
        }
        return false;
    }
    let is_document = access(state, editor_key).is_some_and(|editor| editor.is_document());
    if is_document
        && super::margin::is_refine_key(ev)
        && super::margin::open_menu(state, editor_key, tx)
    {
        return true;
    }
    if is_document
        && crate::notebook::agent::is_send_key(state, ev, tx)
        && crate::notebook::agent::send_active(state, tx)
    {
        return true;
    }
    let Some(editor) = access(state, editor_key) else {
        return false;
    };
    let Some(lines) = editor.table_edit_lines() else {
        return false;
    };
    let (rows, cols, r, c) = {
        let Some(te) = editor.table_edit.as_ref() else {
            return false;
        };
        (te.model.rows.len(), te.model.cols(), te.row, te.col)
    };
    let is_redo = matches!(&ev.key, Key::Command('z') if m.shift)
        || (attn_ui::platform() != KeyPlatform::Mac && matches!(&ev.key, Key::Command('y')));
    let is_undo = matches!(&ev.key, Key::Command('z') if !m.shift && !m.alt);
    if is_redo || is_undo {
        let start_line = lines.start;
        if is_redo {
            editor.doc.redo();
        } else {
            editor.doc.undo();
        }
        if start_line < editor.doc.len()
            && let Some(te) = editor.table_edit.as_mut()
        {
            let id = editor.doc.id(start_line);
            te.block_id = id;
            editor.editing_block = Some(id);
        }
        editor.refresh();
        focus_after_table_change(editor, editor_key, tx);
        crate::notebook::edited_editor(state, editor_key, tx);
        return true;
    }
    let avail = editor.wide_width();
    match &ev.key {
        Key::Tab if plain => {
            let mut appended = false;
            if c + 1 < cols {
                if let Some(te) = editor.table_edit.as_mut() {
                    te.select_cell(r, c + 1, avail);
                }
            } else if r + 1 < rows {
                if let Some(te) = editor.table_edit.as_mut() {
                    te.select_cell(r + 1, 0, avail);
                }
            } else {
                editor.mutate_table(tx.clock(), |te, avail| {
                    let next = te.add_row(te.model.rows.len());
                    te.select_cell(next, 0, avail);
                });
                appended = true;
            }
            focus_after_table_change(editor, editor_key, tx);
            if appended {
                crate::notebook::edited_editor(state, editor_key, tx);
            } else {
                state.notebook.revision += 1;
            }
            true
        }
        Key::Tab if shift_only => {
            if let Some(te) = editor.table_edit.as_mut() {
                if c > 0 {
                    te.select_cell(r, c - 1, avail);
                } else if r > 0 {
                    te.select_cell(r - 1, cols - 1, avail);
                }
            }
            focus_after_table_change(editor, editor_key, tx);
            state.notebook.revision += 1;
            true
        }
        Key::Enter if plain => {
            let mut appended = false;
            if r + 1 < rows {
                if let Some(te) = editor.table_edit.as_mut() {
                    te.select_cell(r + 1, c, avail);
                }
            } else {
                editor.mutate_table(tx.clock(), |te, avail| {
                    let next = te.add_row(te.model.rows.len());
                    te.select_cell(next, c, avail);
                });
                appended = true;
            }
            focus_after_table_change(editor, editor_key, tx);
            if appended {
                crate::notebook::edited_editor(state, editor_key, tx);
            } else {
                state.notebook.revision += 1;
            }
            true
        }
        Key::Up if plain => {
            if editor
                .table_edit
                .as_ref()
                .is_some_and(|te| can_move_vertically_in_cell(te, avail, -1))
            {
                return false;
            }
            if r > 0 {
                if let Some(te) = editor.table_edit.as_mut() {
                    te.select_cell(r - 1, c, avail);
                }
                focus_after_table_change(editor, editor_key, tx);
                state.notebook.revision += 1;
            } else if let Some(prev) = lines.start.checked_sub(1) {
                exit_grid(
                    editor,
                    editor_key,
                    Pos::new(prev, editor.doc.line(prev).len()),
                    tx,
                );
                crate::notebook::edited_editor(state, editor_key, tx);
            }
            true
        }
        Key::Down if plain => {
            if editor
                .table_edit
                .as_ref()
                .is_some_and(|te| can_move_vertically_in_cell(te, avail, 1))
            {
                return false;
            }
            if r + 1 < rows {
                if let Some(te) = editor.table_edit.as_mut() {
                    te.select_cell(r + 1, c, avail);
                }
                focus_after_table_change(editor, editor_key, tx);
                state.notebook.revision += 1;
            } else {
                let to = if lines.end < editor.doc.len() {
                    Pos::new(lines.end, 0)
                } else {
                    editor.doc.end()
                };
                exit_grid(editor, editor_key, to, tx);
                crate::notebook::edited_editor(state, editor_key, tx);
            }
            true
        }
        Key::Escape if plain => {
            exit_grid(editor, editor_key, Pos::new(lines.start, 0), tx);
            crate::notebook::edited_editor(state, editor_key, tx);
            true
        }
        _ => false,
    }
}

fn focus_after_table_change(editor: &mut Editor, editor_key: &str, tx: &mut Tx) {
    if let Some(cell) = editor.active_table_cell_key(editor_key) {
        tx.focus_when_shown_and_reveal(cell, false);
    } else {
        editor.focused = true;
        tx.focus(editor_key.to_owned(), false);
    }
}

fn exit_grid(editor: &mut Editor, editor_key: &str, to: Pos, tx: &mut Tx) {
    editor.realign_table(tx.clock());
    editor.table_edit = None;
    editor.editing_block = None;
    editor.focused = true;
    editor.move_to(to, false);
    editor.refresh();
    tx.focus(editor_key.to_owned(), false);
}

pub(super) fn write_back(
    editor: &mut Editor,
    lines: Range<usize>,
    kind: Kind,
    merge: bool,
    now: f64,
) {
    let serialized = {
        let Some(te) = editor.table_edit.as_ref() else {
            return;
        };
        te.model.serialize()
    };
    let start_line = lines.start;
    let last_line = lines.end.saturating_sub(1);
    let start = Pos::new(start_line, 0);
    let end = Pos::new(last_line, editor.doc.line(last_line).len());
    editor
        .doc
        .replace_minimal((start, end), &serialized, start, (kind, merge), now);
    let block_id = editor.doc.id(start_line);
    editor.editing_block = Some(block_id);
    if let Some(te) = editor.table_edit.as_mut() {
        te.block_id = block_id;
        te.synced_rev = editor.doc.revision;
    }
    editor.refresh();
}
