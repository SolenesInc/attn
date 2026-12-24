use super::ast::{Kind, NodeId};
use super::blocks::{is_thematic_break, matches_setext_heading_bar};
use super::parser::{CLOSE, CONTINUE, Context, HAS_CHILDREN, NO_CHILDREN};
use super::text::Reader;
use super::util::{indent_position, indent_width, is_blank};

struct ItemMatch {
    indent: isize,
    marker_end: usize,
    content: Option<(usize, usize)>,
    ordered: bool,
}

impl ItemMatch {
    fn is_empty(&self, line: &[u8]) -> bool {
        self.content
            .is_none_or(|(start, end)| is_blank(&line[start..end]))
    }
}

fn parse_list_item(line: &[u8]) -> Option<ItemMatch> {
    let indent = line.iter().take_while(|&&b| b == b' ').count();
    if indent > 3 {
        return None;
    }
    let mut i = indent;
    let ordered = match line.get(i)? {
        b'-' | b'*' | b'+' => {
            i += 1;
            false
        }
        _ => {
            let digits = line[i..].iter().take_while(|b| b.is_ascii_digit()).count();
            i += digits;
            if digits == 0 || digits > 9 || !matches!(line.get(i), Some(b'.' | b')')) {
                return None;
            }
            i += 1;
            true
        }
    };
    let marker_end = i;
    let content = match line.get(i) {
        None => None,
        Some(b'\n') => Some((i, line.len())),
        Some(_) if indent_width(&line[i..], 0).0 == 0 => return None,
        Some(_) => Some((i, line.len() - usize::from(line.ends_with(b"\n")))),
    };
    Some(ItemMatch {
        indent: indent as isize,
        marker_end,
        content,
        ordered,
    })
}

fn calc_list_offset(line: &[u8], item: &ItemMatch) -> isize {
    match item.content {
        Some((start, _)) if !is_blank(&line[start..]) => {
            let (offset, _) = indent_width(&line[start..], start as isize);
            if offset > 4 { 1 } else { offset }
        }
        _ => 1,
    }
}

fn last_offset(list: Option<NodeId>, pc: &Context) -> isize {
    match list
        .and_then(|list| pc.tree.last_child(list))
        .map(|item| pc.tree.kind(item))
    {
        Some(Kind::ListItem { offset }) => *offset,
        _ => 0,
    }
}

pub(super) fn open_list(
    parent: NodeId,
    reader: &mut Reader,
    pc: &mut Context,
) -> Option<(NodeId, u8)> {
    let last = pc.last_opened().map(|block| block.node);
    let in_list = last.is_some_and(|last| matches!(pc.tree.kind(last), Kind::List { .. }));
    if in_list || pc.skip_list_parser {
        pc.skip_list_parser = false;
        return None;
    }
    let (line, _) = reader.peek_line()?;
    let item = parse_list_item(&line)?;
    let start = if item.ordered {
        line[item.indent as usize..item.marker_end - 1]
            .iter()
            .fold(0, |number, digit| number * 10 + i64::from(digit - b'0'))
    } else {
        0
    };
    if last.is_some_and(|last| pc.tree.is_paragraph(last) && pc.tree.parent(last) == Some(parent))
        && ((item.ordered && start != 1) || item.is_empty(&line))
    {
        return None;
    }
    pc.empty_item_with_blank_lines = false;
    let node = pc.tree.add(Kind::List {
        marker: line[item.marker_end - 1],
        is_tight: true,
        start,
    });
    Some((node, HAS_CHILDREN))
}

fn last_item_is_empty(list: NodeId, pc: &Context) -> bool {
    let item = pc.tree.last_child(list).expect("an open list has an item");
    pc.tree.child_count(item) == 0
}

pub(super) fn continue_list(node: NodeId, reader: &mut Reader, pc: &mut Context) -> u8 {
    let Some((line, _)) = reader.peek_line() else {
        return CLOSE;
    };
    let last_is_empty = last_item_is_empty(node, pc);
    if is_blank(&line) {
        if last_is_empty {
            pc.empty_item_with_blank_lines = true;
        }
        return CONTINUE | HAS_CHILDREN;
    }
    let offset = last_offset(Some(node), pc);
    let (indent, _) = indent_width(&line, reader.line_offset());
    if indent < offset || last_is_empty {
        if indent < 4
            && let Some(item) = parse_list_item(&line)
            && item.indent - offset < 4
        {
            let from_marker = &line[item.marker_end - 1..];
            if !matches!(pc.tree.kind(node), Kind::List { marker, .. } if *marker == from_marker[0])
            {
                return CLOSE;
            }
            if is_thematic_break(from_marker, 0) {
                let is_heading = pc
                    .last_opened()
                    .is_some_and(|last| pc.tree.is_paragraph(last.node))
                    && matches_setext_heading_bar(from_marker) == Some(b'-');
                if !is_heading {
                    return CLOSE;
                }
            }
            return CONTINUE | HAS_CHILDREN;
        }
        if !last_is_empty {
            return CLOSE;
        }
    }
    if (last_is_empty && indent < offset) || pc.empty_item_with_blank_lines {
        return CLOSE;
    }
    CONTINUE | HAS_CHILDREN
}

pub(super) fn close_list(list: NodeId, pc: &mut Context) {
    let items: Vec<NodeId> = pc.tree.children(list).collect();
    let loose = items.iter().enumerate().any(|(i, &item)| {
        (i != 0 && pc.tree.has_blank_previous_lines(item))
            || pc
                .tree
                .children(item)
                .skip(1)
                .any(|child| pc.tree.has_blank_previous_lines(child))
    });
    if loose {
        if let Kind::List { is_tight, .. } = pc.tree.kind_mut(list) {
            *is_tight = false;
        }
        return;
    }
    for item in items {
        let children: Vec<NodeId> = pc.tree.children(item).collect();
        for child in children {
            if pc.tree.is_paragraph(child) {
                let lines = pc.tree.lines(child).to_vec();
                let text_block = pc.tree.add(Kind::TextBlock);
                *pc.tree.lines_mut(text_block) = lines;
                pc.tree.replace_child(item, child, text_block);
            }
        }
    }
}

pub(super) fn open_list_item(
    parent: NodeId,
    reader: &mut Reader,
    pc: &mut Context,
) -> Option<(NodeId, u8)> {
    if !matches!(pc.tree.kind(parent), Kind::List { .. }) {
        return None;
    }
    let offset = last_offset(Some(parent), pc);
    let (line, _) = reader.peek_line()?;
    let item = parse_list_item(&line)?;
    if item.indent - offset > 3 {
        return None;
    }
    pc.empty_item_with_blank_lines = false;
    let item_offset = calc_list_offset(&line, &item);
    let node = pc.tree.add(Kind::ListItem {
        offset: item.marker_end as isize + item_offset,
    });
    let Some((start, _)) = item.content.filter(|_| !item.is_empty(&line)) else {
        return Some((node, NO_CHILDREN));
    };
    let (pos, padding) = indent_position(&line[start..], start as isize, item_offset);
    reader.advance_and_set_padding(item.marker_end as isize + pos, padding);
    Some((node, HAS_CHILDREN))
}

pub(super) fn continue_list_item(node: NodeId, reader: &mut Reader, pc: &mut Context) -> u8 {
    let Some((line, _)) = reader.peek_line() else {
        return CLOSE;
    };
    if is_blank(&line) {
        reader.advance_to_eol();
        return CONTINUE | HAS_CHILDREN;
    }
    let offset = last_offset(pc.tree.parent(node), pc);
    let is_empty = pc.tree.child_count(node) == 0 && pc.empty_item_with_blank_lines;
    let (indent, _) = indent_width(&line, reader.line_offset());
    if (is_empty || indent < offset) && indent < 4 {
        if parse_list_item(&line).is_some() {
            pc.skip_list_parser = true;
            return CLOSE;
        }
        if !is_empty {
            return CLOSE;
        }
    }
    let (pos, padding) = indent_position(&line, reader.line_offset(), offset);
    reader.advance_and_set_padding(pos, padding);
    CONTINUE | HAS_CHILDREN
}
