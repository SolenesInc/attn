use crate::nested::deep;
use std::collections::HashMap;

use super::ast::{Kind, NodeId, Text, Tree};
use super::blocks::BlockParser;
use super::delimiter::{LastDelimiterBeforeLink, process_delimiters};
use super::gfm::{EscapedPipeCell, split_cells, split_escaped_pipes, transform_table};
use super::inlines;
use super::link_ref::transform_link_references;
use super::text::{BlockReader, Reader};
use super::util::{indent_width, is_blank, is_punct, is_space};

pub(super) const CONTINUE: u8 = 1;
pub(super) const CLOSE: u8 = 0;
pub(super) const HAS_CHILDREN: u8 = 2;
pub(super) const NO_CHILDREN: u8 = 0;
pub(super) const REQUIRE_PARAGRAPH: u8 = 4;

#[derive(Clone, Copy)]
pub(super) struct OpenedBlock {
    pub(super) node: NodeId,
    pub(super) parser: BlockParser,
}

pub(super) struct Fence {
    pub(super) char: u8,
    pub(super) indent: isize,
    pub(super) length: isize,
    pub(super) node: NodeId,
}

/// What the parser reads beside CommonMark.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Dialect {
    #[default]
    Gfm,
    /// Each cell of a table becomes a paragraph after the one that held the table.
    CellParagraphs,
}

#[derive(Default)]
pub(super) struct Context {
    pub(super) dialect: Dialect,
    pub(super) tree: Tree,
    pub(super) references: HashMap<Vec<u8>, Vec<u8>>,
    pub(super) block_offset: isize,
    pub(super) first_delimiter: Option<NodeId>,
    pub(super) last_delimiter: Option<NodeId>,
    pub(super) opened: Vec<OpenedBlock>,
    pub(super) skip_list_parser: bool,
    pub(super) empty_item_with_blank_lines: bool,
    pub(super) fence: Option<Fence>,
    pub(super) temporary_paragraph: Option<NodeId>,
    pub(super) link_labels: Option<NodeId>,
    pub(super) link_bottoms: Vec<LastDelimiterBeforeLink>,
    pub(super) escaped_pipes: Vec<EscapedPipeCell>,
}

impl Context {
    pub(super) fn last_opened(&self) -> Option<OpenedBlock> {
        self.opened.last().copied()
    }

    pub(super) fn add_reference(&mut self, label: &[u8], destination: Vec<u8>) {
        self.references
            .entry(super::util::to_link_reference(label))
            .or_insert(destination);
    }
}

pub struct Document {
    pub tree: Tree,
    pub root: NodeId,
}

pub(crate) fn parse(source: &[u8]) -> Document {
    parse_as(Dialect::Gfm, source)
}

/// CommonMark without what GitHub adds, but for the cells of a table: each is a paragraph of its own, so that no code span
/// or link runs from one cell into the next.
pub fn parse_with_cell_paragraphs(source: &str) -> Document {
    parse_as(Dialect::CellParagraphs, source.as_bytes())
}

fn parse_as(dialect: Dialect, source: &[u8]) -> Document {
    let mut pc = Context {
        dialect,
        block_offset: -1,
        ..Context::default()
    };
    let root = pc.tree.add(Kind::Document);
    let mut reader = Reader::new(source);
    parse_blocks(root, &mut reader, &mut pc);
    walk_block(source, root, &mut pc);
    split_escaped_pipes(&mut pc);
    Document {
        tree: pc.tree,
        root,
    }
}

fn transform_paragraph(node: NodeId, source: &[u8], pc: &mut Context) -> bool {
    transform_link_references(node, source, pc);
    if pc.tree.parent(node).is_none() {
        return true;
    }
    match pc.dialect {
        Dialect::Gfm => transform_table(node, source, pc),
        Dialect::CellParagraphs => split_cells(node, source, pc),
    }
    pc.tree.parent(node).is_none()
}

fn close_blocks(from: isize, to: isize, reader: &mut Reader, pc: &mut Context) {
    for i in (to..=from).rev() {
        let block = pc.opened[i as usize];
        if pc.tree.is_paragraph(block.node) && pc.tree.parent(block.node).is_some() {
            transform_paragraph(block.node, reader.source, pc);
        }
        if pc.tree.parent(block.node).is_some() {
            block.parser.close(block.node, reader, pc);
        }
    }
    pc.opened.drain(to as usize..(from + 1) as usize);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BlockOpenResult {
    ParagraphContinuation,
    NewBlocksOpened,
    NoBlocksOpened,
}

fn open_blocks(
    mut parent: NodeId,
    blank_line: bool,
    reader: &mut Reader,
    pc: &mut Context,
) -> BlockOpenResult {
    let mut result = BlockOpenResult::NoBlocksOpened;
    let mut last_block = pc.last_opened();
    let mut continuable = last_block.is_some_and(|block| pc.tree.is_paragraph(block.node));
    'retry: loop {
        let peeked = reader.peek_line();
        let line = peeked.as_ref().map_or(&[][..], |(line, _)| line);
        let (width, pos) = indent_width(line, reader.line_offset());
        pc.block_offset = if width >= line.len() as isize {
            -1
        } else {
            pos
        };
        if line.is_empty() || line[0] == b'\n' {
            break;
        }
        for &parser in BlockParser::for_trigger(line.get(pos as usize).copied()) {
            if continuable
                && result == BlockOpenResult::NoBlocksOpened
                && !parser.can_interrupt_paragraph()
            {
                continue;
            }
            if width > 3 && !parser.can_accept_indented_line() {
                continue;
            }
            last_block = pc.last_opened();
            let last = last_block.map(|block| block.node);
            let Some((node, state)) = parser.open(parent, reader, pc) else {
                continue;
            };
            if state & REQUIRE_PARAGRAPH != 0
                && let Some(block) = last_block
                && last == pc.tree.last_child(parent)
            {
                block.parser.close(block.node, reader, pc);
                pc.opened.pop();
                if transform_paragraph(block.node, reader.source, pc) {
                    continuable = false;
                    continue 'retry;
                }
            }
            pc.tree.set_blank_previous_lines(node, blank_line);
            if last.is_some_and(|last| pc.tree.parent(last).is_none()) {
                let last_pos = pc.opened.len() as isize - 1;
                close_blocks(last_pos, last_pos, reader, pc);
            }
            pc.tree.append_child(parent, node);
            result = BlockOpenResult::NewBlocksOpened;
            pc.opened.push(OpenedBlock { node, parser });
            if state & HAS_CHILDREN != 0 {
                parent = node;
                continue 'retry;
            }
            break;
        }
        break;
    }
    if result == BlockOpenResult::NoBlocksOpened
        && continuable
        && let Some(block) = last_block
        && block.parser.continue_block(block.node, reader, pc) & CONTINUE != 0
    {
        return BlockOpenResult::ParagraphContinuation;
    }
    result
}

struct LineStat {
    line_num: isize,
    level: isize,
    is_blank: bool,
}

fn is_blank_line(line_num: isize, level: isize, stats: &[LineStat]) -> bool {
    if stats.is_empty() {
        return true;
    }
    let end = (stats.len() as isize - level).max(0) as usize;
    for stat in stats[..end].iter().rev() {
        if stat.line_num == line_num && stat.level <= level {
            return stat.is_blank;
        }
        if stat.line_num < line_num {
            break;
        }
    }
    false
}

fn parse_blocks(parent: NodeId, reader: &mut Reader, pc: &mut Context) {
    let mut blank_lines: Vec<LineStat> = Vec::new();
    loop {
        if !reader.skip_blank_lines() {
            return;
        }
        if open_blocks(parent, true, reader, pc) != BlockOpenResult::NewBlocksOpened {
            return;
        }
        reader.advance_line();
        blank_lines.clear();
        while !pc.opened.is_empty() {
            let last_index = pc.opened.len() as isize - 1;
            for i in 0..=last_index {
                let block = pc.opened[i as usize];
                let Some((line, _)) = reader.peek_line() else {
                    close_blocks(last_index, 0, reader, pc);
                    reader.advance_line();
                    return;
                };
                let (line_num, _) = reader.position();
                blank_lines.push(LineStat {
                    line_num,
                    level: i,
                    is_blank: is_blank(&line),
                });
                if !pc.tree.is_paragraph(block.node) {
                    let state = block.parser.continue_block(block.node, reader, pc);
                    if state & CONTINUE != 0 {
                        if state & HAS_CHILDREN != 0 && i == last_index {
                            let blank = is_blank_line(line_num - 1, i + 1, &blank_lines);
                            open_blocks(block.node, blank, reader, pc);
                            break;
                        }
                        continue;
                    }
                }
                let blank = is_blank_line(line_num - 1, i, &blank_lines);
                let this_parent = if i == 0 {
                    parent
                } else {
                    pc.opened[i as usize - 1].node
                };
                let last_node = pc.opened[last_index as usize].node;
                if open_blocks(this_parent, blank, reader, pc)
                    != BlockOpenResult::ParagraphContinuation
                {
                    let replaced = pc.opened[last_index as usize].node != last_node;
                    close_blocks(last_index - isize::from(replaced), i, reader, pc);
                }
                break;
            }
            reader.advance_line();
        }
    }
}

fn walk_block(source: &[u8], block: NodeId, pc: &mut Context) {
    deep(|| {
        let mut child = pc.tree.first_child(block);
        while let Some(node) = child {
            walk_block(source, node, pc);
            child = pc.tree.next_sibling(node);
        }
        parse_block(source, block, pc);
    })
}

struct LineBreak {
    length: usize,
    hard: bool,
    visible: bool,
    soft: bool,
}

fn line_break(line: &[u8]) -> LineBreak {
    let found = |cut: usize, hard, visible, soft| LineBreak {
        length: line.len() - cut,
        hard,
        visible,
        soft,
    };
    match line {
        [b'\\', b'\n'] => found(2, true, true, false),
        [.., before, b'\\', b'\n'] if *before != b'\\' => found(2, true, true, false),
        [b'\\', b'\r', b'\n'] => found(3, true, true, false),
        [.., before, b'\\', b'\r', b'\n'] if *before != b'\\' => found(3, true, true, false),
        [.., b' ', b' ', b'\n'] => found(3, true, false, false),
        [.., b' ', b' ', b'\r', b'\n'] => found(4, true, false, false),
        [.., b'\n'] => found(0, false, false, true),
        _ => found(0, false, false, false),
    }
}

fn parse_block(source: &[u8], parent: NodeId, pc: &mut Context) {
    if matches!(
        pc.tree.kind(parent),
        Kind::CodeBlock
            | Kind::FencedCodeBlock { .. }
            | Kind::HtmlBlock { .. }
            | Kind::LinkReferenceDefinition
    ) {
        return;
    }
    let mut escaped = false;
    let mut block = BlockReader::new(source, pc.tree.lines(parent).to_vec());
    'line: while let Some((line, _)) = block.peek_line() {
        let line_break = line_break(&line);
        let (line_num, mut start) = block.position();
        let mut n = 0;
        for (i, &c) in line[..line_break.length].iter().enumerate() {
            if c == b'\n' {
                break;
            }
            let space = is_space(c) && c != b'\r';
            let punct = is_punct(c);
            if (punct && !escaped) || space || i == 0 {
                let trigger = if space || !punct { b' ' } else { c };
                let parsers = inlines::for_trigger(pc.dialect, trigger);
                if !parsers.is_empty() {
                    block.advance(n);
                    n = 0;
                    let (saved_line, saved) = block.position();
                    if i != 0 {
                        pc.tree.merge_or_append_text(parent, start.between(saved));
                        start = saved;
                    }
                    for parser in parsers {
                        if let Some(inline) = parser(parent, &mut block, pc) {
                            pc.tree.append_child(parent, inline);
                            continue 'line;
                        }
                        block.set_position(saved_line, saved);
                    }
                }
            }
            escaped = !escaped && c == b'\\';
            n += 1;
        }
        if n != 0 {
            block.advance(n);
        }
        let (current_line, current) = block.position();
        if line_num != current_line {
            continue;
        }
        let rest = start.between(current);
        let segment = if line_break.hard && line_break.visible {
            rest
        } else {
            rest.trim_right_space(source)
        };
        let text = pc.tree.add(Kind::Text(Text {
            segment,
            soft_line_break: line_break.soft,
            hard_line_break: line_break.hard,
            raw: false,
        }));
        pc.tree.append_child(parent, text);
        block.advance_line();
    }
    process_delimiters(None, pc);
    super::link::close_block(pc);
}
