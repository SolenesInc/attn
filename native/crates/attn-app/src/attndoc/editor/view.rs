use attn_markdown::json::Value;
use attn_ui::system::{
    ATTNDOC_WIDE_MEASURE, Button, Look, Reading, Size, Type, WRITTEN_MEASURE, attndoc_block_gutter,
    attndoc_block_gutter_add, attndoc_block_gutter_handle, attndoc_block_input, attndoc_block_row,
    attndoc_callout, attndoc_chip_strip, attndoc_code_frame, attndoc_column_pane,
    attndoc_column_splitter, attndoc_columns_row, attndoc_divider, attndoc_entity_chip,
    attndoc_format_bar, attndoc_image_frame, attndoc_insert_menu, attndoc_insert_menu_heading,
    attndoc_insert_menu_row, attndoc_list_row, attndoc_page, attndoc_quote_frame,
    attndoc_quote_of_blocks, attndoc_quoted_block_row, attndoc_row_tight, attndoc_row_wrap,
    attndoc_stack_tight, attndoc_table_cell, attndoc_table_col_resize_handle, attndoc_table_frame,
    attndoc_toggle, attndoc_toggle_chevron, attndoc_toolbar, attndoc_unknown_block,
    hears_press_outside, list_marker_box, menu_mark, table_grid_row, task_ring, words,
};
use attn_ui::{Tokens, icon};
use rune::{
    Align, El, Icon, Key, KeyEvent, KeyPlatform, Phase, Side, TextEdit, Tx, col, el, memo, row,
};
use rune_kit::MenuItem;

use super::chips::{ChipLookup, ResolvedChip, chips_in_block};
use super::{AttnDocEditor, ColDrag, SlashOpener, TableDrag, snap_char_boundary};
use crate::State;
use crate::attndoc::Block;
use crate::files::place::From;
use crate::markdown::{diagram_comments::Takes, ids};
use crate::reads::Reads;
use crate::references::{self, Ids, Subject};

pub(crate) type Read = for<'a> fn(&'a State, &str) -> Option<&'a AttnDocEditor>;
pub(crate) type Access = for<'a> fn(&'a mut State, &str) -> Option<&'a mut AttnDocEditor>;
pub(crate) type OnEdited = fn(&mut State, &str, &mut Tx);

pub(crate) fn input_key(editor_key: &str, block_id: &str) -> String {
    format!("{editor_key}.block.{block_id}.input")
}

pub(crate) fn view(
    editor: &AttnDocEditor,
    editor_key: &str,
    label: &str,
    lookup: &ChipLookup<'_>,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let mut children = Vec::new();
    if !editor.read_only {
        children.push(top_toolbar(editor, editor_key, access, on_edited, t));
    }
    for blk in &editor.doc.blocks {
        children.push(render_block(
            editor, blk, editor_key, lookup, access, on_edited, t,
        ));
    }
    attndoc_page(editor.is_wide(), children)
        .key(editor_key.to_owned())
        .role("region")
        .label(label.to_owned())
}

fn top_toolbar(
    editor: &AttnDocEditor,
    editor_key: &str,
    (read, write): (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let width_label = if editor.is_wide() { "Wide" } else { "Normal" };
    let ek = editor_key.to_owned();
    let width_btn: El = Button::new(format!("Width: {width_label}"))
        .size(Size::Compact)
        .look(Look::Quiet)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if let Some(ed) = write(state, &ek) {
                ed.toggle_page_width();
                on_edited(state, &ek, tx);
            }
        })
        .build(t)
        .key(format!("{editor_key}.page-width"))
        .label(format!("Page width: {width_label}"))
        .into();

    let ek_u = editor_key.to_owned();
    let undo_btn: El = Button::new("Undo")
        .size(Size::Compact)
        .look(Look::Quiet)
        .disabled(!editor.can_undo())
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if !read(state, &ek_u).is_some_and(AttnDocEditor::can_undo) {
                return;
            }
            let focus = write(state, &ek_u).and_then(AttnDocEditor::undo);
            if let Some(id) = focus {
                tx.focus_when_shown_and_reveal(input_key(&ek_u, &id), false);
            }
            on_edited(state, &ek_u, tx);
        })
        .build(t)
        .key(format!("{editor_key}.undo"))
        .label("Undo")
        .into();

    let ek_r = editor_key.to_owned();
    let redo_btn: El = Button::new("Redo")
        .size(Size::Compact)
        .look(Look::Quiet)
        .disabled(!editor.can_redo())
        .on_press(move |state: &mut State, tx: &mut Tx| {
            if !read(state, &ek_r).is_some_and(AttnDocEditor::can_redo) {
                return;
            }
            let focus = write(state, &ek_r).and_then(AttnDocEditor::redo);
            if let Some(id) = focus {
                tx.focus_when_shown_and_reveal(input_key(&ek_r, &id), false);
            }
            on_edited(state, &ek_r, tx);
        })
        .build(t)
        .key(format!("{editor_key}.redo"))
        .label("Redo")
        .into();

    attndoc_toolbar(vec![undo_btn, redo_btn, el().grow(1.0), width_btn], t)
}

fn floating_format_bar(
    editor_key: &str,
    block_id: &str,
    write: Access,
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let mut items = Vec::new();
    for (tag, label, aria) in [
        ("b", "B", "Bold"),
        ("i", "I", "Italic"),
        ("code", "</>", "Inline code"),
        ("s", "S", "Strikethrough"),
    ] {
        let ek = editor_key.to_owned();
        let bid = block_id.to_owned();
        let btn: El = Button::new(label)
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                if let Some(ed) = write(state, &ek)
                    && ed.toggle_format(&bid, tag)
                {
                    on_edited(state, &ek, tx);
                }
            })
            .build(t)
            .key(format!("{editor_key}.format-bar.{tag}"))
            .label(aria)
            .into();
        items.push(btn);
    }
    attndoc_format_bar(format!("{editor_key}.format-bar"), items, t)
}

/// The chip of a seed or an agent: the letters of an id in its label copy it, and the rest of the
/// chip opens what it names.
fn reference_chip(key: String, chip: ResolvedChip, named: Subject, t: &Tokens) -> El {
    let shown = named.short().unwrap_or_default();
    let opens = {
        let (key, target, in_garden) = (key.clone(), named.clone(), chip.kind == "seed");
        move |state: &mut State, tx: &mut Tx| match (&target, in_garden) {
            (Subject::Seed(id), true) => crate::garden::open_seed(state, id, tx),
            _ => open_from_chip(&key, target.clone(), tx),
        }
    };
    let (pressed, from_ids, from_menu) = (opens.clone(), opens.clone(), opens);
    let ids = Ids::there(named.clone(), &chip.label, &shown)
        .opening(move |state, _, tx| from_ids(state, tx));
    let marks = |label: El| ids.on(label, t);
    let chip = attndoc_entity_chip(key.clone(), &chip.kind, chip.label.clone(), true, marks, t)
        .on_press(pressed);
    references::named(chip, key, named, move |state, _, tx| from_menu(state, tx))
}

fn open_from_chip(chip: &str, target: Subject, tx: &mut Tx) {
    tx.layout_of(chip.to_owned(), move |state: &mut State, words, tx| {
        let (href, from) = (references::href(&target), From::here(state));
        ids::open_at(state, &href, target, words.unwrap_or_default(), from, tx);
    });
}

fn render_chip_strip(
    blk: &Block,
    editor_key: &str,
    lookup: &ChipLookup<'_>,
    t: &Tokens,
) -> Option<El> {
    let chips = chips_in_block(blk, lookup);
    if chips.is_empty() {
        return None;
    }
    let mut chip_els = Vec::with_capacity(chips.len());
    for (idx, chip) in chips.into_iter().enumerate() {
        let chip_key = format!("{editor_key}.block.{}.chip.{idx}", blk.id);
        if let Some(named) = chip.names().filter(|_| chip.resolved) {
            chip_els.push(reference_chip(chip_key, chip, named, t));
            continue;
        }
        let unmarked = |label: El| label;
        let mut pill =
            attndoc_entity_chip(chip_key, &chip.kind, chip.label, chip.resolved, unmarked, t);
        if chip.resolved {
            let kind = chip.kind.clone();
            let target = chip.target.clone();
            let ek_chip = editor_key.to_owned();
            pill = pill.on_press(move |state: &mut State, tx: &mut Tx| match kind.as_str() {
                "doc" => crate::notebook::open_doc_chip(state, &ek_chip, &target, tx),
                "link" => crate::notebook::open_attndoc_link(state, &ek_chip, &target, tx),
                _ => {}
            });
        }
        chip_els.push(pill);
    }
    Some(attndoc_chip_strip(chip_els))
}

fn render_block(
    editor: &AttnDocEditor,
    blk: &Block,
    editor_key: &str,
    lookup: &ChipLookup<'_>,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let content = render_block_content(editor, blk, editor_key, lookup, access, on_edited, t);
    let row = if editor.read_only {
        content
    } else {
        let gutter = render_gutter(editor, blk, editor_key, access.1, on_edited, t);
        attndoc_block_row(gutter, content, editor.has_keyboard(&blk.id), t)
    };
    row.key(format!("{editor_key}.block.{}", blk.id))
}

fn render_quoted_block(
    editor: &AttnDocEditor,
    blk: &Block,
    editor_key: &str,
    lookup: &ChipLookup<'_>,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let content = render_block_content(editor, blk, editor_key, lookup, access, on_edited, t);
    let row = if editor.read_only {
        content
    } else {
        attndoc_quoted_block_row(
            render_gutter_handle(blk, editor_key, access.1, on_edited, t),
            menu_is_open(editor, blk),
            content,
            editor.has_keyboard(&blk.id),
            t,
        )
    };
    row.key(format!("{editor_key}.block.{}", blk.id))
}

fn render_block_content(
    editor: &AttnDocEditor,
    blk: &Block,
    editor_key: &str,
    lookup: &ChipLookup<'_>,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let body = render_block_body(editor, blk, editor_key, lookup, access, on_edited, t);
    col()
        .w_full()
        .child(body)
        .children(render_chip_strip(blk, editor_key, lookup, t))
}

fn menu_is_open(editor: &AttnDocEditor, blk: &Block) -> bool {
    editor.block_menu.as_deref() == Some(blk.id.as_str())
}

fn handle_key(editor_key: &str, block_id: &str) -> String {
    format!("{editor_key}.block.{block_id}.handle")
}

fn render_gutter(
    editor: &AttnDocEditor,
    blk: &Block,
    editor_key: &str,
    write: Access,
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let ek = editor_key.to_owned();
    let bid = blk.id.clone();
    let add = attndoc_block_gutter_add(
        format!("{editor_key}.block.{}.add", blk.id),
        format!("Add a block below {}", blk.id),
        t,
    )
    .on_press(move |state: &mut State, tx: &mut Tx| {
        if let Some(id) = write(state, &ek).and_then(|ed| ed.add_block_below(&bid)) {
            tx.focus_when_shown_and_reveal(input_key(&ek, &id), false);
            on_edited(state, &ek, tx);
        }
    })
    .focusable(false);
    let handle = render_gutter_handle(blk, editor_key, write, on_edited, t);
    attndoc_block_gutter(vec![add, handle], menu_is_open(editor, blk))
}

fn render_gutter_handle(
    blk: &Block,
    editor_key: &str,
    write: Access,
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let ek_drag = editor_key.to_owned();
    let bid_drag = blk.id.clone();
    attndoc_block_gutter_handle(
        handle_key(editor_key, &blk.id),
        format!("Block actions for {}", blk.id),
        t,
    )
    .on_drag(move |state: &mut State, d: &mut rune::Drag, tx: &mut Tx| {
        if d.phase != Phase::Up {
            return;
        }
        let mut mutated = false;
        let mut focus = None;
        if let Some(ed) = write(state, &ek_drag)
            && !d.cancelled()
        {
            if d.dx.abs() < 6.0 && d.dy.abs() < 6.0 {
                ed.block_menu = Some(bid_drag.clone());
                state.notebook.revision += 1;
            } else if d.dx.abs() >= 60.0 && d.dx.abs() > d.dy.abs() {
                focus = ed.split_block_into_columns(&bid_drag);
                mutated = focus.is_some();
            } else if d.dy.abs() >= 20.0 {
                let delta = if d.dy > 0.0 { 1 } else { -1 };
                mutated = ed.move_block_relative(&bid_drag, delta);
            }
        }
        if let Some(id) = focus {
            tx.focus_when_shown_and_reveal(input_key(&ek_drag, &id), false);
        }
        if mutated {
            on_edited(state, &ek_drag, tx);
        }
    })
}

fn render_block_body(
    editor: &AttnDocEditor,
    blk: &Block,
    editor_key: &str,
    lookup: &ChipLookup<'_>,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let (read, write) = access;
    match blk.t.as_str() {
        "p" => block_text_field(
            editor,
            blk,
            Reading::Text,
            false,
            Align::Start,
            Some(
                match editor.slash_menu.as_ref().filter(|m| m.block_id == blk.id) {
                    Some(menu) if menu.opened_by == SlashOpener::AddButton => "Type to filter…",
                    _ => "Type text, or / for commands…",
                },
            ),
            editor_key,
            access,
            on_edited,
            t,
        ),
        "h1" | "h2" | "h3" => {
            let role = match blk.t.as_str() {
                "h1" => Reading::Title,
                "h2" => Reading::Heading,
                _ => Reading::Subheading,
            };
            let heading_input = block_text_field(
                editor,
                blk,
                role,
                false,
                Align::Start,
                Some("Heading"),
                editor_key,
                access,
                on_edited,
                t,
            );
            let toggleable = blk
                .attrs
                .get("toggleable")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if toggleable || !blk.kids.is_empty() {
                let collapsed = blk
                    .attrs
                    .get("collapsed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let chevron =
                    toggle_chevron_button(blk, !collapsed, editor_key, write, on_edited, t);
                let kids = (!blk.kids.is_empty()).then(|| {
                    attndoc_stack_tight(
                        blk.kids
                            .iter()
                            .map(|k| {
                                render_block(editor, k, editor_key, lookup, access, on_edited, t)
                            })
                            .collect(),
                    )
                });
                attndoc_toggle(!collapsed, chevron, heading_input, kids)
            } else {
                heading_input
            }
        }
        "quote" if blk.kids.is_empty() => attndoc_quote_frame(
            block_text_field(
                editor,
                blk,
                Reading::Text,
                true,
                Align::Start,
                Some("Quote"),
                editor_key,
                access,
                on_edited,
                t,
            ),
            t,
        ),
        "quote" => {
            let kids = blk
                .kids
                .iter()
                .map(|k| render_quoted_block(editor, k, editor_key, lookup, access, on_edited, t))
                .collect();
            if editor.read_only {
                attndoc_quote_frame(attndoc_stack_tight(kids), t)
            } else {
                attndoc_quote_of_blocks(kids, t)
            }
        }
        "todo" => {
            let checked = blk
                .attrs
                .get("checked")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let ek = editor_key.to_owned();
            let bid = blk.id.clone();
            let ring = task_ring(checked, t)
                .key(format!("{editor_key}.block.{}.check", blk.id))
                .role("checkbox")
                .label(if checked {
                    "Uncheck task"
                } else {
                    "Check task"
                })
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(ed) = write(state, &ek)
                        && ed.toggle_todo(&bid)
                    {
                        on_edited(state, &ek, tx);
                    }
                });
            let body = block_text_field(
                editor,
                blk,
                Reading::Text,
                false,
                Align::Start,
                Some("To-do"),
                editor_key,
                access,
                on_edited,
                t,
            );
            attndoc_list_row(ring, body, None)
        }
        "ul" | "ol" => {
            let ordered = blk.t == "ol";
            let mut items = Vec::with_capacity(blk.kids.len());
            for (idx, item) in blk.kids.iter().enumerate() {
                let marker_text = if ordered {
                    format!("{}.", idx + 1)
                } else {
                    "•".to_owned()
                };
                let marker = list_marker_box(marker_text, 24.0, ordered, t.accent.alpha(0.75));
                let body = block_text_field(
                    editor,
                    item,
                    Reading::Text,
                    false,
                    Align::Start,
                    Some("List item"),
                    editor_key,
                    access,
                    on_edited,
                    t,
                );
                let nested = (!item.kids.is_empty()).then(|| {
                    attndoc_stack_tight(
                        item.kids
                            .iter()
                            .map(|k| {
                                render_block(editor, k, editor_key, lookup, access, on_edited, t)
                            })
                            .collect(),
                    )
                });
                items.push(
                    attndoc_list_row(marker, body, nested)
                        .key(format!("{editor_key}.block.{}", item.id)),
                );
            }
            attndoc_stack_tight(items)
        }
        "li" => {
            let marker = list_marker_box("•".to_owned(), 24.0, false, t.accent.alpha(0.75));
            let body = block_text_field(
                editor,
                blk,
                Reading::Text,
                false,
                Align::Start,
                Some("List item"),
                editor_key,
                access,
                on_edited,
                t,
            );
            attndoc_list_row(marker, body, None)
        }
        "divider" => attndoc_divider(t),
        "callout" => {
            let tone = blk
                .attrs
                .get("tone")
                .and_then(Value::as_str)
                .unwrap_or("note");
            let ek = editor_key.to_owned();
            let bid = blk.id.clone();
            let tone_btn: El = Button::new(tone.to_uppercase())
                .size(Size::Compact)
                .look(Look::Quiet)
                .disabled(editor.read_only)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(ed) = write(state, &ek)
                        && ed.cycle_callout_tone(&bid)
                    {
                        on_edited(state, &ek, tx);
                    }
                })
                .build(t)
                .key(format!("{editor_key}.block.{}.tone", blk.id))
                .label(format!("Callout tone: {tone}"))
                .into();
            let kids_el = attndoc_stack_tight(
                blk.kids
                    .iter()
                    .map(|k| render_block(editor, k, editor_key, lookup, access, on_edited, t))
                    .collect(),
            );
            attndoc_callout(tone, tone_btn, kids_el, t)
        }
        "toggle" => {
            let collapsed = blk
                .attrs
                .get("collapsed")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let chevron = toggle_chevron_button(blk, !collapsed, editor_key, write, on_edited, t);
            let head = block_text_field(
                editor,
                blk,
                Reading::Text,
                false,
                Align::Start,
                Some("Toggle heading"),
                editor_key,
                access,
                on_edited,
                t,
            );
            let kids = (!blk.kids.is_empty()).then(|| {
                attndoc_stack_tight(
                    blk.kids
                        .iter()
                        .map(|k| render_block(editor, k, editor_key, lookup, access, on_edited, t))
                        .collect(),
                )
            });
            attndoc_toggle(!collapsed, chevron, head, kids)
        }
        "code" => {
            let lang = blk
                .attrs
                .get("lang")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("code");
            let ek_copy = editor_key.to_owned();
            let bid_copy = blk.id.clone();
            let copy_btn: El = Button::new("Copy")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(text) = read(state, &ek_copy)
                        .and_then(|ed| ed.doc.block(&bid_copy))
                        .map(Block::plain_text)
                    {
                        tx.copy(text);
                    }
                })
                .build(t)
                .key(format!("{editor_key}.block.{}.copy", blk.id))
                .label("Copy code")
                .into();
            let header = attndoc_row_tight(vec![
                words(lang.to_owned(), Type::Mono, t.text_tertiary),
                el().grow(1.0),
                copy_btn,
            ]);
            let body = block_text_field(
                editor,
                blk,
                Reading::Code,
                false,
                Align::Start,
                Some("Write code…"),
                editor_key,
                access,
                on_edited,
                t,
            );
            attndoc_code_frame(header, body, t)
        }
        "mermaid" => {
            let editing = editor.editing_mermaid.contains(&blk.id);
            let ek = editor_key.to_owned();
            let bid = blk.id.clone();
            let toggle_btn: El = Button::new(if editing { "Preview" } else { "Edit source" })
                .size(Size::Compact)
                .look(Look::Quiet)
                .disabled(editor.read_only)
                .on_press(move |state: &mut State, _: &mut Tx| {
                    if let Some(ed) = write(state, &ek) {
                        if !ed.editing_mermaid.remove(&bid) {
                            ed.editing_mermaid.insert(bid.clone());
                        }
                        state.notebook.revision += 1;
                    }
                })
                .build(t)
                .key(format!("{editor_key}.block.{}.mermaid-toggle", blk.id))
                .label("Toggle Mermaid diagram source")
                .into();
            let header = attndoc_row_tight(vec![
                words("mermaid".to_owned(), Type::Mono, t.text_tertiary),
                el().grow(1.0),
                toggle_btn,
            ]);
            let body = if editing {
                block_text_field(
                    editor,
                    blk,
                    Reading::Code,
                    false,
                    Align::Start,
                    Some("flowchart LR"),
                    editor_key,
                    access,
                    on_edited,
                    t,
                )
            } else {
                let src = blk.plain_text();
                let memo_key = format!("{editor_key}.block.{}.mermaid.render", blk.id);
                let bars = format!("{editor_key}.block.{}.mermaid.", blk.id);
                let width = if editor.is_wide() {
                    ATTNDOC_WIDE_MEASURE
                } else {
                    WRITTEN_MEASURE
                };
                memo(memo_key, (src.clone(), width.to_bits(), *t), || {
                    let fenced = format!("```mermaid\n{src}\n```");
                    let style = attn_ui::system::laid_out(
                        attn_ui::system::document_style(t),
                        Some(width),
                        Some(width),
                    );
                    let read = rune_kit::Markdown::new(&fenced)
                        .dialect(attn_ui::markdown::DIALECT)
                        .input_transform(attn_ui::markdown::as_written(&fenced))
                        .code_frame({
                            let t = *t;
                            move |card, frame| crate::markdown::undrawn(card, frame, &t)
                        });
                    let read = crate::markdown::diagrams(read, bars.clone(), &style, t);
                    attn_ui::system::dress(read.style(style), t).build(attn_ui::kit(t))
                })
            };
            let commented = (lookup.commented)
                .and_then(|commented| Some((commented, commented.written.get(&blk.id)?)));
            let body = match commented {
                Some((commented, at)) => {
                    let takes = match editing {
                        true => Takes::Nothing,
                        false => Takes::PressAndButton,
                    };
                    commented.comments.on(body, at, takes, t)
                }
                None => body,
            };
            attndoc_code_frame(header, body, t)
        }
        "image" => {
            let src = blk
                .attrs
                .get("src")
                .and_then(Value::as_str)
                .unwrap_or("(no image source)");
            let cur_w = blk.attrs.get("width").and_then(Value::as_f64);
            let ek_s = editor_key.to_owned();
            let bid_s = blk.id.clone();
            let smaller: El = Button::new("−")
                .size(Size::Compact)
                .look(Look::Quiet)
                .disabled(editor.read_only)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(ed) = write(state, &ek_s) {
                        let next = cur_w.unwrap_or(480.0) - 80.0;
                        ed.resize_image(&bid_s, next);
                        on_edited(state, &ek_s, tx);
                    }
                })
                .build(t)
                .key(format!("{editor_key}.block.{}.img-smaller", blk.id))
                .label("Shrink image")
                .into();
            let ek_l = editor_key.to_owned();
            let bid_l = blk.id.clone();
            let larger: El = Button::new("+")
                .size(Size::Compact)
                .look(Look::Quiet)
                .disabled(editor.read_only)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(ed) = write(state, &ek_l) {
                        let next = cur_w.unwrap_or(480.0) + 80.0;
                        ed.resize_image(&bid_l, next);
                        on_edited(state, &ek_l, tx);
                    }
                })
                .build(t)
                .key(format!("{editor_key}.block.{}.img-larger", blk.id))
                .label("Widen image")
                .into();
            let label = format!("Image: {src}");
            let header = attndoc_row_tight(vec![
                words(label, Type::Small, t.text_secondary),
                el().grow(1.0),
                smaller,
                larger,
            ]);
            let caption = blk
                .attrs
                .get("caption")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(|c| words(c.to_owned(), Type::Small, t.text_tertiary));
            attndoc_image_frame(cur_w.map(|w| w as f32), header, caption, t)
        }
        "raw_md" => {
            let header = words(
                "raw markdown (preserved verbatim)".to_owned(),
                Type::Mono,
                t.text_tertiary,
            );
            let body = block_text_field(
                editor,
                blk,
                Reading::Code,
                false,
                Align::Start,
                Some("Raw markdown"),
                editor_key,
                access,
                on_edited,
                t,
            );
            attndoc_code_frame(header, body, t)
        }
        "table" => render_table(editor, blk, editor_key, lookup, access, on_edited, t),
        "columns" => render_columns(editor, blk, editor_key, lookup, access, on_edited, t),
        other => attndoc_unknown_block(other, &blk.id, t),
    }
}

fn render_table(
    editor: &AttnDocEditor,
    tbl: &Block,
    editor_key: &str,
    lookup: &ChipLookup<'_>,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let write = access.1;
    let cols = editor.table_cols(&tbl.id);
    let header_row = AttnDocEditor::table_has_header_row(tbl);
    let table_id = tbl.id.clone();
    let table_w = if editor.is_wide() {
        ATTNDOC_WIDE_MEASURE
    } else {
        WRITTEN_MEASURE
    };

    let table_btn = |part: &'static str,
                     text_lbl: &'static str,
                     aria: &'static str,
                     disabled: bool,
                     act: fn(&mut AttnDocEditor, &str) -> Option<String>|
     -> El {
        let ek = editor_key.to_owned();
        let tid = table_id.clone();
        Button::new(text_lbl)
            .size(Size::Compact)
            .look(Look::Quiet)
            .disabled(disabled || editor.read_only)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                let focus = write(state, &ek).and_then(|ed| act(ed, &tid));
                if let Some(id) = focus {
                    tx.focus_when_shown_and_reveal(input_key(&ek, &id), false);
                }
                on_edited(state, &ek, tx);
            })
            .build(t)
            .key(format!("{editor_key}.table.{}.{part}", tbl.id))
            .label(aria)
            .into()
    };

    let bar = if editor.read_only {
        row()
    } else {
        attndoc_row_wrap(vec![
            table_btn(
                "header",
                if header_row {
                    "Header: on"
                } else {
                    "Header: off"
                },
                "Toggle table header row",
                false,
                |ed, tid| {
                    ed.table_toggle_header(tid);
                    None
                },
            ),
            table_btn(
                "align",
                "Align",
                "Cycle column alignment",
                false,
                |ed, tid| {
                    ed.table_cycle_align(tid);
                    None
                },
            ),
            table_btn("add-row", "+ Row", "Add row", false, |ed, tid| {
                ed.table_add_row(tid)
            }),
            table_btn("add-col", "+ Col", "Add column", false, |ed, tid| {
                ed.table_add_col(tid)
            }),
            table_btn(
                "del-row",
                "− Row",
                "Delete row",
                tbl.kids.len() <= 1,
                |ed, tid| {
                    ed.table_delete_row(tid);
                    None
                },
            ),
            table_btn(
                "del-col",
                "− Col",
                "Delete column",
                cols.len() <= 1,
                |ed, tid| {
                    ed.table_delete_col(tid);
                    None
                },
            ),
            table_btn(
                "move-row-up",
                "↑",
                "Move row up",
                tbl.kids.len() <= 1,
                |ed, tid| {
                    ed.table_move_row(tid, -1);
                    None
                },
            ),
            table_btn(
                "move-row-down",
                "↓",
                "Move row down",
                tbl.kids.len() <= 1,
                |ed, tid| {
                    ed.table_move_row(tid, 1);
                    None
                },
            ),
            table_btn(
                "move-col-left",
                "←",
                "Move column left",
                cols.len() <= 1,
                |ed, tid| {
                    ed.table_move_col(tid, -1);
                    None
                },
            ),
            table_btn(
                "move-col-right",
                "→",
                "Move column right",
                cols.len() <= 1,
                |ed, tid| {
                    ed.table_move_col(tid, 1);
                    None
                },
            ),
            table_btn(
                "autofit",
                "Auto-fit",
                "Auto-fit columns",
                false,
                |ed, tid| {
                    ed.table_autofit_cols(tid);
                    None
                },
            ),
        ])
    };

    let mut rows = Vec::with_capacity(tbl.kids.len());
    for (r_idx, tr) in tbl.kids.iter().enumerate() {
        let is_header = header_row && r_idx == 0;
        let mut cells = Vec::with_capacity(tr.kids.len());
        for (c_idx, td) in tr.kids.iter().enumerate() {
            let spec = cols.get(c_idx);
            let weight = spec.map_or(1.0, |c| c.w as f32);
            let align = match spec.map(|c| c.align.as_str()) {
                Some("center") => Align::Center,
                Some("right") => Align::End,
                _ => Align::Start,
            };
            let active = editor.has_keyboard(&td.id);
            let mut cell_body = col().w_full().child(block_text_field(
                editor,
                td,
                Reading::Minor,
                false,
                align,
                None,
                editor_key,
                access,
                on_edited,
                t,
            ));
            if let Some(strip) = render_chip_strip(td, editor_key, lookup, t) {
                cell_body = cell_body.child(strip);
            }

            let resize_handle =
                (!editor.read_only && r_idx == 0 && c_idx + 1 < cols.len()).then(|| {
                    let ek = editor_key.to_owned();
                    let tid = table_id.clone();
                    attndoc_table_col_resize_handle(
                        format!("{editor_key}.table.{}.col-resize.{c_idx}", tbl.id),
                        format!("Resize column {}", c_idx + 1),
                        t,
                    )
                    .on_drag(
                        move |state: &mut State, d: &mut rune::Drag, tx: &mut Tx| match d.phase {
                            Phase::Down => {
                                if let Some(ed) = write(state, &ek) {
                                    let start_cols = ed.table_cols(&tid);
                                    ed.table_drag = Some(TableDrag {
                                        table_id: tid.clone(),
                                        col_idx: c_idx,
                                        preview_cols: start_cols.clone(),
                                        start_cols,
                                        table_width: table_w,
                                    });
                                }
                            }
                            Phase::Move => {
                                if let Some(ed) = write(state, &ek)
                                    && let Some(drag) = ed.table_drag.as_mut()
                                {
                                    drag.preview_cols = AttnDocEditor::compute_resized_table_cols(
                                        &drag.start_cols,
                                        drag.col_idx,
                                        d.dx,
                                        drag.table_width,
                                    );
                                    state.notebook.revision += 1;
                                }
                            }
                            Phase::Up => {
                                let mut changed = false;
                                if let Some(ed) = write(state, &ek) {
                                    let drag = ed.table_drag.take();
                                    if !d.cancelled() {
                                        if d.clicks == 2 {
                                            ed.table_autofit_cols(&tid);
                                            changed = true;
                                        } else if let Some(ref drag) = drag
                                            && d.dx.abs() > 0.5
                                        {
                                            let final_cols =
                                                AttnDocEditor::compute_resized_table_cols(
                                                    &drag.start_cols,
                                                    drag.col_idx,
                                                    d.dx,
                                                    drag.table_width,
                                                );
                                            ed.table_set_cols(&drag.table_id, &final_cols);
                                            changed = true;
                                        } else if drag.is_some() {
                                            state.notebook.revision += 1;
                                        }
                                    } else if drag.is_some() {
                                        state.notebook.revision += 1;
                                    }
                                }
                                if changed {
                                    on_edited(state, &ek, tx);
                                }
                            }
                        },
                    )
                });

            cells.push(attndoc_table_cell(
                cell_body,
                weight,
                is_header,
                active,
                c_idx == 0,
                resize_handle,
                t,
            ));
        }
        rows.push(table_grid_row(row().children(cells), is_header, t));
    }

    attndoc_table_frame(bar, rows, t)
}

fn render_columns(
    editor: &AttnDocEditor,
    cols_blk: &Block,
    editor_key: &str,
    lookup: &ChipLookup<'_>,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let write = access.1;
    let widths = editor.columns_widths(&cols_blk.id);
    let cols_id = cols_blk.id.clone();
    let total_w = if editor.is_wide() {
        ATTNDOC_WIDE_MEASURE
    } else {
        WRITTEN_MEASURE
    };

    let mut panes_and_splitters = Vec::new();
    for (idx, col_blk) in cols_blk.kids.iter().enumerate() {
        let w = widths.get(idx).copied().unwrap_or(1.0) as f32;
        let mut kids: Vec<El> = col_blk
            .kids
            .iter()
            .map(|k| render_block(editor, k, editor_key, lookup, access, on_edited, t))
            .collect();
        if !editor.read_only && cols_blk.kids.len() > 2 {
            let ek = editor_key.to_owned();
            let cid = cols_id.clone();
            let rem_btn: El = Button::new("Remove col")
                .size(Size::Compact)
                .look(Look::Quiet)
                .on_press(move |state: &mut State, tx: &mut Tx| {
                    if let Some(ed) = write(state, &ek)
                        && ed.columns_remove_col(&cid, idx)
                    {
                        on_edited(state, &ek, tx);
                    }
                })
                .build(t)
                .key(format!(
                    "{editor_key}.columns.{}.del-col.{idx}",
                    cols_blk.id
                ))
                .label(format!("Remove column {}", idx + 1))
                .into();
            kids.push(rem_btn);
        }
        panes_and_splitters.push(attndoc_column_pane(kids, w, t));

        if !editor.read_only && idx + 1 < cols_blk.kids.len() {
            let ek = editor_key.to_owned();
            let cid = cols_id.clone();
            let splitter = attndoc_column_splitter(
                format!("{editor_key}.columns.{}.split.{idx}", cols_blk.id),
                format!("Resize columns {} and {}", idx + 1, idx + 2),
                t,
            )
            .on_drag(
                move |state: &mut State, d: &mut rune::Drag, tx: &mut Tx| match d.phase {
                    Phase::Down => {
                        if let Some(ed) = write(state, &ek) {
                            let start_widths = ed.columns_widths(&cid);
                            ed.col_drag = Some(ColDrag {
                                columns_id: cid.clone(),
                                left_idx: idx,
                                preview_widths: start_widths.clone(),
                                start_widths,
                                total_width: total_w,
                            });
                        }
                    }
                    Phase::Move => {
                        if let Some(ed) = write(state, &ek)
                            && let Some(drag) = ed.col_drag.as_mut()
                        {
                            drag.preview_widths = AttnDocEditor::compute_resized_column_widths(
                                &drag.start_widths,
                                drag.left_idx,
                                d.dx,
                                drag.total_width,
                            );
                            state.notebook.revision += 1;
                        }
                    }
                    Phase::Up => {
                        let mut changed = false;
                        if let Some(ed) = write(state, &ek) {
                            let drag = ed.col_drag.take();
                            if !d.cancelled()
                                && let Some(ref drag) = drag
                                && d.dx.abs() > 0.5
                            {
                                let final_widths = AttnDocEditor::compute_resized_column_widths(
                                    &drag.start_widths,
                                    drag.left_idx,
                                    d.dx,
                                    drag.total_width,
                                );
                                ed.columns_set_widths(&drag.columns_id, &final_widths);
                                changed = true;
                            } else if drag.is_some() {
                                state.notebook.revision += 1;
                            }
                        }
                        if changed {
                            on_edited(state, &ek, tx);
                        }
                    }
                },
            );
            panes_and_splitters.push(splitter);
        }
    }

    let mut stack = vec![attndoc_columns_row(panes_and_splitters)];
    if !editor.read_only && cols_blk.kids.len() < 4 {
        let ek = editor_key.to_owned();
        let cid = cols_id;
        let add_btn: El = Button::new("+ Column")
            .size(Size::Compact)
            .look(Look::Quiet)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                let focus = write(state, &ek).and_then(|ed| ed.columns_add_col(&cid));
                if let Some(id) = focus {
                    tx.focus_when_shown_and_reveal(input_key(&ek, &id), false);
                    on_edited(state, &ek, tx);
                }
            })
            .build(t)
            .key(format!("{editor_key}.columns.{}.add-col", cols_blk.id))
            .label("Add column")
            .into();
        stack.push(add_btn);
    }
    attndoc_stack_tight(stack)
}

fn toggle_chevron_button(
    blk: &Block,
    expanded: bool,
    editor_key: &str,
    write: Access,
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let ek = editor_key.to_owned();
    let bid = blk.id.clone();
    attndoc_toggle_chevron(
        format!("{editor_key}.block.{}.toggle", blk.id),
        expanded,
        if expanded {
            "Collapse section".to_owned()
        } else {
            "Expand section".to_owned()
        },
        t,
    )
    .on_press(move |state: &mut State, tx: &mut Tx| {
        if let Some(ed) = write(state, &ek)
            && ed.toggle_collapsed(&bid)
        {
            on_edited(state, &ek, tx);
        }
    })
}

fn in_view(viewport: &str, anchor: &str) -> bool {
    let Some([_, top, _, height]) = rune::memo::window_layout(viewport) else {
        return true;
    };
    rune::memo::window_layout_with(anchor, move |[_, y, _, h]| y + h > top && y < top + height)
        .unwrap_or(true)
}

pub(crate) fn menus(
    editor: &AttnDocEditor,
    (editor_key, viewport): (&str, &str),
    write: Access,
    on_edited: OnEdited,
    t: &Tokens,
    layers: &mut Vec<El>,
) {
    if editor.read_only {
        return;
    }
    if let Some(block_id) = editor.focused_block()
        && editor.selected_range(block_id).is_some()
        && in_view(viewport, &input_key(editor_key, block_id))
    {
        layers.push(
            floating_format_bar(editor_key, block_id, write, on_edited, t)
                .anchored(
                    input_key(editor_key, block_id),
                    Side::Top,
                    Align::Start,
                    MENU_GAP,
                )
                .anchored_in(viewport),
        );
    }
    if let Some(menu) = &editor.slash_menu
        && in_view(viewport, &input_key(editor_key, &menu.block_id))
    {
        layers.push(slash_menu(editor, editor_key, write, on_edited, t));
    }
    if let Some(block_id) = editor.block_menu.as_deref()
        && editor.doc.block(block_id).is_some()
    {
        block_menu(block_id, editor_key, write, on_edited, t, layers);
    }
}

fn slash_row_key(editor_key: &str, kind: &str) -> String {
    format!("{editor_key}.slash-menu.{kind}")
}

fn slash_menu(
    editor: &AttnDocEditor,
    editor_key: &str,
    write: Access,
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let menu = editor.slash_menu.as_ref().expect("the caller checked it");
    let close = {
        let (ek, bid) = (editor_key.to_owned(), menu.block_id.clone());
        move |state: &mut State, _: &mut Tx| {
            if write(state, &ek).is_some_and(|ed| ed.close_slash_menu(&bid)) {
                state.notebook.revision += 1;
            }
        }
    };
    let mut rows = Vec::new();
    let mut group = "";
    for (idx, item) in editor.slash_items().into_iter().enumerate() {
        if item.group != group {
            rows.push(attndoc_insert_menu_heading(item.group, group.is_empty(), t));
            group = item.group;
        }
        let selected = idx == menu.selected;
        let (ek, bid, kind) = (editor_key.to_owned(), menu.block_id.clone(), item.id);
        let ek_hover = editor_key.to_owned();
        rows.push(
            attndoc_insert_menu_row(
                slash_row_key(editor_key, kind),
                item.label,
                Some(item.icon),
                item.shorthand,
                selected,
                t,
            )
            .role("option")
            .on_pointer_move(move |state: &mut State, _| {
                if let Some(menu) = write(state, &ek_hover).and_then(|ed| ed.slash_menu.as_mut())
                    && menu.selected != idx
                {
                    menu.selected = idx;
                    state.notebook.revision += 1;
                }
            })
            .on_press(move |state: &mut State, tx: &mut Tx| {
                let focus = write(state, &ek).and_then(|ed| ed.execute_slash(&bid, kind));
                if let Some(id) = focus {
                    tx.focus_when_shown_and_reveal(input_key(&ek, &id), false);
                }
                on_edited(state, &ek, tx);
            })
            .focusable(false)
            .focus_selected(selected),
        );
    }
    if rows.is_empty() {
        rows.push(attndoc_insert_menu_heading("No matching blocks", true, t));
    }
    let foot = attndoc_insert_menu_row(
        format!("{editor_key}.slash-menu.close"),
        "Close menu",
        None,
        "esc",
        false,
        t,
    )
    .on_press(close.clone())
    .focusable(false);
    let menu_box = attndoc_insert_menu(
        format!("{editor_key}.slash-menu"),
        "Insert block".to_owned(),
        rows,
        foot,
        t,
    )
    .on_background_press(|_: &mut State| {});
    hears_press_outside(menu_box, close).anchored_fit(
        input_key(editor_key, &menu.block_id),
        Side::Bottom,
        Align::Start,
        MENU_GAP,
    )
}

const MENU_GAP: f32 = 4.0;

type BlockAct = fn(&mut AttnDocEditor, &str) -> Option<String>;

fn block_menu(
    block_id: &str,
    editor_key: &str,
    write: Access,
    on_edited: OnEdited,
    t: &Tokens,
    layers: &mut Vec<El>,
) {
    let item = |part: &str, title: &str, icon: &'static Icon, act: BlockAct| {
        let (ek, id) = (editor_key.to_owned(), block_id.to_owned());
        MenuItem::new(title)
            .key(format!("{editor_key}.block-menu.{part}"))
            .lead(menu_mark(icon, t))
            .on_select_tx(move |state: &mut State, tx: &mut Tx| {
                let focus = write(state, &ek).and_then(|ed| act(ed, &id));
                if let Some(next_id) = focus {
                    tx.focus_when_shown_and_reveal(input_key(&ek, &next_id), false);
                }
                state.notebook.revision += 1;
                on_edited(state, &ek, tx);
            })
    };
    let closed = editor_key.to_owned();
    let turn: [(&str, &str, &'static Icon, BlockAct); 8] = [
        ("turn.p", "Text", &icon::TEXT, |ed, id| {
            ed.turn_into(id, "p")
        }),
        ("turn.h1", "Heading 1", &icon::HEADING_1, |ed, id| {
            ed.turn_into(id, "h1")
        }),
        ("turn.h2", "Heading 2", &icon::HEADING_2, |ed, id| {
            ed.turn_into(id, "h2")
        }),
        ("turn.h3", "Heading 3", &icon::HEADING_3, |ed, id| {
            ed.turn_into(id, "h3")
        }),
        ("turn.todo", "Checklist", &icon::CHECKLIST, |ed, id| {
            ed.turn_into(id, "todo")
        }),
        ("turn.toggle", "Toggle", &icon::TOGGLE, |ed, id| {
            ed.turn_into(id, "toggle")
        }),
        ("turn.quote", "Quote", &icon::QUOTE, |ed, id| {
            ed.turn_into(id, "quote")
        }),
        ("turn.callout", "Callout", &icon::ALERT_NOTE, |ed, id| {
            ed.turn_into(id, "callout")
        }),
    ];
    let menu = attn_ui::system::Menu::of_row(format!("{editor_key}.block-menu"), t)
        .label("Block menu")
        .min_width(BLOCK_MENU_W)
        .anchor(handle_key(editor_key, block_id))
        .open(true)
        .on_close_tx(move |state: &mut State, _: &mut Tx| {
            if let Some(ed) = write(state, &closed) {
                ed.block_menu = None;
                state.notebook.revision += 1;
            }
        })
        .group_label("Turn into");
    turn.into_iter()
        .fold(menu, |menu, (part, title, icon, act)| {
            menu.item(item(part, title, icon, act).a11y_label(format!("Turn into {title}")))
        })
        .separator()
        .item(item("add", "Add block below", &icon::PLUS, |ed, id| {
            ed.add_block_below(id)
        }))
        .item(item("move.up", "Move up", &icon::ARROW_UP, |ed, id| {
            ed.move_block_relative(id, -1);
            Some(id.to_owned())
        }))
        .item(item(
            "move.down",
            "Move down",
            &icon::ARROW_DOWN,
            |ed, id| {
                ed.move_block_relative(id, 1);
                Some(id.to_owned())
            },
        ))
        .item(item(
            "split.cols",
            "Split into 2 columns",
            &icon::COLUMNS,
            |ed, id| ed.split_block_into_columns(id),
        ))
        .item(item("duplicate", "Duplicate", &icon::COPY, |ed, id| {
            ed.duplicate_block(id)
        }))
        .separator()
        .item(
            item("delete", "Delete", &icon::TRASH, |ed, id| {
                ed.delete_block(id)
            })
            .danger(true),
        )
        .build(layers);
}

const BLOCK_MENU_W: f32 = 220.0;

fn block_text_field(
    editor: &AttnDocEditor,
    blk: &Block,
    role: Reading,
    italic: bool,
    align: Align,
    placeholder: Option<&str>,
    editor_key: &str,
    access: (Read, Access),
    on_edited: OnEdited,
    t: &Tokens,
) -> El {
    let (read, write) = access;
    if editor.read_only {
        return words(
            blk.plain_text(),
            match role {
                Reading::Title => Type::PageTitle,
                Reading::Heading => Type::Heading,
                Reading::Subheading => Type::Name,
                Reading::Code => Type::Mono,
                _ => Type::Body,
            },
            t.text_primary,
        )
        .key(input_key(editor_key, &blk.id))
        .wrap();
    }
    let fallback;
    let edit_ref = match editor.edit_for(&blk.id) {
        Some(edit) => edit,
        None => {
            fallback = TextEdit::new(blk.plain_text());
            &fallback
        }
    };

    let ek_edit = editor_key.to_owned();
    let ek_focus = editor_key.to_owned();
    let ek_change = editor_key.to_owned();
    let ek_key = editor_key.to_owned();
    let ek_sel = editor_key.to_owned();
    let bid_edit = blk.id.clone();
    let bid_focus = blk.id.clone();
    let bid_change = blk.id.clone();
    let bid_key = blk.id.clone();
    let bid_sel = blk.id.clone();
    let block_type = blk.t.clone();

    attndoc_block_input(edit_ref, role, italic, align, placeholder, t)
        .key(input_key(editor_key, &blk.id))
        .label(format!("{} block {}", blk.t, blk.id))
        .on_edit(move |state: &mut State| {
            if read(state, &ek_edit).is_some() {
                let ed = write(state, &ek_edit).expect("checked above");
                ed.focus_block(&bid_edit, false);
                return ed.edit_mut(&bid_edit);
            }
            state.notebook.closed_input = TextEdit::default();
            &mut state.notebook.closed_input
        })
        .on_focus_change(move |state: &mut State, focused, _: &mut Tx| {
            if !focused && let Some(ed) = write(state, &ek_focus) {
                ed.close_slash_menu(&bid_focus);
            }
            state.notebook.revision += 1;
        })
        .on_input_change(move |state: &mut State, tx: &mut Tx| {
            let refocus =
                write(state, &ek_change).and_then(|ed| ed.sync_block_from_input(&bid_change));
            if let Some(next_id) = refocus {
                tx.focus_when_shown_and_reveal(input_key(&ek_change, &next_id), false);
            }
            on_edited(state, &ek_change, tx);
        })
        .on_input_key(move |state: &mut State, ev: &KeyEvent, tx: &mut Tx| {
            handle_block_key(
                state,
                &ek_key,
                &bid_key,
                &block_type,
                access,
                on_edited,
                ev,
                tx,
            )
        })
        .on_input_selection(move |state: &mut State, _| {
            let Some((active_changed, has_sel, bar_changed)) = read(state, &ek_sel).map(|ed| {
                let active_changed = ed.active_block.as_deref() != Some(bid_sel.as_str());
                let has_sel = ed.selected_range(&bid_sel).is_some();
                let bar_changed = ed.format_bar_visible != has_sel;
                (active_changed, has_sel, bar_changed)
            }) else {
                return;
            };
            if active_changed || bar_changed {
                if let Some(ed) = write(state, &ek_sel) {
                    ed.focus_block(&bid_sel, false);
                    ed.format_bar_visible = has_sel;
                }
                state.notebook.revision += 1;
            }
        })
}

fn slash_move(state: &mut State, editor_key: &str, delta: isize, write: Access, tx: &mut Tx) {
    let Some(ed) = write(state, editor_key) else {
        return;
    };
    ed.slash_move(delta);
    let selected = ed.slash_menu.as_ref().map_or(0, |menu| menu.selected);
    if let Some(item) = ed.slash_items().get(selected) {
        tx.scroll_into_view(slash_row_key(editor_key, item.id));
    }
}

fn handle_block_key(
    state: &mut State,
    editor_key: &str,
    block_id: &str,
    block_type: &str,
    (read, write): (Read, Access),
    on_edited: OnEdited,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> bool {
    let m = ev.mods;
    let plain = !(m.cmd || m.ctrl || m.alt || m.shift);
    let shift_only = m.shift && !(m.cmd || m.ctrl || m.alt);

    let is_redo = matches!(&ev.key, Key::Command('z') if m.shift)
        || (attn_ui::platform() != KeyPlatform::Mac && matches!(&ev.key, Key::Command('y')));
    let is_undo = matches!(&ev.key, Key::Command('z') if !m.shift && !m.alt);

    if is_redo {
        if read(state, editor_key).is_some_and(AttnDocEditor::can_redo) {
            let focus = write(state, editor_key).and_then(AttnDocEditor::redo);
            if let Some(id) = focus {
                tx.focus_when_shown_and_reveal(input_key(editor_key, &id), false);
            }
            on_edited(state, editor_key, tx);
        }
        return true;
    }
    if is_undo {
        if read(state, editor_key).is_some_and(AttnDocEditor::can_undo) {
            let focus = write(state, editor_key).and_then(AttnDocEditor::undo);
            if let Some(id) = focus {
                tx.focus_when_shown_and_reveal(input_key(editor_key, &id), false);
            }
            on_edited(state, editor_key, tx);
        }
        return true;
    }

    if let Key::Command(ch) = ev.key {
        let tag = match ch {
            'b' if !m.shift => Some("b"),
            'i' if !m.shift => Some("i"),
            'e' if !m.shift => Some("code"),
            'x' if m.shift => Some("s"),
            _ => None,
        };
        if let Some(tag) = tag {
            if let Some(ed) = write(state, editor_key)
                && ed.toggle_format(block_id, tag)
            {
                on_edited(state, editor_key, tx);
            }
            return true;
        }
    }

    let slash_open = read(state, editor_key)
        .and_then(|ed| ed.slash_menu.as_ref())
        .is_some_and(|sm| sm.block_id == block_id);

    if slash_open {
        match ev.key {
            Key::Up if plain => {
                slash_move(state, editor_key, -1, write, tx);
                state.notebook.revision += 1;
                return true;
            }
            Key::Down if plain => {
                slash_move(state, editor_key, 1, write, tx);
                state.notebook.revision += 1;
                return true;
            }
            Key::Enter if plain => {
                let focus = write(state, editor_key).and_then(|ed| {
                    let items = ed.slash_items();
                    let idx = ed.slash_menu.as_ref()?.selected;
                    let item = items.get(idx).copied()?;
                    ed.execute_slash(block_id, item.id)
                });
                if let Some(id) = focus {
                    tx.focus_when_shown_and_reveal(input_key(editor_key, &id), false);
                }
                on_edited(state, editor_key, tx);
                return true;
            }
            Key::Escape if plain => {
                if let Some(ed) = write(state, editor_key) {
                    ed.slash_menu = None;
                }
                state.notebook.revision += 1;
                return true;
            }
            _ => {}
        }
    }

    if block_type == "td" {
        match ev.key {
            Key::Tab if plain || shift_only => {
                let delta = if shift_only { -1 } else { 1 };
                let next =
                    read(state, editor_key).and_then(|ed| ed.table_neighbor_cell(block_id, delta));
                if let Some(next_id) = next {
                    if let Some(ed) = write(state, editor_key) {
                        ed.focus_block(&next_id, true);
                    }
                    tx.focus_when_shown_and_reveal(input_key(editor_key, &next_id), false);
                    state.notebook.revision += 1;
                    return true;
                }
                return false;
            }
            Key::Enter if plain || shift_only => {
                if let Some(ed) = write(state, editor_key) {
                    let edit = ed.edit_mut(block_id);
                    let (lo, hi) = if edit.anchor <= edit.focus {
                        (edit.anchor, edit.focus)
                    } else {
                        (edit.focus, edit.anchor)
                    };
                    let hi = snap_char_boundary(&edit.text, hi);
                    let lo = snap_char_boundary(&edit.text, lo).min(hi);
                    edit.text.replace_range(lo..hi, "\n");
                    let next_pos = lo + 1;
                    edit.anchor = next_pos;
                    edit.focus = next_pos;
                    ed.sync_block_from_input(block_id);
                    on_edited(state, editor_key, tx);
                    return true;
                }
            }
            _ => {}
        }
    }

    match ev.key {
        Key::Enter if plain && !matches!(block_type, "code" | "mermaid" | "raw_md" | "td") => {
            let focus = write(state, editor_key).and_then(|ed| ed.split_block(block_id));
            if let Some(id) = focus {
                tx.focus_when_shown_and_reveal(input_key(editor_key, &id), false);
                on_edited(state, editor_key, tx);
                return true;
            }
        }
        Key::Backspace if plain => {
            let at_start = read(state, editor_key)
                .and_then(|ed| ed.edit_for(block_id))
                .is_some_and(|e| e.anchor == 0 && e.focus == 0);
            if at_start {
                let focus = write(state, editor_key).and_then(|ed| ed.backspace_at_start(block_id));
                if let Some(id) = focus {
                    tx.focus_when_shown_and_reveal(input_key(editor_key, &id), false);
                    on_edited(state, editor_key, tx);
                    return true;
                }
            }
        }
        _ => {}
    }
    false
}
