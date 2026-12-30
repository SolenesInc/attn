use crate::nested::deep;
use std::sync::LazyLock;

use regex::bytes::Regex;

use super::ast::{Alignment, Kind, NodeId};
use super::delimiter::{push_delimiter, scan_delimiter};
use super::parser::Context;
use super::text::{BlockReader, Segment};
use super::util::{find_email_index, indent_width, is_blank, is_punct, is_space};

pub(super) struct EscapedPipeCell {
    cell: NodeId,
    positions: Vec<isize>,
    transformed: bool,
}

fn is_table_delimiter(line: &[u8]) -> bool {
    indent_width(line, 0).0 <= 3
        && line
            .iter()
            .all(|&b| is_space(b) || matches!(b, b'-' | b'|' | b':'))
        && line.iter().any(|&b| b != b'-')
}

fn parse_delimiter_cell(cell: &[u8]) -> Option<Alignment> {
    let cell = cell.trim_ascii();
    let left = cell.starts_with(b":");
    let cell = cell.strip_prefix(b":").unwrap_or(cell);
    let right = cell.ends_with(b":");
    let cell = cell.strip_suffix(b":").unwrap_or(cell);
    if cell.is_empty() || cell.iter().any(|&b| b != b'-') {
        return None;
    }
    Some(match (left, right) {
        (true, true) => Alignment::Center,
        (true, false) => Alignment::Left,
        (false, true) => Alignment::Right,
        (false, false) => Alignment::None,
    })
}

fn parse_delimiter_row(line: &[u8]) -> Option<Vec<Alignment>> {
    if !is_table_delimiter(line) {
        return None;
    }
    let mut cells: Vec<&[u8]> = line.split(|&b| b == b'|').collect();
    if is_blank(cells[0]) {
        cells.remove(0);
    }
    if cells.last().is_some_and(|last| is_blank(last)) {
        cells.pop();
    }
    if cells.is_empty() {
        return None;
    }
    cells.into_iter().map(parse_delimiter_cell).collect()
}

pub(super) fn transform_table(node: NodeId, source: &[u8], pc: &mut Context) {
    let lines = pc.tree.lines(node).to_vec();
    for i in 1..lines.len() {
        let Some(alignments) = parse_delimiter_row(&lines[i].value(source)) else {
            continue;
        };
        let columns = alignments.len();
        let header = parse_row(lines[i - 1], columns, true, source, pc);
        if columns as isize != pc.tree.child_count(header) {
            return;
        }
        let table = pc.tree.add(Kind::Table { alignments });
        pc.tree.append_child(table, header);
        for &line in &lines[i + 1..] {
            let row = parse_row(line, columns, false, source, pc);
            pc.tree.append_child(table, row);
        }
        pc.tree.lines_mut(node).truncate(i - 1);
        let parent = pc.tree.parent(node).expect("paragraph is in the tree");
        pc.tree.insert_after(parent, node, table);
        match pc.tree.lines_mut(node).last_mut() {
            Some(last) => last.stop -= 1,
            None => pc.tree.remove_child(parent, node),
        }
        return;
    }
}

fn parse_row(
    segment: Segment,
    columns: usize,
    is_header: bool,
    source: &[u8],
    pc: &mut Context,
) -> NodeId {
    let segment = segment.trim_left_space(source).trim_right_space(source);
    let line = segment.value(source);
    let row = pc.tree.add(if is_header {
        Kind::TableHeader
    } else {
        Kind::TableRow
    });
    let mut pos = usize::from(line.starts_with(b"|"));
    let limit = line.len() - usize::from(line.ends_with(b"|"));
    let mut column = 0;
    while pos < limit {
        if column >= columns && !is_header {
            return row;
        }
        let cell = pc.tree.add(Kind::TableCell);
        let mut has_backtick = false;
        let mut escaped_pipes = Vec::new();
        let mut closure = pos;
        while closure < limit {
            has_backtick |= line[closure] == b'`';
            if line[closure] == b'|' {
                if closure == 0 || line[closure - 1] != b'\\' {
                    break;
                }
                if has_backtick {
                    escaped_pipes.push(segment.start + closure as isize - 1);
                }
            }
            closure += 1;
        }
        if !escaped_pipes.is_empty() {
            pc.escaped_pipes.push(EscapedPipeCell {
                cell,
                positions: escaped_pipes,
                transformed: false,
            });
        }
        let content = Segment::new(
            segment.start + pos as isize,
            segment.start + closure as isize,
        )
        .trim_left_space(source)
        .trim_right_space(source);
        pc.tree.lines_mut(cell).push(content);
        pc.tree.append_child(row, cell);
        pos = closure + 1;
        column += 1;
    }
    for _ in column..columns {
        let cell = pc.tree.add(Kind::TableCell);
        pc.tree.append_child(row, cell);
    }
    row
}

/// Go's internal/ask adds this to goldmark in place of its tables.
pub(super) fn split_cells(node: NodeId, source: &[u8], pc: &mut Context) {
    let lines = pc.tree.lines(node).to_vec();
    for i in 1..lines.len() {
        let columns = delimiter_columns(&lines[i].value(source));
        if columns == 0 {
            continue;
        }
        let mut cells = row_cells(lines[i - 1], source);
        if cells.len() != columns {
            return;
        }
        for &line in &lines[i + 1..] {
            cells.extend(row_cells(line, source).into_iter().take(columns));
        }
        let parent = pc.tree.parent(node).expect("paragraph is in the tree");
        let mut after = node;
        for cell in cells {
            let paragraph = pc.tree.add(Kind::Paragraph);
            pc.tree.lines_mut(paragraph).push(cell);
            pc.tree.insert_after(parent, after, paragraph);
            after = paragraph;
        }
        pc.tree.lines_mut(node).truncate(i - 1);
        if i == 1 {
            pc.tree.remove_child(parent, node);
        }
        return;
    }
}

/// None is 0, as a row that is no delimiter has.
fn delimiter_columns(line: &[u8]) -> usize {
    if indent_width(line, 0).0 > 3 {
        return 0;
    }
    let mut columns: Vec<&[u8]> = line.split(|&b| b == b'|').collect();
    if is_blank(columns[0]) {
        columns.remove(0);
    }
    if columns.last().is_some_and(|last| is_blank(last)) {
        columns.pop();
    }
    let is_delimiter = |column: &&[u8]| {
        let column = std::str::from_utf8(column).unwrap_or_default().trim();
        let dashes = column.strip_prefix(':').unwrap_or(column);
        let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
        !dashes.is_empty() && dashes.bytes().all(|b| b == b'-')
    };
    if columns.iter().all(is_delimiter) {
        columns.len()
    } else {
        0
    }
}

fn row_cells(line: Segment, source: &[u8]) -> Vec<Segment> {
    let line = line.trim_left_space(source).trim_right_space(source);
    let value = line.value(source);
    let (mut start, mut stop) = (0, value.len());
    if value.first() == Some(&b'|') {
        start = 1;
    }
    if stop > start && value[stop - 1] == b'|' && (stop < 2 || value[stop - 2] != b'\\') {
        stop -= 1;
    }
    let mut cells = Vec::new();
    let mut from = start;
    for i in start..=stop {
        if i == stop || value[i] == b'|' && (i == 0 || value[i - 1] != b'\\') {
            let cell = Segment::new(line.start + from as isize, line.start + i as isize);
            cells.push(cell.trim_left_space(source).trim_right_space(source));
            from = i + 1;
        }
    }
    cells
}

pub(super) fn split_escaped_pipes(pc: &mut Context) {
    let mut entries = std::mem::take(&mut pc.escaped_pipes);
    for i in 0..entries.len() {
        if entries[i].transformed {
            continue;
        }
        let mut spans = Vec::new();
        collect_code_spans(entries[i].cell, pc, &mut spans);
        for span in spans {
            let texts: Vec<NodeId> = pc.tree.children(span).collect();
            for text in texts {
                split_text(span, text, &mut entries, pc);
            }
        }
    }
}

fn collect_code_spans(node: NodeId, pc: &Context, spans: &mut Vec<NodeId>) {
    deep(|| {
        if matches!(pc.tree.kind(node), Kind::CodeSpan) {
            spans.push(node);
        }
        for child in pc.tree.children(node) {
            collect_code_spans(child, pc, spans);
        }
    })
}

fn split_text(span: NodeId, text: NodeId, entries: &mut [EscapedPipeCell], pc: &mut Context) {
    let Kind::Text(original) = pc.tree.kind(text) else {
        return;
    };
    let whole = original.segment;
    let (mut current, mut rest) = (text, whole);
    for entry in entries {
        for &pos in &entry.positions {
            if whole.start <= pos && pos < whole.stop {
                let before = pc.tree.add_text(rest.with_stop(pos), true);
                rest = rest.with_start(pos + 1);
                let after = pc.tree.add_text(rest, true);
                pc.tree.insert_after(span, current, before);
                pc.tree.insert_after(span, before, after);
                pc.tree.remove_child(span, current);
                current = after;
                entry.transformed = true;
            }
        }
    }
}

pub(super) fn parse_task_check_box(
    parent: NodeId,
    block: &mut BlockReader,
    pc: &mut Context,
) -> Option<NodeId> {
    let item = pc.tree.parent(parent)?;
    if pc.tree.first_child(item) != Some(parent)
        || pc.tree.first_child(parent).is_some()
        || !matches!(pc.tree.kind(item), Kind::ListItem { .. })
    {
        return None;
    }
    let (line, _) = block.peek_line()?;
    let [b'[', mark @ (b' ' | b'\t' | b'x' | b'X'), b']', rest @ ..] = &*line else {
        return None;
    };
    let spaces = rest.iter().take_while(|&&b| is_space(b)).count();
    block.advance(3 + spaces as isize);
    let checked = mark.eq_ignore_ascii_case(&b'x');
    Some(pc.tree.add(Kind::TaskCheckBox { checked }))
}

pub(super) fn parse_strikethrough(
    _: NodeId,
    block: &mut BlockReader,
    pc: &mut Context,
) -> Option<NodeId> {
    let before = block.preceding_character();
    let (line, segment) = block.peek_line()?;
    let delimiter = scan_delimiter(&line, before, segment);
    if delimiter.original_length > 2 || before == '~' {
        return None;
    }
    block.advance(delimiter.original_length);
    let node = pc.tree.add(Kind::Delimiter(delimiter));
    push_delimiter(pc, node);
    Some(node)
}

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r##"^(?-u)(?:http|https|ftp)://[-a-zA-Z0-9@:%._\+~\#=]{1,256}\.[a-z]+(?::\d+)?(?:[/\#?][-a-zA-Z0-9@:%_+.\~\#$!?\&/=\(\);,'">\^{}\[\]`]*)?"##)
        .expect("static URL regex literal is valid")
});
static WWW_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r##"^(?-u)www\.[-a-zA-Z0-9@:%._\+~\#=]{1,256}\.[a-z]+(?:[/\#?][-a-zA-Z0-9@:%_\+.\~\#!?\&/=\(\);,'">\^{}\[\]`]*)?"##)
        .expect("static www URL regex literal is valid")
});

fn find_link(line: &[u8]) -> Option<(usize, Option<&'static str>)> {
    if [&b"http:"[..], b"https:", b"ftp:"]
        .iter()
        .any(|scheme| line.starts_with(scheme))
        && let Some(found) = URL.find(line)
    {
        return Some((found.end(), None));
    }
    let protocol = line.starts_with(b"www.").then_some("http");
    if protocol.is_some()
        && let Some(found) = WWW_URL.find(line)
    {
        return Some((found.end(), protocol));
    }
    if line.first().is_some_and(|&b| is_punct(b)) {
        return None;
    }
    let mut stop = usize::try_from(find_email_index(line)).ok()?;
    let at = line.iter().position(|&b| b == b'@')?;
    if !line[at..stop - 1].contains(&b'.') {
        return None;
    }
    if line[stop - 1] == b'.' {
        stop -= 1;
    }
    if matches!(line.get(stop), Some(b'-' | b'_')) {
        return None;
    }
    Some((stop, protocol))
}

fn trim_link(line: &[u8], stop: usize) -> usize {
    let mut i = stop - 1;
    while i > 0
        && matches!(
            line[i],
            b'?' | b'!' | b'.' | b',' | b':' | b'*' | b'_' | b'~'
        )
    {
        i -= 1;
    }
    i += 1;
    let count = |byte| line[..i].iter().filter(|&&b| b == byte).count();
    match line[i - 1] {
        b')' => i - count(b')').saturating_sub(count(b'(')),
        b';' => {
            let name = line[..i - 1]
                .iter()
                .rev()
                .take_while(|b| b.is_ascii_alphanumeric())
                .count();
            let before = i - 1 - name;
            if name > 0 && before > 0 && line[before - 1] == b'&' {
                before - 1
            } else {
                i
            }
        }
        _ => i,
    }
}

pub(super) fn parse_linkify(
    parent: NodeId,
    block: &mut BlockReader,
    pc: &mut Context,
) -> Option<NodeId> {
    if pc.link_labels.is_some() {
        return None;
    }
    let (line, segment) = block.peek_line()?;
    let consumed = isize::from(matches!(line[0], b' ' | b'*' | b'_' | b'~' | b'('));
    let line = &line[consumed as usize..];
    let start = segment.start + consumed;
    let (stop, protocol) = find_link(line)?;
    if consumed != 0 {
        pc.tree
            .merge_or_append_text(parent, segment.with_stop(segment.start + 1));
    }
    let length = trim_link(line, stop) as isize;
    block.advance(consumed + length);
    Some(pc.tree.add(Kind::AutoLink {
        value: Segment::new(start, start + length),
        protocol,
    }))
}
