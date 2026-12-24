use super::ast::{Kind, NodeId};
use super::parser::{
    CLOSE, CONTINUE, Context, Fence, HAS_CHILDREN, NO_CHILDREN, REQUIRE_PARAGRAPH,
};
use super::text::{Reader, Segment};
use super::util::{
    first_non_space_position, indent_position, indent_position_padding, indent_width, is_blank,
    is_space, tab_width, trim_left_length, trim_left_space_length, trim_right_space_length,
};
use super::{html_block, list};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BlockParser {
    SetextHeading,
    ThematicBreak,
    List,
    ListItem,
    CodeBlock,
    AtxHeading,
    FencedCodeBlock,
    Blockquote,
    HtmlBlock,
    Paragraph,
}

use BlockParser::*;

impl BlockParser {
    pub(super) fn for_trigger(trigger: Option<u8>) -> &'static [BlockParser] {
        match trigger {
            Some(b'-') => &[
                SetextHeading,
                ThematicBreak,
                List,
                ListItem,
                CodeBlock,
                Paragraph,
            ],
            Some(b'=') => &[SetextHeading, CodeBlock, Paragraph],
            Some(b'*') => &[ThematicBreak, List, ListItem, CodeBlock, Paragraph],
            Some(b'_') => &[ThematicBreak, CodeBlock, Paragraph],
            Some(b'+' | b'0'..=b'9') => &[List, ListItem, CodeBlock, Paragraph],
            Some(b'#') => &[AtxHeading, CodeBlock, Paragraph],
            Some(b'~' | b'`') => &[FencedCodeBlock, CodeBlock, Paragraph],
            Some(b'>') => &[Blockquote, CodeBlock, Paragraph],
            Some(b'<') => &[HtmlBlock, CodeBlock, Paragraph],
            _ => &[CodeBlock, Paragraph],
        }
    }

    pub(super) fn can_interrupt_paragraph(self) -> bool {
        !matches!(self, CodeBlock | Paragraph)
    }

    pub(super) fn can_accept_indented_line(self) -> bool {
        self == CodeBlock
    }

    pub(super) fn open(
        self,
        parent: NodeId,
        reader: &mut Reader,
        pc: &mut Context,
    ) -> Option<(NodeId, u8)> {
        match self {
            SetextHeading => open_setext_heading(parent, reader, pc),
            ThematicBreak => open_thematic_break(reader, pc),
            List => list::open_list(parent, reader, pc),
            ListItem => list::open_list_item(parent, reader, pc),
            CodeBlock => open_code_block(reader, pc),
            AtxHeading => open_atx_heading(reader, pc),
            FencedCodeBlock => open_fenced_code_block(reader, pc),
            Blockquote => {
                process_blockquote(reader).then(|| (pc.tree.add(Kind::Blockquote), HAS_CHILDREN))
            }
            HtmlBlock => html_block::open(reader, pc),
            Paragraph => open_paragraph(reader, pc),
        }
    }

    pub(super) fn continue_block(self, node: NodeId, reader: &mut Reader, pc: &mut Context) -> u8 {
        match self {
            SetextHeading | ThematicBreak | AtxHeading => CLOSE,
            List => list::continue_list(node, reader, pc),
            ListItem => list::continue_list_item(node, reader, pc),
            CodeBlock => continue_code_block(node, reader, pc),
            FencedCodeBlock => continue_fenced_code_block(node, reader, pc),
            Blockquote if process_blockquote(reader) => CONTINUE | HAS_CHILDREN,
            Blockquote => CLOSE,
            HtmlBlock => html_block::continue_block(node, reader, pc),
            Paragraph => continue_paragraph(node, reader, pc),
        }
    }

    pub(super) fn close(self, node: NodeId, reader: &mut Reader, pc: &mut Context) {
        match self {
            SetextHeading => close_setext_heading(node, reader, pc),
            List => list::close_list(node, pc),
            CodeBlock => close_code_block(node, reader, pc),
            FencedCodeBlock => {
                if pc.fence.as_ref().is_some_and(|fence| fence.node == node) {
                    pc.fence = None;
                }
            }
            Paragraph => close_paragraph(node, reader, pc),
            ThematicBreak | ListItem | AtxHeading | Blockquote | HtmlBlock => {}
        }
    }
}

pub(super) fn matches_setext_heading_bar(line: &[u8]) -> Option<u8> {
    let space = trim_left_length(line, b' ');
    if space > 3 {
        return None;
    }
    let bar = &line[space as usize..];
    let mut marker = b'=';
    let mut length = trim_left_length(bar, marker);
    if length == 0 {
        marker = b'-';
        length = trim_left_length(bar, marker);
    }
    let end = bar.len() as isize - trim_right_space_length(bar);
    (length > 0 && length == end).then_some(marker)
}

fn open_setext_heading(
    parent: NodeId,
    reader: &mut Reader,
    pc: &mut Context,
) -> Option<(NodeId, u8)> {
    let last = pc.last_opened()?.node;
    if !pc.tree.is_paragraph(last) || pc.tree.parent(last) != Some(parent) {
        return None;
    }
    let (line, segment) = reader.peek_line()?;
    let level = if matches_setext_heading_bar(&line)? == b'-' {
        2
    } else {
        1
    };
    let node = pc.tree.add(Kind::Heading { level });
    pc.tree.lines_mut(node).push(segment);
    pc.temporary_paragraph = Some(last);
    Some((node, NO_CHILDREN | REQUIRE_PARAGRAPH))
}

fn close_setext_heading(heading: NodeId, reader: &mut Reader, pc: &mut Context) {
    let segment = pc.tree.lines(heading)[0];
    pc.tree.lines_mut(heading).clear();
    let paragraph = pc
        .temporary_paragraph
        .take()
        .expect("a heading keeps its paragraph");
    let parent = pc.tree.parent(heading).expect("heading is in the tree");
    if pc.tree.lines(paragraph).is_empty() {
        let segment = segment.trim_left_space(reader.source);
        match pc.tree.next_sibling(heading) {
            Some(next) if pc.tree.is_paragraph(next) => pc.tree.lines_mut(next).insert(0, segment),
            _ => {
                let paragraph = pc.tree.add(Kind::Paragraph);
                pc.tree.lines_mut(paragraph).push(segment);
                pc.tree.insert_after(parent, heading, paragraph);
            }
        }
        pc.tree.remove_child(parent, heading);
        return;
    }
    let lines = pc.tree.lines(paragraph).to_vec();
    *pc.tree.lines_mut(heading) = lines;
    let blank = pc.tree.has_blank_previous_lines(paragraph);
    pc.tree.set_blank_previous_lines(heading, blank);
    if let Some(parent) = pc.tree.parent(paragraph) {
        pc.tree.remove_child(parent, paragraph);
    }
}

pub(super) fn is_thematic_break(line: &[u8], offset: isize) -> bool {
    let (width, pos) = indent_width(line, offset);
    if width > 3 {
        return false;
    }
    let mut marks = line[pos as usize..].iter().filter(|&&b| !is_space(b));
    let Some(mark) = marks
        .next()
        .filter(|mark| matches!(mark, b'*' | b'-' | b'_'))
    else {
        return false;
    };
    let mut count = 1;
    for byte in marks {
        if byte != mark {
            return false;
        }
        count += 1;
    }
    count > 2
}

fn open_thematic_break(reader: &mut Reader, pc: &mut Context) -> Option<(NodeId, u8)> {
    let (line, _) = reader.peek_line()?;
    if !is_thematic_break(&line, reader.line_offset()) {
        return None;
    }
    reader.advance_to_eol();
    Some((pc.tree.add(Kind::ThematicBreak), NO_CHILDREN))
}

fn code_line(reader: &mut Reader) -> Option<Segment> {
    let (line, _) = reader.peek_line()?;
    let (pos, padding) = indent_position(&line, reader.line_offset(), 4);
    if pos < 0 {
        return None;
    }
    reader.advance_and_set_padding(pos, padding);
    let (_, mut segment) = reader.peek_line()?;
    if segment.padding != 0 {
        preserve_leading_tab(&mut segment, reader, 0);
    }
    segment.force_newline = true;
    reader.advance_to_eol();
    Some(segment)
}

fn open_code_block(reader: &mut Reader, pc: &mut Context) -> Option<(NodeId, u8)> {
    if is_blank(&reader.peek_line()?.0) {
        return None;
    }
    let segment = code_line(reader)?;
    let node = pc.tree.add(Kind::CodeBlock);
    pc.tree.lines_mut(node).push(segment);
    Some((node, NO_CHILDREN))
}

fn continue_code_block(node: NodeId, reader: &mut Reader, pc: &mut Context) -> u8 {
    let Some((line, segment)) = reader.peek_line() else {
        return CLOSE;
    };
    if is_blank(&line) {
        let kept = segment.trim_left_space_width(4, reader.source);
        pc.tree.lines_mut(node).push(kept);
        return CONTINUE;
    }
    let Some(segment) = code_line(reader) else {
        return CLOSE;
    };
    pc.tree.lines_mut(node).push(segment);
    CONTINUE
}

fn close_code_block(node: NodeId, reader: &mut Reader, pc: &mut Context) {
    let lines = pc.tree.lines_mut(node);
    while lines
        .last()
        .is_some_and(|last| is_blank(&last.value(reader.source)))
    {
        lines.pop();
    }
}

fn preserve_leading_tab(segment: &mut Segment, reader: &mut Reader, indent: isize) {
    let offset_with_padding = reader.line_offset() + indent;
    let (line, pos) = reader.position();
    reader.set_position(line, Segment::new(pos.start - 1, pos.stop));
    if offset_with_padding == reader.line_offset() {
        segment.padding = 0;
        segment.start -= 1;
    }
    reader.set_position(line, pos);
}

fn open_atx_heading(reader: &mut Reader, pc: &mut Context) -> Option<(NodeId, u8)> {
    let (line, segment) = reader.peek_line()?;
    let pos = usize::try_from(pc.block_offset).ok()?;
    let level = trim_left_length(&line[pos..], b'#');
    if level == 0 || level > 6 {
        return None;
    }
    let after = pos + level as usize;
    if after == line.len() {
        return Some((pc.tree.add(Kind::Heading { level }), NO_CHILDREN));
    }
    let space = trim_left_space_length(&line[after..]) as usize;
    if space == 0 {
        return None;
    }
    let start = (after + space).min(line.len() - 1);
    let mut content = Segment::new(
        segment.start + start as isize - segment.padding,
        segment.start + line.len() as isize - segment.padding,
    )
    .trim_right_space(reader.source);
    let node = pc.tree.add(Kind::Heading { level });
    let heading = Some((node, NO_CHILDREN));
    if content.is_empty() {
        reader.advance_to_eol();
        return heading;
    }
    let text = content.value(reader.source);
    let mut stop = text.len();
    let mut i = stop - 1;
    while text[i] == b'#' && i > 0 {
        i -= 1;
    }
    if i == 0 && text[0] == b'#' {
        reader.advance_to_eol();
        return heading;
    }
    if i != stop - 1 && is_space(text[i]) {
        stop = i - trim_right_space_length(&text[..i]) as usize;
    }
    content.stop = content.start + stop as isize;
    pc.tree.lines_mut(node).push(content);
    reader.advance_to_eol();
    heading
}

fn open_fenced_code_block(reader: &mut Reader, pc: &mut Context) -> Option<(NodeId, u8)> {
    let (line, segment) = reader.peek_line()?;
    let pos = usize::try_from(pc.block_offset).ok()?;
    let char = line[pos];
    if !matches!(char, b'`' | b'~') {
        return None;
    }
    let length = trim_left_length(&line[pos..], char);
    if length < 3 {
        return None;
    }
    let after = pos + length as usize;
    let mut info = None;
    if after + 1 < line.len() {
        let rest = &line[after..];
        let left = trim_left_space_length(rest);
        let right = trim_right_space_length(rest);
        if left < rest.len() as isize - right {
            if char == b'`' && rest.contains(&b'`') {
                return None;
            }
            let start = segment.start - segment.padding + after as isize + left;
            let stop = segment.stop - right;
            info = (start != stop).then(|| Segment::new(start, stop));
        }
    }
    let node = pc.tree.add(Kind::FencedCodeBlock { info });
    pc.fence = Some(Fence {
        char,
        indent: pos as isize,
        length,
        node,
    });
    Some((node, NO_CHILDREN))
}

fn continue_fenced_code_block(node: NodeId, reader: &mut Reader, pc: &mut Context) -> u8 {
    let Some((line, segment)) = reader.peek_line() else {
        return CLOSE;
    };
    let fence = pc.fence.as_ref().expect("an open fence keeps its data");
    let (width, pos) = indent_width(&line, reader.line_offset());
    if width < 4 {
        let rest = &line[pos as usize..];
        let length = trim_left_length(rest, fence.char);
        if length >= fence.length && is_blank(&rest[length as usize..]) {
            reader.advance_to_eol();
            return CLOSE;
        }
    }
    let (mut pos, mut padding) =
        indent_position_padding(&line, reader.line_offset(), segment.padding, fence.indent);
    if pos < 0 {
        pos = first_non_space_position(&line).max(0) - segment.padding;
        padding = 0;
    }
    let mut kept = Segment::with_padding(segment.start + pos, segment.stop, padding);
    if padding != 0 {
        preserve_leading_tab(&mut kept, reader, fence.indent);
    }
    kept.force_newline = true;
    pc.tree.lines_mut(node).push(kept);
    reader.advance_to_eol();
    CONTINUE
}

fn process_blockquote(reader: &mut Reader) -> bool {
    let Some((line, _)) = reader.peek_line() else {
        return false;
    };
    let (width, pos) = indent_width(&line, reader.line_offset());
    if width > 3 || line.get(pos as usize) != Some(&b'>') {
        return false;
    }
    let pos = pos + 1;
    reader.advance(pos);
    match line.get(pos as usize) {
        Some(b' ') => reader.advance_and_set_padding(1, 0),
        Some(b'\t') => {
            let padding = tab_width(reader.line_offset()) - 1;
            reader.advance_and_set_padding(1, padding);
        }
        _ => {}
    }
    true
}

fn open_paragraph(reader: &mut Reader, pc: &mut Context) -> Option<(NodeId, u8)> {
    let (line, segment) = reader.peek_line()?;
    if is_blank(&line) {
        return None;
    }
    let node = pc.tree.add(Kind::Paragraph);
    pc.tree.lines_mut(node).push(segment);
    reader.advance_to_eol();
    Some((node, NO_CHILDREN))
}

fn continue_paragraph(node: NodeId, reader: &mut Reader, pc: &mut Context) -> u8 {
    let Some((line, segment)) = reader.peek_line() else {
        return CLOSE;
    };
    if is_blank(&line) {
        return CLOSE;
    }
    pc.tree.lines_mut(node).push(segment);
    reader.advance_to_eol();
    CONTINUE
}

fn close_paragraph(node: NodeId, reader: &mut Reader, pc: &mut Context) {
    let lines = pc.tree.lines_mut(node);
    for line in lines.iter_mut() {
        *line = line.trim_left_space(reader.source);
    }
    match lines.last_mut() {
        Some(last) => *last = last.trim_right_space(reader.source),
        None => {
            if let Some(parent) = pc.tree.parent(node) {
                pc.tree.remove_child(parent, node);
            }
        }
    }
}
