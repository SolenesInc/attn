pub(crate) mod chips;
pub(crate) mod view;

use std::collections::{BTreeMap, BTreeSet};

use attn_markdown::json::{Map, Value, json};
use rune::TextEdit;

use crate::attndoc::ot::{self, BlockOp, JoinOp};
use crate::attndoc::{Block, Doc, Mark, Run, SCHEMA_VERSION, canonical_text};

/// Tripwire cap on per-doc undo entries (200 coalesced editing operations).
const UNDO_LIMIT: usize = 200;
const MIN_WEIGHT: f64 = 5.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SlashMenu {
    pub(crate) block_id: String,
    pub(crate) query: String,
    pub(crate) selected: usize,
    pub(crate) opened_by: SlashOpener,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SlashOpener {
    Typed,
    AddButton,
}

#[derive(Clone, Copy)]
pub(crate) struct SlashItem {
    pub(crate) id: &'static str,
    pub(crate) label: &'static str,
    pub(crate) icon: &'static rune::Icon,
    pub(crate) group: &'static str,
    pub(crate) shorthand: &'static str,
    pub(crate) keywords: &'static str,
}

pub(crate) const SLASH_ITEMS: &[SlashItem] = &[
    SlashItem {
        id: "p",
        label: "Text",
        icon: &attn_ui::icon::TEXT,
        group: "Basic blocks",
        shorthand: "",
        keywords: "paragraph plain",
    },
    SlashItem {
        id: "h1",
        label: "Heading 1",
        icon: &attn_ui::icon::HEADING_1,
        group: "Basic blocks",
        shorthand: "#",
        keywords: "large title",
    },
    SlashItem {
        id: "h2",
        label: "Heading 2",
        icon: &attn_ui::icon::HEADING_2,
        group: "Basic blocks",
        shorthand: "##",
        keywords: "section",
    },
    SlashItem {
        id: "h3",
        label: "Heading 3",
        icon: &attn_ui::icon::HEADING_3,
        group: "Basic blocks",
        shorthand: "###",
        keywords: "subheading",
    },
    SlashItem {
        id: "todo",
        label: "Checklist",
        icon: &attn_ui::icon::CHECKLIST,
        group: "Basic blocks",
        shorthand: "[]",
        keywords: "to-do task",
    },
    SlashItem {
        id: "ul",
        label: "Bulleted list",
        icon: &attn_ui::icon::BULLETED_LIST,
        group: "Basic blocks",
        shorthand: "-",
        keywords: "unordered",
    },
    SlashItem {
        id: "ol",
        label: "Numbered list",
        icon: &attn_ui::icon::NUMBERED_LIST,
        group: "Basic blocks",
        shorthand: "1.",
        keywords: "ordered",
    },
    SlashItem {
        id: "toggle",
        label: "Toggle",
        icon: &attn_ui::icon::TOGGLE,
        group: "Basic blocks",
        shorthand: "",
        keywords: "collapsible section",
    },
    SlashItem {
        id: "quote",
        label: "Quote",
        icon: &attn_ui::icon::QUOTE,
        group: "Basic blocks",
        shorthand: ">",
        keywords: "blockquote",
    },
    SlashItem {
        id: "callout",
        label: "Callout",
        icon: &attn_ui::icon::ALERT_NOTE,
        group: "Basic blocks",
        shorthand: "",
        keywords: "highlighted note",
    },
    SlashItem {
        id: "divider",
        label: "Divider",
        icon: &attn_ui::icon::DIVIDER,
        group: "Basic blocks",
        shorthand: "---",
        keywords: "horizontal rule",
    },
    SlashItem {
        id: "code",
        label: "Code block",
        icon: &attn_ui::icon::CODE,
        group: "Code and media",
        shorthand: "```",
        keywords: "fenced",
    },
    SlashItem {
        id: "mermaid",
        label: "Mermaid diagram",
        icon: &attn_ui::icon::DIAGRAM,
        group: "Code and media",
        shorthand: "```mermaid",
        keywords: "flowchart",
    },
    SlashItem {
        id: "image",
        label: "Image",
        icon: &attn_ui::icon::IMAGE,
        group: "Code and media",
        shorthand: "",
        keywords: "picture",
    },
    SlashItem {
        id: "table",
        label: "Table",
        icon: &attn_ui::icon::TABLE,
        group: "Layout",
        shorthand: "",
        keywords: "grid",
    },
    SlashItem {
        id: "columns",
        label: "2 columns",
        icon: &attn_ui::icon::COLUMNS,
        group: "Layout",
        shorthand: "",
        keywords: "side by side",
    },
];

#[derive(Clone, Debug)]
struct UndoEntry {
    undo_ops: Vec<BlockOp>,
    redo_ops: Vec<BlockOp>,
    before_focus: Option<String>,
    after_focus: Option<String>,
    coalesce_block: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) struct TableColSpec {
    pub(crate) id: String,
    pub(crate) w: f64,
    pub(crate) align: String,
}

#[derive(Clone, Debug)]
pub(crate) struct TableDrag {
    pub(crate) table_id: String,
    pub(crate) col_idx: usize,
    pub(crate) start_cols: Vec<TableColSpec>,
    pub(crate) preview_cols: Vec<TableColSpec>,
    pub(crate) table_width: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct ColDrag {
    pub(crate) columns_id: String,
    pub(crate) left_idx: usize,
    pub(crate) start_widths: Vec<f64>,
    pub(crate) preview_widths: Vec<f64>,
    pub(crate) total_width: f32,
}

#[derive(Clone)]
pub(crate) struct AttnDocEditor {
    pub(crate) doc: Doc,
    pub(crate) edits: BTreeMap<String, TextEdit>,
    pub(crate) active_block: Option<String>,
    pub(crate) active_table_cell: Option<(String, String)>,
    pub(crate) slash_menu: Option<SlashMenu>,
    pub(crate) block_menu: Option<String>,
    pub(crate) editing_mermaid: BTreeSet<String>,
    pub(crate) table_drag: Option<TableDrag>,
    pub(crate) col_drag: Option<ColDrag>,
    undo: Vec<UndoEntry>,
    redo: Vec<UndoEntry>,
    pub(crate) pending_ops: Vec<BlockOp>,
    pub(crate) doc_title_cache: Option<String>,
    word_count_cache: usize,
    has_chips_cache: bool,
    pub(crate) edit_rev: u64,
    pub(crate) format_bar_visible: bool,
    pub(crate) read_only: bool,
}

impl AttnDocEditor {
    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(crate) fn from_doc(mut doc: Doc) -> Self {
        if doc.v == 0 {
            doc.v = SCHEMA_VERSION;
        }
        if doc.blocks.is_empty() {
            doc.blocks.push(Block::new("b_01", "p"));
        }
        let doc_title_cache = doc.title();
        let word_count_cache = doc.word_count();
        let has_chips_cache = blocks_have_chips(&doc.blocks);
        let mut editor = Self {
            doc,
            edits: BTreeMap::new(),
            active_block: None,
            active_table_cell: None,
            slash_menu: None,
            block_menu: None,
            editing_mermaid: BTreeSet::new(),
            table_drag: None,
            col_drag: None,
            undo: Vec::new(),
            redo: Vec::new(),
            pending_ops: Vec::new(),
            doc_title_cache,
            word_count_cache,
            has_chips_cache,
            edit_rev: 0,
            format_bar_visible: false,
            read_only: false,
        };
        editor.sync_all_edits();
        editor.active_block = first_editable_block_id(&editor.doc.blocks);
        editor
    }

    pub(crate) fn is_wide(&self) -> bool {
        self.doc
            .page
            .as_ref()
            .and_then(|p| p.width.as_deref())
            .is_some_and(|w| w.eq_ignore_ascii_case("wide"))
    }

    pub(crate) fn toggle_page_width(&mut self) {
        let next = if self.is_wide() { "normal" } else { "wide" };
        self.apply_local_ops(
            vec![BlockOp::SetAttr {
                block_id: String::new(),
                key: "page.width".to_owned(),
                value: Some(json!(next)),
            }],
            true,
            None,
        );
    }

    pub(crate) fn to_canonical_json(&self) -> String {
        canonical_text(&self.doc)
    }

    pub(crate) fn document_title(&self) -> Option<&str> {
        self.doc_title_cache.as_deref()
    }

    pub(crate) fn word_count(&self) -> usize {
        self.word_count_cache
    }

    /// Each Mermaid block and its lines, in the order the document shows them.
    pub(crate) fn diagrams(&self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        diagrams_in(&self.doc.blocks, &mut found);
        found
    }

    pub(crate) fn has_chips(&self) -> bool {
        self.has_chips_cache
    }

    pub(crate) fn visual_key(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.edit_rev.hash(&mut h);
        self.read_only.hash(&mut h);
        self.format_bar_visible.hash(&mut h);
        self.undo.is_empty().hash(&mut h);
        self.redo.is_empty().hash(&mut h);
        self.active_block.hash(&mut h);
        self.focused_block().hash(&mut h);
        if let Some(id) = self.active_block.as_deref()
            && let Some(edit) = self.edits.get(id)
        {
            edit.anchor.hash(&mut h);
            edit.focus.hash(&mut h);
            edit.text.len().hash(&mut h);
        }
        self.active_table_cell.hash(&mut h);
        self.block_menu.hash(&mut h);
        for id in &self.editing_mermaid {
            id.hash(&mut h);
        }
        if let Some(sm) = &self.slash_menu {
            sm.block_id.hash(&mut h);
            sm.query.hash(&mut h);
            sm.selected.hash(&mut h);
            sm.opened_by.hash(&mut h);
        }
        if let Some(td) = &self.table_drag {
            td.table_id.hash(&mut h);
            td.col_idx.hash(&mut h);
            for c in &td.preview_cols {
                c.id.hash(&mut h);
                c.w.to_bits().hash(&mut h);
            }
        }
        if let Some(cd) = &self.col_drag {
            cd.columns_id.hash(&mut h);
            cd.left_idx.hash(&mut h);
            for w in &cd.preview_widths {
                w.to_bits().hash(&mut h);
            }
        }
        h.finish()
    }

    pub(crate) fn follow_doc(&mut self, mut doc: Doc) {
        if doc.v == 0 {
            doc.v = SCHEMA_VERSION;
        }
        if doc.blocks.is_empty() {
            doc.blocks.push(Block::new("b_01", "p"));
        }
        self.doc = doc;
        self.pending_ops.clear();
        self.undo.clear();
        self.redo.clear();
        self.edit_rev += 1;
        self.refresh_caches();
        self.sync_all_edits();
        if let Some(id) = self.active_block.as_deref()
            && self.doc.block(id).is_none()
        {
            self.active_block = first_editable_block_id(&self.doc.blocks);
        }
    }

    pub(crate) fn drain_ops(&mut self) -> Vec<BlockOp> {
        std::mem::take(&mut self.pending_ops)
    }

    pub(crate) fn apply_remote_ops(&mut self, ops: &[BlockOp]) -> Result<(), String> {
        let (next, committed) = ot::apply_ops(&self.doc, ops)?;
        self.doc = next;
        for entry in &mut self.undo {
            entry.undo_ops = ot::transform_ops(&entry.undo_ops, &committed, false);
            entry.redo_ops = ot::transform_ops(&entry.redo_ops, &committed, false);
            entry.coalesce_block = None;
        }
        for entry in &mut self.redo {
            entry.undo_ops = ot::transform_ops(&entry.undo_ops, &committed, false);
            entry.redo_ops = ot::transform_ops(&entry.redo_ops, &committed, false);
            entry.coalesce_block = None;
        }
        self.edit_rev += 1;
        self.refresh_caches();
        self.sync_all_edits();
        Ok(())
    }

    pub(crate) fn edit_for(&self, block_id: &str) -> Option<&TextEdit> {
        self.edits.get(block_id)
    }

    pub(crate) fn focused_block(&self) -> Option<&str> {
        self.edits
            .iter()
            .find(|(_, edit)| edit.focused)
            .map(|(id, _)| id.as_str())
    }

    pub(crate) fn has_keyboard(&self, block_id: &str) -> bool {
        self.edits.get(block_id).is_some_and(|edit| edit.focused)
    }

    pub(crate) fn edit_mut(&mut self, block_id: &str) -> &mut TextEdit {
        if !self.edits.contains_key(block_id) {
            let text = self
                .doc
                .block(block_id)
                .map(Block::plain_text)
                .unwrap_or_default();
            self.edits.insert(block_id.to_owned(), TextEdit::new(text));
        }
        self.edits.get_mut(block_id).expect("inserted above")
    }

    pub(crate) fn focus_block(&mut self, block_id: &str, caret_at_end: bool) -> bool {
        let changed_active = self.active_block.as_deref() != Some(block_id);
        self.active_block = Some(block_id.to_owned());
        if let Some(table_id) = enclosing_table_id(&self.doc.blocks, block_id) {
            self.active_table_cell = Some((table_id, block_id.to_owned()));
        } else if self
            .doc
            .block(block_id)
            .is_some_and(|b| b.t != "table" && b.t != "tr" && b.t != "td")
        {
            self.active_table_cell = None;
        }
        let edit = self.edit_mut(block_id);
        if caret_at_end {
            let end = edit.text.len();
            edit.anchor = end;
            edit.focus = end;
        }
        changed_active
    }

    pub(crate) fn selected_range(&self, block_id: &str) -> Option<(usize, usize)> {
        let edit = self.edits.get(block_id)?;
        let (raw_lo, raw_hi) = if edit.anchor <= edit.focus {
            (edit.anchor, edit.focus)
        } else {
            (edit.focus, edit.anchor)
        };
        let hi = snap_char_boundary(&edit.text, raw_hi);
        let lo = snap_char_boundary(&edit.text, raw_lo.min(hi));
        (lo < hi).then_some((lo, hi))
    }

    pub(crate) fn sync_block_from_input(&mut self, block_id: &str) -> Option<String> {
        let new_text = self.edits.get(block_id)?.text.clone();
        let blk = self.doc.block(block_id)?.clone();
        let old_text = blk.plain_text();
        if new_text == old_text {
            self.update_slash_menu(block_id, &new_text);
            return None;
        }

        if blk.t == "p"
            && let Some(focus_id) = self.try_markdown_input_rule(block_id, &new_text)
        {
            self.slash_menu = None;
            return Some(focus_id);
        }

        let (at, del, ins) = minimal_utf8_splice(&old_text, &new_text);
        self.apply_local_ops(
            vec![BlockOp::Splice {
                block_id: block_id.to_owned(),
                at,
                del,
                ins,
            }],
            true,
            Some(block_id.to_owned()),
        );
        self.update_slash_menu(block_id, &new_text);
        None
    }

    fn update_slash_menu(&mut self, block_id: &str, text: &str) {
        let open = self
            .slash_menu
            .take_if(|menu| menu.block_id == block_id)
            .map(|menu| (menu.selected, menu.opened_by));
        if text.contains('\n') || self.doc.block(block_id).is_none_or(|b| b.t != "p") {
            return;
        }
        let (query, opened_by) = match (text.strip_prefix('/'), open) {
            (Some(query), _) => (query, SlashOpener::Typed),
            (None, Some((_, SlashOpener::AddButton))) => (text, SlashOpener::AddButton),
            (None, _) => return,
        };
        let count = filtered_slash_items(query).len();
        if count == 0 && opened_by == SlashOpener::AddButton {
            return;
        }
        self.slash_menu = Some(SlashMenu {
            block_id: block_id.to_owned(),
            query: query.to_owned(),
            selected: open.map_or(0, |(selected, _)| selected.min(count.saturating_sub(1))),
            opened_by,
        });
    }

    pub(crate) fn add_block_below(&mut self, block_id: &str) -> Option<String> {
        self.block_menu = None;
        let (parent_id, index) = self.doc.block_location(block_id)?;
        let new_id = self.doc.next_id("b");
        if !self.apply_local_ops(
            vec![BlockOp::Insert {
                parent_id,
                index: index + 1,
                block: Block::new(new_id.clone(), "p"),
            }],
            true,
            None,
        ) {
            return None;
        }
        self.focus_block(&new_id, true);
        self.slash_menu = Some(SlashMenu {
            block_id: new_id.clone(),
            query: String::new(),
            selected: 0,
            opened_by: SlashOpener::AddButton,
        });
        Some(new_id)
    }

    pub(crate) fn close_slash_menu(&mut self, block_id: &str) -> bool {
        self.slash_menu
            .take_if(|menu| menu.block_id == block_id)
            .is_some()
    }

    pub(crate) fn slash_items(&self) -> Vec<SlashItem> {
        match &self.slash_menu {
            Some(menu) => filtered_slash_items(&menu.query),
            None => Vec::new(),
        }
    }

    pub(crate) fn slash_move(&mut self, delta: isize) {
        let Some(menu) = &mut self.slash_menu else {
            return;
        };
        let count = filtered_slash_items(&menu.query).len();
        if count == 0 {
            menu.selected = 0;
            return;
        }
        menu.selected = (menu.selected as isize + delta).rem_euclid(count as isize) as usize;
    }

    pub(crate) fn execute_slash(&mut self, block_id: &str, kind: &str) -> Option<String> {
        self.slash_menu = None;
        self.block_menu = None;
        let (parent_id, index) = self.doc.block_location(block_id)?;
        let replacement = self.make_block_for_kind(block_id, kind);
        let focus_target = first_editable_block_id(std::slice::from_ref(&replacement))
            .unwrap_or_else(|| block_id.to_owned());

        if kind == "divider" {
            let after_id = self.doc.next_id("b");
            let ops = vec![
                BlockOp::Replace {
                    block_id: block_id.to_owned(),
                    block: replacement,
                    deleted_ids: Vec::new(),
                    old_text: None,
                },
                BlockOp::Insert {
                    parent_id,
                    index: index + 1,
                    block: Block::new(after_id.clone(), "p"),
                },
            ];
            if self.apply_local_ops(ops, true, None) {
                self.focus_block(&after_id, true);
                return Some(after_id);
            }
            return None;
        }

        if self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: block_id.to_owned(),
                block: replacement,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        ) {
            self.focus_block(&focus_target, true);
            return Some(focus_target);
        }
        None
    }

    fn make_block_for_kind(&self, id: &str, kind: &str) -> Block {
        let mut used = self.doc.all_ids();
        used.insert(id.to_owned());
        let mut alloc = |prefix: &str| {
            let mut n = used.len() + 1;
            loop {
                let cand = format!("{prefix}_{n:02}");
                if used.insert(cand.clone()) {
                    return cand;
                }
                n += 1;
            }
        };
        match kind {
            "h1" | "h2" | "h3" | "p" | "divider" | "raw_md" => Block::new(id, kind),
            "quote" => {
                let mut q = Block::new(id, "quote");
                q.kids.push(Block::new(alloc("b"), "p"));
                q
            }
            "todo" => {
                let mut b = Block::new(id, "todo");
                b.attrs.insert("checked".into(), json!(false));
                b
            }
            "ul" | "ol" => {
                let mut list = Block::new(id, kind);
                list.kids.push(Block::new(alloc("li"), "li"));
                list
            }
            "callout" => {
                let mut b = Block::new(id, "callout");
                b.attrs.insert("tone".into(), json!("note"));
                b.kids.push(Block::new(alloc("b"), "p"));
                b
            }
            "toggle" => {
                let mut b = Block::new(id, "toggle");
                b.attrs.insert("collapsed".into(), json!(false));
                b.kids.push(Block::new(alloc("b"), "p"));
                b
            }
            "code" => {
                let mut b = Block::new(id, "code");
                b.attrs.insert("lang".into(), json!("text"));
                b
            }
            "mermaid" => Block::with_text(id, "mermaid", "flowchart LR\n  A --> B"),
            "image" => {
                let mut b = Block::new(id, "image");
                b.attrs.insert("src".into(), json!(""));
                b.attrs.insert("width".into(), json!(480));
                b
            }
            "table" => {
                let mut tbl = Block::new(id, "table");
                let specs = vec![
                    TableColSpec {
                        id: "c1".to_owned(),
                        w: 50.0,
                        align: "left".to_owned(),
                    },
                    TableColSpec {
                        id: "c2".to_owned(),
                        w: 50.0,
                        align: "left".to_owned(),
                    },
                ];
                let (order_val, cols_val) = encode_table_cols(&specs);
                tbl.attrs.insert("col_order".into(), order_val);
                tbl.attrs.insert("cols".into(), cols_val);
                for (r_idx, defaults) in [["Column 1", "Column 2"], ["", ""]].iter().enumerate() {
                    let mut tr = Block::new(alloc("r"), "tr");
                    if r_idx == 0 {
                        tr.attrs.insert("header".into(), json!(true));
                    }
                    for (c_idx, label) in defaults.iter().enumerate() {
                        let mut td = Block::with_text(
                            alloc("c"),
                            "td",
                            if r_idx == 0 { *label } else { "" },
                        );
                        td.attrs
                            .insert("col".into(), json!(format!("c{}", c_idx + 1)));
                        tr.kids.push(td);
                    }
                    tbl.kids.push(tr);
                }
                tbl
            }
            "columns" => {
                let mut cols = Block::new(id, "columns");
                cols.attrs.insert("widths".into(), json!([50, 50]));
                for _ in 0..2 {
                    let mut col = Block::new(alloc("col"), "col");
                    col.kids.push(Block::new(alloc("b"), "p"));
                    cols.kids.push(col);
                }
                cols
            }
            _ => Block::new(id, "p"),
        }
    }

    fn try_markdown_input_rule(&mut self, block_id: &str, text: &str) -> Option<String> {
        let (kind, rest, extra_attrs): (&str, &str, Vec<(&str, Value)>) =
            if let Some(rest) = text.strip_prefix("### ") {
                ("h3", rest, vec![])
            } else if let Some(rest) = text.strip_prefix("## ") {
                ("h2", rest, vec![])
            } else if let Some(rest) = text.strip_prefix("# ") {
                ("h1", rest, vec![])
            } else if let Some(rest) = text.strip_prefix("- ").or_else(|| text.strip_prefix("* ")) {
                ("ul", rest, vec![])
            } else if let Some(rest) = text.strip_prefix("1. ") {
                ("ol", rest, vec![])
            } else if let Some(rest) = text
                .strip_prefix("[] ")
                .or_else(|| text.strip_prefix("[ ] "))
            {
                ("todo", rest, vec![("checked", json!(false))])
            } else if let Some(rest) = text
                .strip_prefix("[x] ")
                .or_else(|| text.strip_prefix("[X] "))
            {
                ("todo", rest, vec![("checked", json!(true))])
            } else if let Some(rest) = text.strip_prefix("> ") {
                ("quote", rest, vec![])
            } else if text == "---" || text == "--- " {
                return self.execute_slash(block_id, "divider");
            } else {
                let rest = text.strip_prefix("```")?;
                let lang = rest
                    .strip_suffix(' ')
                    .or_else(|| rest.strip_suffix('\n'))?
                    .trim();
                if lang.eq_ignore_ascii_case("mermaid") {
                    ("mermaid", "", vec![])
                } else {
                    ("code", "", vec![("lang", json!(lang))])
                }
            };

        if matches!(kind, "ul" | "ol") {
            let mut list = Block::new(block_id, kind);
            let li_id = self.doc.next_id("li");
            list.kids.push(Block::with_text(li_id.clone(), "li", rest));
            if self.apply_local_ops(
                vec![BlockOp::Replace {
                    block_id: block_id.to_owned(),
                    block: list,
                    deleted_ids: Vec::new(),
                    old_text: None,
                }],
                true,
                None,
            ) {
                self.focus_block(&li_id, true);
                return Some(li_id);
            }
            return None;
        }

        if kind == "quote" {
            let mut quote = Block::new(block_id, "quote");
            let p_id = self.doc.next_id("b");
            quote.kids.push(Block::with_text(p_id.clone(), "p", rest));
            if self.apply_local_ops(
                vec![BlockOp::Replace {
                    block_id: block_id.to_owned(),
                    block: quote,
                    deleted_ids: Vec::new(),
                    old_text: None,
                }],
                true,
                None,
            ) {
                self.focus_block(&p_id, true);
                return Some(p_id);
            }
            return None;
        }

        let mut blk = Block::with_text(block_id, kind, rest);
        for (k, v) in extra_attrs {
            blk.attrs.insert(k.to_owned(), v);
        }
        if self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: block_id.to_owned(),
                block: blk,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        ) {
            self.focus_block(block_id, true);
            return Some(block_id.to_owned());
        }
        None
    }

    pub(crate) fn split_block(&mut self, block_id: &str) -> Option<String> {
        let blk = self.doc.block(block_id)?.clone();
        if matches!(blk.t.as_str(), "code" | "mermaid" | "raw_md" | "td") {
            return None;
        }
        let plain = blk.plain_text();
        let raw_caret = self
            .edits
            .get(block_id)
            .map(|e| e.focus)
            .unwrap_or(plain.len());
        let caret = snap_char_boundary(&plain, raw_caret);
        let new_id = self.doc.next_id(if blk.t == "li" { "li" } else { "b" });
        let new_type = match blk.t.as_str() {
            "li" => "li",
            "todo" => "todo",
            _ => "p",
        };
        if !self.apply_local_ops(
            vec![BlockOp::Split {
                block_id: block_id.to_owned(),
                at: caret,
                new_id: new_id.clone(),
                new_type: new_type.to_owned(),
                parent_id: String::new(),
                index: 0,
            }],
            true,
            None,
        ) {
            return None;
        }
        self.focus_block(&new_id, false);
        if let Some(edit) = self.edits.get_mut(&new_id) {
            edit.anchor = 0;
            edit.focus = 0;
        }
        Some(new_id)
    }

    pub(crate) fn backspace_at_start(&mut self, block_id: &str) -> Option<String> {
        let blk = self.doc.block(block_id)?.clone();
        if matches!(blk.t.as_str(), "td" | "code" | "mermaid" | "raw_md") {
            return None;
        }
        if matches!(blk.t.as_str(), "h1" | "h2" | "h3" | "todo") && blk.kids.is_empty() {
            let mut next = blk;
            next.t = "p".to_owned();
            next.attrs.clear();
            if self.apply_local_ops(
                vec![BlockOp::Replace {
                    block_id: block_id.to_owned(),
                    block: next,
                    deleted_ids: Vec::new(),
                    old_text: None,
                }],
                true,
                None,
            ) {
                self.focus_block(block_id, false);
                return Some(block_id.to_owned());
            }
            return None;
        }
        let (parent_id, idx) = self.doc.block_location(block_id)?;
        if idx == 0 {
            return None;
        }
        let siblings = siblings_ref(&self.doc.blocks, &parent_id)?;
        let prev = &siblings[idx - 1];
        if !is_joinable_text_block(&prev.t) {
            return None;
        }
        if !blk.kids.is_empty() && !can_render_kids(&prev.t) {
            return None;
        }
        let prev_id = prev.id.clone();
        let prev_len = prev.plain_text().len();
        if !self.apply_local_ops(
            vec![BlockOp::Join(JoinOp::new(prev_id.clone(), block_id))],
            true,
            None,
        ) {
            return None;
        }
        self.focus_block(&prev_id, false);
        if let Some(edit) = self.edits.get_mut(&prev_id) {
            let clamped = snap_char_boundary(&edit.text, prev_len);
            edit.anchor = clamped;
            edit.focus = clamped;
        }
        Some(prev_id)
    }

    pub(crate) fn toggle_format(&mut self, block_id: &str, tag: &str) -> bool {
        let Some((start, end)) = self.selected_range(block_id) else {
            return false;
        };
        let Some(blk) = self.doc.block(block_id) else {
            return false;
        };
        let already_marked = range_has_mark(&blk.c, start, end, tag);
        let mark = Mark {
            tag: tag.to_owned(),
            args: Vec::new(),
        };
        self.apply_local_ops(
            vec![BlockOp::Format {
                block_id: block_id.to_owned(),
                start,
                end,
                mark,
                add: !already_marked,
            }],
            true,
            None,
        )
    }

    pub(crate) fn turn_into(&mut self, block_id: &str, new_type: &str) -> Option<String> {
        self.block_menu = None;
        let blk = self.doc.block(block_id)?.clone();
        if matches!(blk.t.as_str(), "table" | "columns" | "tr" | "td" | "col") {
            return None;
        }
        if matches!(
            new_type,
            "table" | "columns" | "divider" | "image" | "mermaid"
        ) {
            if !blk.kids.is_empty() {
                return None;
            }
            return self.execute_slash(block_id, new_type);
        }
        if !blk.kids.is_empty() && !can_render_kids(new_type) {
            if blk.t == "quote" && blk.kids.len() == 1 && blk.kids[0].kids.is_empty() {
                let mut next = blk.kids[0].clone();
                next.id = block_id.to_owned();
                next.t = new_type.to_owned();
                next.attrs.clear();
                if new_type == "todo" {
                    next.attrs.insert("checked".into(), json!(false));
                } else if new_type == "code" {
                    next.attrs.insert("lang".into(), json!("text"));
                }
                if self.apply_local_ops(
                    vec![BlockOp::Replace {
                        block_id: block_id.to_owned(),
                        block: next,
                        deleted_ids: Vec::new(),
                        old_text: None,
                    }],
                    true,
                    None,
                ) {
                    self.focus_block(block_id, true);
                    return Some(block_id.to_owned());
                }
            }
            return None;
        }
        let mut next = blk.clone();
        next.t = new_type.to_owned();
        next.attrs.clear();
        match new_type {
            "todo" => {
                next.attrs.insert("checked".into(), json!(false));
            }
            "quote" => {
                if next.kids.is_empty() {
                    let kid_id = self.doc.next_id("b");
                    let mut p = Block::new(kid_id, "p");
                    p.c = std::mem::take(&mut next.c);
                    next.kids.push(p);
                }
            }
            "callout" => {
                next.attrs.insert("tone".into(), json!("note"));
                if next.kids.is_empty() {
                    let kid_id = self.doc.next_id("b");
                    let mut p = Block::new(kid_id, "p");
                    p.c = std::mem::take(&mut next.c);
                    next.kids.push(p);
                }
            }
            "toggle" => {
                next.attrs.insert("collapsed".into(), json!(false));
                if next.kids.is_empty() {
                    next.kids.push(Block::new(self.doc.next_id("b"), "p"));
                }
            }
            "code" => {
                next.attrs.insert("lang".into(), json!("text"));
            }
            _ => {}
        }
        let focus = first_editable_block_id(std::slice::from_ref(&next))
            .unwrap_or_else(|| block_id.to_owned());
        if self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: block_id.to_owned(),
                block: next,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        ) {
            self.focus_block(&focus, true);
            return Some(focus);
        }
        None
    }

    pub(crate) fn move_block_relative(&mut self, block_id: &str, delta: isize) -> bool {
        self.block_menu = None;
        let Some((parent_id, index)) = self.doc.block_location(block_id) else {
            return false;
        };
        let Some(siblings) = siblings_ref(&self.doc.blocks, &parent_id) else {
            return false;
        };
        let target = index as isize + delta;
        if target < 0 || target as usize >= siblings.len() {
            return false;
        }
        self.apply_local_ops(
            vec![BlockOp::Move {
                block_id: block_id.to_owned(),
                parent_id,
                index: target as usize,
                from_parent_id: String::new(),
                from_index: None,
            }],
            true,
            None,
        )
    }

    pub(crate) fn split_block_into_columns(&mut self, block_id: &str) -> Option<String> {
        self.block_menu = None;
        let (parent_id, index) = self.doc.block_location(block_id)?;
        let siblings = siblings_ref(&self.doc.blocks, &parent_id)?;
        let blk = siblings[index].clone();
        if blk.t == "columns" {
            return self.columns_add_col(block_id);
        }
        if matches!(blk.t.as_str(), "tr" | "td" | "col" | "li") {
            return None;
        }
        let mut used = self.doc.all_ids();
        let mut alloc = |prefix: &str| {
            let mut n = used.len() + 1;
            loop {
                let cand = format!("{prefix}_{n:02}");
                if used.insert(cand.clone()) {
                    return cand;
                }
                n += 1;
            }
        };
        let col1_id = alloc("col");
        let col2_id = alloc("col");
        let right_p_id = alloc("b");
        let mut cols = Block::new(block_id, "columns");
        cols.attrs.insert("widths".into(), json!([50, 50]));
        let mut col1 = Block::new(col1_id, "col");
        let mut moved = blk;
        moved.id = alloc("b");
        col1.kids.push(moved);
        let mut col2 = Block::new(col2_id, "col");
        col2.kids.push(Block::new(right_p_id.clone(), "p"));
        cols.kids.push(col1);
        cols.kids.push(col2);

        if self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: block_id.to_owned(),
                block: cols,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        ) {
            self.focus_block(&right_p_id, true);
            return Some(right_p_id);
        }
        None
    }

    pub(crate) fn duplicate_block(&mut self, block_id: &str) -> Option<String> {
        self.block_menu = None;
        let (parent_id, index) = self.doc.block_location(block_id)?;
        let orig = self.doc.block(block_id)?.clone();
        let mut used = self.doc.all_ids();
        let cloned = rekey_block(&orig, &mut used);
        let new_focus = first_editable_block_id(std::slice::from_ref(&cloned))
            .unwrap_or_else(|| cloned.id.clone());
        if self.apply_local_ops(
            vec![BlockOp::Insert {
                parent_id,
                index: index + 1,
                block: cloned,
            }],
            true,
            None,
        ) {
            self.focus_block(&new_focus, true);
            return Some(new_focus);
        }
        None
    }

    pub(crate) fn delete_block(&mut self, block_id: &str) -> Option<String> {
        self.block_menu = None;
        let (parent_id, index) = self.doc.block_location(block_id)?;
        if parent_id.is_empty() && self.doc.blocks.len() <= 1 {
            let empty = Block::new(block_id, "p");
            if self.apply_local_ops(
                vec![BlockOp::Replace {
                    block_id: block_id.to_owned(),
                    block: empty,
                    deleted_ids: Vec::new(),
                    old_text: None,
                }],
                true,
                None,
            ) {
                self.focus_block(block_id, false);
                return Some(block_id.to_owned());
            }
            return None;
        }
        if !self.apply_local_ops(
            vec![BlockOp::Delete {
                block_id: block_id.to_owned(),
                parent_id,
                index,
                deleted_ids: Vec::new(),
                split_off: Vec::new(),
            }],
            true,
            None,
        ) {
            return None;
        }
        let next_focus = first_editable_block_id(&self.doc.blocks);
        self.active_block = next_focus.clone();
        next_focus
    }

    pub(crate) fn toggle_todo(&mut self, block_id: &str) -> bool {
        let Some(blk) = self.doc.block(block_id) else {
            return false;
        };
        let checked = blk
            .attrs
            .get("checked")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.apply_local_ops(
            vec![BlockOp::SetAttr {
                block_id: block_id.to_owned(),
                key: "checked".into(),
                value: Some(json!(!checked)),
            }],
            true,
            None,
        )
    }

    pub(crate) fn toggle_collapsed(&mut self, block_id: &str) -> bool {
        let Some(blk) = self.doc.block(block_id) else {
            return false;
        };
        let collapsed = blk
            .attrs
            .get("collapsed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.apply_local_ops(
            vec![BlockOp::SetAttr {
                block_id: block_id.to_owned(),
                key: "collapsed".into(),
                value: Some(json!(!collapsed)),
            }],
            true,
            None,
        )
    }

    pub(crate) fn cycle_callout_tone(&mut self, block_id: &str) -> bool {
        let Some(blk) = self.doc.block(block_id) else {
            return false;
        };
        let cur = blk
            .attrs
            .get("tone")
            .and_then(Value::as_str)
            .unwrap_or("note");
        let next = match cur {
            "note" | "info" => "tip",
            "tip" => "warning",
            "warning" | "caution" => "danger",
            _ => "note",
        };
        self.apply_local_ops(
            vec![BlockOp::SetAttr {
                block_id: block_id.to_owned(),
                key: "tone".into(),
                value: Some(json!(next)),
            }],
            true,
            None,
        )
    }

    pub(crate) fn resize_image(&mut self, block_id: &str, width: f64) -> bool {
        let clamped = width.clamp(160.0, 960.0).round();
        self.apply_local_ops(
            vec![BlockOp::SetAttr {
                block_id: block_id.to_owned(),
                key: "width".into(),
                value: Some(json!(clamped)),
            }],
            true,
            None,
        )
    }

    pub(crate) fn table_cols(&self, table_id: &str) -> Vec<TableColSpec> {
        if let Some(drag) = &self.table_drag
            && drag.table_id == table_id
        {
            return drag.preview_cols.clone();
        }
        self.doc
            .block(table_id)
            .map(parse_table_cols)
            .unwrap_or_default()
    }

    pub(crate) fn table_set_cols(&mut self, table_id: &str, cols: &[TableColSpec]) {
        let (order_val, cols_val) = encode_table_cols(cols);
        self.apply_local_ops(
            vec![
                BlockOp::SetAttr {
                    block_id: table_id.to_owned(),
                    key: "col_order".into(),
                    value: Some(order_val),
                },
                BlockOp::SetAttr {
                    block_id: table_id.to_owned(),
                    key: "cols".into(),
                    value: Some(cols_val),
                },
            ],
            true,
            None,
        );
    }

    pub(crate) fn compute_resized_table_cols(
        start_cols: &[TableColSpec],
        col_idx: usize,
        delta_px: f32,
        table_width: f32,
    ) -> Vec<TableColSpec> {
        let mut next = start_cols.to_vec();
        if col_idx + 1 >= next.len() {
            return next;
        }
        let total_w: f64 = next.iter().map(|c| c.w.max(MIN_WEIGHT)).sum();
        let px = (table_width as f64).max(200.0);
        let delta_w = (delta_px as f64 / px) * total_w;
        let pair_sum = next[col_idx].w + next[col_idx + 1].w;
        let next_left =
            (next[col_idx].w + delta_w).clamp(MIN_WEIGHT, (pair_sum - MIN_WEIGHT).max(MIN_WEIGHT));
        let next_right = (pair_sum - next_left).max(MIN_WEIGHT);
        next[col_idx].w = round2(next_left);
        next[col_idx + 1].w = round2(next_right);
        next
    }

    pub(crate) fn table_autofit_cols(&mut self, table_id: &str) {
        let Some(tbl) = self.doc.block(table_id).cloned() else {
            return;
        };
        let mut cols = parse_table_cols(&tbl);
        if cols.is_empty() {
            return;
        }
        let mut max_chars = vec![4usize; cols.len()];
        for tr in &tbl.kids {
            for (i, td) in tr.kids.iter().enumerate() {
                if i < max_chars.len() {
                    let longest = td
                        .plain_text()
                        .lines()
                        .map(|l| l.chars().count())
                        .max()
                        .unwrap_or(0);
                    max_chars[i] = max_chars[i].max(longest);
                }
            }
        }
        let sum: f64 = max_chars.iter().map(|&n| n as f64).sum::<f64>().max(1.0);
        for (c, &chars) in cols.iter_mut().zip(max_chars.iter()) {
            c.w = round2(((chars as f64 / sum) * 100.0).max(MIN_WEIGHT));
        }
        self.table_set_cols(table_id, &cols);
    }

    pub(crate) fn table_has_header_row(tbl: &Block) -> bool {
        tbl.kids
            .first()
            .and_then(|tr| tr.attrs.get("header"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    pub(crate) fn table_toggle_header(&mut self, table_id: &str) {
        let Some(tbl) = self.doc.block(table_id) else {
            return;
        };
        let Some(first_tr) = tbl.kids.first() else {
            return;
        };
        let cur = Self::table_has_header_row(tbl);
        let value = if cur { None } else { Some(json!(true)) };
        self.apply_local_ops(
            vec![BlockOp::SetAttr {
                block_id: first_tr.id.clone(),
                key: "header".into(),
                value,
            }],
            true,
            None,
        );
    }

    pub(crate) fn clear_sync_conflicts(&mut self) -> bool {
        fn collect(blocks: &[Block], out: &mut Vec<String>) {
            for b in blocks {
                if b.attrs
                    .get("sync_conflict")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    out.push(b.id.clone());
                }
                collect(&b.kids, out);
            }
        }
        let mut ids = Vec::new();
        collect(&self.doc.blocks, &mut ids);
        if ids.is_empty() {
            return false;
        }
        let ops = ids
            .into_iter()
            .map(|block_id| BlockOp::SetAttr {
                block_id,
                key: "sync_conflict".to_owned(),
                value: None,
            })
            .collect();
        self.apply_local_ops(ops, true, None);
        true
    }

    pub(crate) fn table_add_row(&mut self, table_id: &str) -> Option<String> {
        let tbl = self.doc.block(table_id)?.clone();
        let cols = parse_table_cols(&tbl);
        let mut used = self.doc.all_ids();
        let mut alloc = |prefix: &str| {
            let mut n = used.len() + 1;
            loop {
                let cand = format!("{prefix}_{n:02}");
                if used.insert(cand.clone()) {
                    return cand;
                }
                n += 1;
            }
        };
        let mut tr = Block::new(alloc("r"), "tr");
        let mut first_td = None;
        for col in &cols {
            let td_id = alloc("c");
            if first_td.is_none() {
                first_td = Some(td_id.clone());
            }
            let mut td = Block::new(td_id, "td");
            td.attrs.insert("col".into(), json!(col.id));
            tr.kids.push(td);
        }
        let idx = tbl.kids.len();
        if self.apply_local_ops(
            vec![BlockOp::Insert {
                parent_id: table_id.to_owned(),
                index: idx,
                block: tr,
            }],
            true,
            None,
        ) {
            if let Some(ref td) = first_td {
                self.focus_block(td, true);
            }
            return first_td;
        }
        None
    }

    pub(crate) fn table_delete_row(&mut self, table_id: &str) -> bool {
        let Some(tbl) = self.doc.block(table_id).cloned() else {
            return false;
        };
        if tbl.kids.len() <= 1 {
            return false;
        }
        let row_idx = self
            .active_table_cell
            .as_ref()
            .filter(|(tid, _)| tid == table_id)
            .and_then(|(_, td_id)| {
                tbl.kids
                    .iter()
                    .position(|tr| tr.kids.iter().any(|td| td.id == *td_id))
            })
            .unwrap_or(tbl.kids.len() - 1);
        let tr_id = tbl.kids[row_idx].id.clone();
        if !self.apply_local_ops(
            vec![BlockOp::Delete {
                block_id: tr_id,
                parent_id: table_id.to_owned(),
                index: row_idx,
                deleted_ids: Vec::new(),
                split_off: Vec::new(),
            }],
            true,
            None,
        ) {
            return false;
        }
        if let Some(next_td) = self
            .doc
            .block(table_id)
            .and_then(|t| t.kids.get(row_idx.min(t.kids.len().saturating_sub(1))))
            .and_then(|tr| tr.kids.first())
            .map(|td| td.id.clone())
        {
            self.focus_block(&next_td, true);
        }
        true
    }

    pub(crate) fn table_move_row(&mut self, table_id: &str, delta: isize) -> bool {
        let Some(tbl) = self.doc.block(table_id).cloned() else {
            return false;
        };
        let Some(row_idx) = self
            .active_table_cell
            .as_ref()
            .filter(|(tid, _)| tid == table_id)
            .and_then(|(_, td_id)| {
                tbl.kids
                    .iter()
                    .position(|tr| tr.kids.iter().any(|td| td.id == *td_id))
            })
        else {
            return false;
        };
        let target = row_idx as isize + delta;
        if target < 0 || target as usize >= tbl.kids.len() {
            return false;
        }
        let tr_id = tbl.kids[row_idx].id.clone();
        self.apply_local_ops(
            vec![BlockOp::Move {
                block_id: tr_id,
                parent_id: table_id.to_owned(),
                index: target as usize,
                from_parent_id: String::new(),
                from_index: None,
            }],
            true,
            None,
        )
    }

    pub(crate) fn table_add_col(&mut self, table_id: &str) -> Option<String> {
        let mut tbl = self.doc.block(table_id)?.clone();
        let mut cols = parse_table_cols(&tbl);
        let new_col_id = next_unique_col_id(&cols);
        let avg_w = if cols.is_empty() {
            50.0
        } else {
            round2(cols.iter().map(|c| c.w).sum::<f64>() / cols.len() as f64)
        };
        cols.push(TableColSpec {
            id: new_col_id.clone(),
            w: avg_w.max(MIN_WEIGHT),
            align: "left".to_owned(),
        });
        let (order_val, cols_val) = encode_table_cols(&cols);
        tbl.attrs.insert("col_order".into(), order_val);
        tbl.attrs.insert("cols".into(), cols_val);
        let mut used = self.doc.all_ids();
        let mut alloc = |prefix: &str| {
            let mut n = used.len() + 1;
            loop {
                let cand = format!("{prefix}_{n:02}");
                if used.insert(cand.clone()) {
                    return cand;
                }
                n += 1;
            }
        };
        let mut first_new_td = None;
        for tr in &mut tbl.kids {
            let td_id = alloc("c");
            if first_new_td.is_none() {
                first_new_td = Some(td_id.clone());
            }
            let mut td = Block::new(td_id, "td");
            td.attrs.insert("col".into(), json!(new_col_id));
            tr.kids.push(td);
        }
        if self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: table_id.to_owned(),
                block: tbl,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        ) {
            if let Some(ref td) = first_new_td {
                self.focus_block(td, true);
            }
            return first_new_td;
        }
        None
    }

    pub(crate) fn table_delete_col(&mut self, table_id: &str) -> bool {
        let Some(mut tbl) = self.doc.block(table_id).cloned() else {
            return false;
        };
        let mut cols = parse_table_cols(&tbl);
        if cols.len() <= 1 {
            return false;
        }
        let col_idx = self
            .active_table_col_index(table_id, &tbl)
            .unwrap_or(cols.len() - 1);
        cols.remove(col_idx);
        let (order_val, cols_val) = encode_table_cols(&cols);
        tbl.attrs.insert("col_order".into(), order_val);
        tbl.attrs.insert("cols".into(), cols_val);
        for tr in &mut tbl.kids {
            if col_idx < tr.kids.len() {
                tr.kids.remove(col_idx);
            }
        }
        self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: table_id.to_owned(),
                block: tbl,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        )
    }

    pub(crate) fn table_move_col(&mut self, table_id: &str, delta: isize) -> bool {
        let Some(mut tbl) = self.doc.block(table_id).cloned() else {
            return false;
        };
        let mut cols = parse_table_cols(&tbl);
        let Some(col_idx) = self.active_table_col_index(table_id, &tbl) else {
            return false;
        };
        let target = col_idx as isize + delta;
        if target < 0 || target as usize >= cols.len() {
            return false;
        }
        let target = target as usize;
        cols.swap(col_idx, target);
        let (order_val, cols_val) = encode_table_cols(&cols);
        tbl.attrs.insert("col_order".into(), order_val);
        tbl.attrs.insert("cols".into(), cols_val);
        for tr in &mut tbl.kids {
            if col_idx < tr.kids.len() && target < tr.kids.len() {
                tr.kids.swap(col_idx, target);
            }
        }
        self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: table_id.to_owned(),
                block: tbl,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        )
    }

    pub(crate) fn table_cycle_align(&mut self, table_id: &str) {
        let Some(tbl) = self.doc.block(table_id).cloned() else {
            return;
        };
        let mut cols = parse_table_cols(&tbl);
        let col_idx = self.active_table_col_index(table_id, &tbl).unwrap_or(0);
        if col_idx >= cols.len() {
            return;
        }
        cols[col_idx].align = match cols[col_idx].align.as_str() {
            "left" => "center".to_owned(),
            "center" => "right".to_owned(),
            _ => "left".to_owned(),
        };
        self.table_set_cols(table_id, &cols);
    }

    fn active_table_col_index(&self, table_id: &str, tbl: &Block) -> Option<usize> {
        let (_, td_id) = self
            .active_table_cell
            .as_ref()
            .filter(|(tid, _)| tid == table_id)?;
        for tr in &tbl.kids {
            if let Some(c) = tr.kids.iter().position(|td| td.id == *td_id) {
                return Some(c);
            }
        }
        None
    }

    pub(crate) fn table_neighbor_cell(&self, td_id: &str, delta: isize) -> Option<String> {
        let table_id = enclosing_table_id(&self.doc.blocks, td_id)?;
        let tbl = self.doc.block(&table_id)?;
        let mut flat = Vec::new();
        for tr in &tbl.kids {
            for td in &tr.kids {
                flat.push(td.id.as_str());
            }
        }
        let pos = flat.iter().position(|&id| id == td_id)?;
        let next = pos as isize + delta;
        if next < 0 || next as usize >= flat.len() {
            return None;
        }
        Some(flat[next as usize].to_owned())
    }

    pub(crate) fn columns_widths(&self, columns_id: &str) -> Vec<f64> {
        if let Some(drag) = &self.col_drag
            && drag.columns_id == columns_id
        {
            return drag.preview_widths.clone();
        }
        self.doc
            .block(columns_id)
            .map(parse_columns_widths)
            .unwrap_or_default()
    }

    pub(crate) fn compute_resized_column_widths(
        start_widths: &[f64],
        left_idx: usize,
        delta_px: f32,
        total_width: f32,
    ) -> Vec<f64> {
        let mut next = start_widths.to_vec();
        if left_idx + 1 >= next.len() {
            return next;
        }
        let total_w: f64 = next.iter().map(|w| w.max(MIN_WEIGHT)).sum();
        let px = (total_width as f64).max(200.0);
        let delta_w = (delta_px as f64 / px) * total_w;
        let pair_sum = next[left_idx] + next[left_idx + 1];
        let next_left =
            (next[left_idx] + delta_w).clamp(MIN_WEIGHT, (pair_sum - MIN_WEIGHT).max(MIN_WEIGHT));
        let next_right = (pair_sum - next_left).max(MIN_WEIGHT);
        next[left_idx] = round2(next_left);
        next[left_idx + 1] = round2(next_right);
        next
    }

    pub(crate) fn columns_set_widths(&mut self, columns_id: &str, widths: &[f64]) {
        self.apply_local_ops(
            vec![BlockOp::SetAttr {
                block_id: columns_id.to_owned(),
                key: "widths".into(),
                value: Some(Value::Array(
                    widths.iter().map(|&w| json!(round2(w))).collect(),
                )),
            }],
            true,
            None,
        );
    }

    pub(crate) fn columns_add_col(&mut self, columns_id: &str) -> Option<String> {
        let mut cols = self.doc.block(columns_id)?.clone();
        if cols.kids.len() >= 4 {
            return None;
        }
        let mut widths = parse_columns_widths(&cols);
        let avg = round2(widths.iter().sum::<f64>() / widths.len().max(1) as f64).max(MIN_WEIGHT);
        widths.push(avg);
        cols.attrs.insert(
            "widths".into(),
            Value::Array(widths.into_iter().map(|w| json!(round2(w))).collect()),
        );
        let mut used = self.doc.all_ids();
        let mut alloc = |prefix: &str| {
            let mut n = used.len() + 1;
            loop {
                let cand = format!("{prefix}_{n:02}");
                if used.insert(cand.clone()) {
                    return cand;
                }
                n += 1;
            }
        };
        let mut col = Block::new(alloc("col"), "col");
        let p_id = alloc("b");
        col.kids.push(Block::new(p_id.clone(), "p"));
        cols.kids.push(col);
        if self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: columns_id.to_owned(),
                block: cols,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        ) {
            self.focus_block(&p_id, true);
            return Some(p_id);
        }
        None
    }

    pub(crate) fn columns_remove_col(&mut self, columns_id: &str, col_idx: usize) -> bool {
        let Some(mut cols) = self.doc.block(columns_id).cloned() else {
            return false;
        };
        if col_idx >= cols.kids.len() {
            return false;
        }
        cols.kids.remove(col_idx);
        if cols.kids.len() <= 1 {
            let remaining = cols
                .kids
                .pop()
                .and_then(|mut c| c.kids.pop())
                .unwrap_or_else(|| Block::new(columns_id, "p"));
            return self.apply_local_ops(
                vec![BlockOp::Replace {
                    block_id: columns_id.to_owned(),
                    block: remaining,
                    deleted_ids: Vec::new(),
                    old_text: None,
                }],
                true,
                None,
            );
        }
        let mut widths = parse_columns_widths(&cols);
        if col_idx < widths.len() {
            widths.remove(col_idx);
        }
        while widths.len() < cols.kids.len() {
            widths.push(50.0);
        }
        widths.truncate(cols.kids.len());
        cols.attrs.insert(
            "widths".into(),
            Value::Array(widths.into_iter().map(|w| json!(round2(w))).collect()),
        );
        self.apply_local_ops(
            vec![BlockOp::Replace {
                block_id: columns_id.to_owned(),
                block: cols,
                deleted_ids: Vec::new(),
                old_text: None,
            }],
            true,
            None,
        )
    }

    pub(crate) fn undo(&mut self) -> Option<String> {
        let entry = self.undo.pop()?;
        self.slash_menu = None;
        self.block_menu = None;
        let Ok((next, committed)) = ot::apply_ops(&self.doc, &entry.undo_ops) else {
            return None;
        };
        let redo_ops = inverse_ops_for_sequence(&self.doc, &committed);
        self.doc = next;
        self.edit_rev += 1;
        self.refresh_caches();
        self.sync_all_edits();
        self.pending_ops.extend(committed);
        let focus = entry.before_focus.clone();
        self.redo.push(UndoEntry {
            undo_ops: entry.undo_ops,
            redo_ops,
            before_focus: entry.before_focus,
            after_focus: entry.after_focus,
            coalesce_block: None,
        });
        if let Some(ref id) = focus
            && self.doc.block(id).is_some()
        {
            self.active_block = Some(id.clone());
        }
        self.active_block.clone()
    }

    pub(crate) fn redo(&mut self) -> Option<String> {
        let entry = self.redo.pop()?;
        self.slash_menu = None;
        self.block_menu = None;
        let Ok((next, committed)) = ot::apply_ops(&self.doc, &entry.redo_ops) else {
            return None;
        };
        let undo_ops = inverse_ops_for_sequence(&self.doc, &committed);
        self.doc = next;
        self.edit_rev += 1;
        self.refresh_caches();
        self.sync_all_edits();
        self.pending_ops.extend(committed);
        let focus = entry.after_focus.clone();
        self.undo.push(UndoEntry {
            undo_ops,
            redo_ops: entry.redo_ops,
            before_focus: entry.before_focus,
            after_focus: entry.after_focus,
            coalesce_block: None,
        });
        if let Some(ref id) = focus
            && self.doc.block(id).is_some()
        {
            self.active_block = Some(id.clone());
        }
        self.active_block.clone()
    }

    fn apply_local_ops(
        &mut self,
        ops: Vec<BlockOp>,
        record_undo: bool,
        coalesce_block: Option<String>,
    ) -> bool {
        if ops.is_empty() {
            return false;
        }
        let Ok((next, committed)) = ot::apply_ops(&self.doc, &ops) else {
            return false;
        };
        let is_single_splice =
            committed.len() == 1 && matches!(&committed[0], BlockOp::Splice { .. });
        let before_focus = self.active_block.clone();
        if record_undo {
            let undo_ops = inverse_ops_for_sequence(&self.doc, &committed);
            let coalesced = if let Some(ref bid) = coalesce_block
                && let Some(top) = self.undo.last_mut()
                && top.coalesce_block.as_deref() == Some(bid.as_str())
                && is_single_splice
            {
                let mut combined_undo = undo_ops.clone();
                combined_undo.extend(top.undo_ops.iter().cloned());
                top.undo_ops = combined_undo;
                top.redo_ops.extend(committed.iter().cloned());
                top.after_focus = self.active_block.clone();
                true
            } else {
                false
            };
            if !coalesced {
                self.undo.push(UndoEntry {
                    undo_ops,
                    redo_ops: committed.clone(),
                    before_focus,
                    after_focus: self.active_block.clone(),
                    coalesce_block,
                });
                if self.undo.len() > UNDO_LIMIT {
                    self.undo.remove(0);
                }
            }
            self.redo.clear();
        }
        self.doc = next;
        self.edit_rev += 1;
        self.refresh_caches();
        if is_single_splice && let BlockOp::Splice { block_id, .. } = &committed[0] {
            self.sync_single_block_edit(block_id);
        } else {
            self.sync_all_edits();
        }
        self.pending_ops.extend(committed);
        true
    }

    fn refresh_caches(&mut self) {
        self.doc_title_cache = self.doc.title();
        self.word_count_cache = self.doc.word_count();
        self.has_chips_cache = blocks_have_chips(&self.doc.blocks);
    }

    fn sync_single_block_edit(&mut self, block_id: &str) {
        if let Some(blk) = self.doc.block(block_id) {
            let plain = blk.plain_text();
            match self.edits.get_mut(block_id) {
                Some(edit) => {
                    if edit.text != plain {
                        let was_focus = edit.focus;
                        let was_anchor = edit.anchor;
                        edit.text = plain;
                        edit.focus = snap_char_boundary(&edit.text, was_focus);
                        edit.anchor = snap_char_boundary(&edit.text, was_anchor);
                    }
                }
                None => {
                    self.edits.insert(block_id.to_owned(), TextEdit::new(plain));
                }
            }
        }
    }

    fn sync_all_edits(&mut self) {
        let mut live_ids = BTreeSet::new();
        sync_edits_recursive(&self.doc.blocks, &mut self.edits, &mut live_ids);
        self.edits.retain(|k, _| live_ids.contains(k));
    }
}

fn inverse_ops_for_sequence(before: &Doc, committed: &[BlockOp]) -> Vec<BlockOp> {
    let mut cur = before.clone();
    let mut inverses = Vec::with_capacity(committed.len());
    for op in committed {
        let inverse = inverse_single_op(&cur, op);
        if let Ok((next, _)) = ot::apply_ops(&cur, std::slice::from_ref(op)) {
            cur = next;
        }
        if let Some(inverse) = inverse {
            match ot::apply_ops(&cur, std::slice::from_ref(&inverse)) {
                Ok((_, committed_inverse)) => inverses.extend(committed_inverse),
                Err(_) => inverses.push(inverse),
            }
        }
    }
    inverses.reverse();
    inverses
}

fn inverse_single_op(before: &Doc, op: &BlockOp) -> Option<BlockOp> {
    match op {
        BlockOp::Insert {
            parent_id,
            index,
            block,
        } => Some(BlockOp::Delete {
            block_id: block.id.clone(),
            parent_id: parent_id.clone(),
            index: *index,
            deleted_ids: Vec::new(),
            split_off: Vec::new(),
        }),
        BlockOp::Delete {
            block_id,
            parent_id,
            index,
            ..
        } => {
            let old = before.block(block_id)?.clone();
            Some(BlockOp::Insert {
                parent_id: parent_id.clone(),
                index: *index,
                block: old,
            })
        }
        BlockOp::Move { block_id, .. } => {
            let (old_parent, old_index) = before.block_location(block_id)?;
            Some(BlockOp::Move {
                block_id: block_id.clone(),
                parent_id: old_parent,
                index: old_index,
                from_parent_id: String::new(),
                from_index: None,
            })
        }
        BlockOp::SetAttr { block_id, key, .. } => {
            let old_val = if block_id.is_empty() && key == "page.width" {
                before
                    .page
                    .as_ref()
                    .and_then(|p| p.width.as_ref())
                    .map(|w| Value::String(w.clone()))
            } else {
                before.block(block_id)?.attrs.get(key).cloned()
            };
            Some(BlockOp::SetAttr {
                block_id: block_id.clone(),
                key: key.clone(),
                value: old_val,
            })
        }
        BlockOp::Replace { block_id, .. } => {
            let old = before.block(block_id)?.clone();
            Some(BlockOp::Replace {
                block_id: block_id.clone(),
                block: old,
                deleted_ids: Vec::new(),
                old_text: None,
            })
        }
        BlockOp::Splice {
            block_id,
            at,
            del,
            ins,
        } => {
            let plain = before.block(block_id)?.plain_text();
            let start = snap_char_boundary(&plain, *at);
            let end = snap_char_boundary(&plain, start.saturating_add(*del));
            let removed = plain[start..end].to_owned();
            Some(BlockOp::Splice {
                block_id: block_id.clone(),
                at: start,
                del: ins.len(),
                ins: removed,
            })
        }
        BlockOp::Format {
            block_id,
            start,
            end,
            mark,
            add,
        } => Some(BlockOp::Format {
            block_id: block_id.clone(),
            start: *start,
            end: *end,
            mark: mark.clone(),
            add: !*add,
        }),
        BlockOp::Split {
            block_id, new_id, ..
        } => Some(BlockOp::Join(JoinOp::new(block_id, new_id))),
        BlockOp::Join(JoinOp {
            target_id,
            source_id,
            target_len,
            ..
        }) => {
            let src = before.block(source_id)?;
            Some(BlockOp::Split {
                block_id: target_id.clone(),
                at: *target_len,
                new_id: source_id.clone(),
                new_type: src.t.clone(),
                parent_id: String::new(),
                index: 0,
            })
        }
    }
}

pub(crate) fn snap_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn sync_edits_recursive(
    blocks: &[Block],
    edits: &mut BTreeMap<String, TextEdit>,
    live_ids: &mut BTreeSet<String>,
) {
    for blk in blocks {
        if is_text_editable_block(&blk.t) || (blk.t == "quote" && blk.kids.is_empty()) {
            live_ids.insert(blk.id.clone());
            let plain = blk.plain_text();
            match edits.get_mut(&blk.id) {
                Some(edit) => {
                    if edit.text != plain {
                        let was_focus = edit.focus;
                        let was_anchor = edit.anchor;
                        edit.text = plain;
                        edit.focus = snap_char_boundary(&edit.text, was_focus);
                        edit.anchor = snap_char_boundary(&edit.text, was_anchor);
                    }
                }
                None => {
                    edits.insert(blk.id.clone(), TextEdit::new(plain));
                }
            }
        }
        if !blk.kids.is_empty() {
            sync_edits_recursive(&blk.kids, edits, live_ids);
        }
    }
}

pub(crate) fn is_text_editable_block(t: &str) -> bool {
    matches!(
        t,
        "p" | "h1" | "h2" | "h3" | "li" | "todo" | "td" | "code" | "mermaid" | "raw_md" | "toggle"
    )
}

fn can_render_kids(t: &str) -> bool {
    matches!(
        t,
        "h1" | "h2" | "h3" | "quote" | "callout" | "toggle" | "ul" | "ol" | "li"
    )
}

fn is_joinable_text_block(t: &str) -> bool {
    matches!(t, "p" | "h1" | "h2" | "h3" | "li" | "todo")
}

fn diagrams_in(blocks: &[Block], found: &mut Vec<(String, String)>) {
    for block in blocks {
        if block.t == "mermaid" {
            found.push((block.id.clone(), block.plain_text()));
        }
        diagrams_in(&block.kids, found);
    }
}

fn blocks_have_chips(blocks: &[Block]) -> bool {
    for blk in blocks {
        for r in &blk.c {
            if r.marks
                .iter()
                .any(|m| matches!(m.tag.as_str(), "seed" | "doc" | "session" | "pr" | "crew"))
            {
                return true;
            }
        }
        if blocks_have_chips(&blk.kids) {
            return true;
        }
    }
    false
}

fn first_editable_block_id(blocks: &[Block]) -> Option<String> {
    for blk in blocks {
        if is_text_editable_block(&blk.t) || (blk.t == "quote" && blk.kids.is_empty()) {
            return Some(blk.id.clone());
        }
        if let Some(id) = first_editable_block_id(&blk.kids) {
            return Some(id);
        }
    }
    None
}

fn enclosing_table_id(blocks: &[Block], td_id: &str) -> Option<String> {
    for blk in blocks {
        if blk.t == "table"
            && blk
                .kids
                .iter()
                .any(|tr| tr.kids.iter().any(|td| td.id == td_id))
        {
            return Some(blk.id.clone());
        }
        if let Some(found) = enclosing_table_id(&blk.kids, td_id) {
            return Some(found);
        }
    }
    None
}

fn siblings_ref<'a>(blocks: &'a [Block], parent_id: &str) -> Option<&'a [Block]> {
    if parent_id.is_empty() {
        return Some(blocks);
    }
    for blk in blocks {
        if blk.id == parent_id {
            return Some(&blk.kids);
        }
        if let Some(found) = siblings_ref(&blk.kids, parent_id) {
            return Some(found);
        }
    }
    None
}

pub(crate) fn encode_table_cols(cols: &[TableColSpec]) -> (Value, Value) {
    let order = Value::Array(cols.iter().map(|c| Value::String(c.id.clone())).collect());
    let mut map = Map::new();
    for c in cols {
        map.insert(
            c.id.clone(),
            json!({
                "align": c.align,
                "w": round2(c.w),
            }),
        );
    }
    (order, Value::Object(map))
}

fn next_unique_col_id(cols: &[TableColSpec]) -> String {
    let used: BTreeSet<&str> = cols.iter().map(|c| c.id.as_str()).collect();
    let mut n = cols.len() + 1;
    loop {
        let cand = format!("c{n}");
        if !used.contains(cand.as_str()) {
            return cand;
        }
        n += 1;
    }
}

pub(crate) fn parse_table_cols(tbl: &Block) -> Vec<TableColSpec> {
    let mut cols = Vec::new();
    let col_map = tbl.attrs.get("cols").and_then(Value::as_object);
    let mut ordered_ids: Vec<String> = tbl
        .attrs
        .get("col_order")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    if ordered_ids.is_empty()
        && let Some(map) = col_map
    {
        ordered_ids = map.keys().cloned().collect();
    }
    if !ordered_ids.is_empty() {
        for id in ordered_ids {
            let meta = col_map.and_then(|m| m.get(&id));
            let w = meta
                .and_then(|v| v.get("w"))
                .and_then(Value::as_f64)
                .filter(|&w| w > 0.0)
                .unwrap_or(50.0);
            let align = meta
                .and_then(|v| v.get("align"))
                .and_then(Value::as_str)
                .unwrap_or("left")
                .to_owned();
            cols.push(TableColSpec { id, w, align });
        }
    } else if let Some(arr) = tbl.attrs.get("cols").and_then(Value::as_array) {
        for (i, v) in arr.iter().enumerate() {
            let id = v
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("c{}", i + 1));
            let w = v
                .get("w")
                .and_then(Value::as_f64)
                .filter(|&w| w > 0.0)
                .unwrap_or(50.0);
            let align = v
                .get("align")
                .and_then(Value::as_str)
                .unwrap_or("left")
                .to_owned();
            cols.push(TableColSpec { id, w, align });
        }
    }
    let max_cells = tbl.kids.iter().map(|tr| tr.kids.len()).max().unwrap_or(0);
    while cols.len() < max_cells {
        let id = next_unique_col_id(&cols);
        cols.push(TableColSpec {
            id,
            w: 50.0,
            align: "left".to_owned(),
        });
    }
    cols
}

pub(crate) fn parse_columns_widths(cols: &Block) -> Vec<f64> {
    let count = cols.kids.len().max(1);
    let mut widths: Vec<f64> = cols
        .attrs
        .get("widths")
        .or_else(|| cols.attrs.get("weights"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_f64().filter(|&w| w > 0.0).unwrap_or(50.0))
                .collect()
        })
        .unwrap_or_default();
    while widths.len() < count {
        widths.push(50.0);
    }
    widths.truncate(count);
    widths
}

pub(crate) fn filtered_slash_items(query: &str) -> Vec<SlashItem> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return SLASH_ITEMS.to_vec();
    }
    SLASH_ITEMS
        .iter()
        .copied()
        .filter(|item| {
            item.id.to_ascii_lowercase().contains(&q)
                || item.label.to_ascii_lowercase().contains(&q)
                || item.shorthand.contains(&q)
                || item.keywords.contains(&q)
        })
        .collect()
}

fn minimal_utf8_splice(old: &str, new: &str) -> (usize, usize, String) {
    let ob = old.as_bytes();
    let nb = new.as_bytes();
    let mut prefix = 0usize;
    let min_len = ob.len().min(nb.len());
    while prefix < min_len && ob[prefix] == nb[prefix] {
        prefix += 1;
    }
    while prefix > 0 && (!old.is_char_boundary(prefix) || !new.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let mut old_end = ob.len();
    let mut new_end = nb.len();
    while old_end > prefix && new_end > prefix && ob[old_end - 1] == nb[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    while old_end < ob.len() && !old.is_char_boundary(old_end) {
        old_end += 1;
    }
    while new_end < nb.len() && !new.is_char_boundary(new_end) {
        new_end += 1;
    }
    let del = old_end.saturating_sub(prefix);
    let ins = new[prefix..new_end].to_owned();
    (prefix, del, ins)
}

fn range_has_mark(runs: &[Run], start: usize, end: usize, tag: &str) -> bool {
    if start >= end {
        return false;
    }
    let mut pos = 0usize;
    let mut saw_any = false;
    for r in runs {
        let r_end = pos + r.text.len();
        if r_end > start && pos < end {
            saw_any = true;
            if !r.marks.iter().any(|m| m.tag == tag) {
                return false;
            }
        }
        pos = r_end;
    }
    saw_any
}

fn rekey_block(blk: &Block, used: &mut std::collections::HashSet<String>) -> Block {
    let prefix = if blk.t == "td" {
        "c"
    } else if blk.t == "tr" {
        "r"
    } else if blk.t == "col" {
        "col"
    } else {
        "b"
    };
    let mut n = used.len() + 1;
    let id = loop {
        let cand = format!("{prefix}_{n:02}");
        if used.insert(cand.clone()) {
            break cand;
        }
        n += 1;
    };
    let mut cloned = blk.clone();
    cloned.id = id;
    cloned.kids = blk.kids.iter().map(|k| rekey_block(k, used)).collect();
    cloned
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
