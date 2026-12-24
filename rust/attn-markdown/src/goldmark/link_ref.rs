use super::ast::{Kind, NodeId};
use super::link::{parse_link_destination, title_closer};
use super::parser::Context;
use super::text::{BlockReader, Segment};
use super::util::{indent_width, is_blank};

struct Definition {
    first_segment: Segment,
    start: usize,
    end: usize,
}

pub(super) fn transform_link_references(node: NodeId, source: &[u8], pc: &mut Context) {
    let lines = pc.tree.lines(node).to_vec();
    let mut block = BlockReader::new(source, lines.clone());
    let mut removes = Vec::new();
    let parent = pc.tree.parent(node).expect("paragraph is in the tree");
    while let Some(definition) = parse_definition(&mut block, pc) {
        let Definition {
            first_segment,
            start,
            end,
        } = definition;
        let reference = pc.tree.add(Kind::LinkReferenceDefinition);
        if start == 0 {
            let blank = pc.tree.has_blank_previous_lines(node);
            pc.tree.set_blank_previous_lines(reference, blank);
        }
        pc.tree.insert_before(parent, Some(node), reference);
        let kept = pc.tree.lines_mut(reference);
        kept.push(first_segment);
        kept.extend(lines.iter().take(end).skip(start + 1));
        if let Some(last) = kept.last_mut() {
            *last = last.trim_right_space(source);
        }
        removes.push((start, if start == end { end + 1 } else { end }));
    }
    if removes.is_empty() {
        return;
    }
    let lines = pc.tree.lines_mut(node);
    let mut offset = 0;
    for (start, end) in removes {
        if lines.is_empty() {
            break;
        }
        lines.drain(start - offset..end - offset);
        offset = end;
    }
    if lines.is_empty() {
        pc.tree.remove_child(parent, node);
    }
}

fn parse_definition(block: &mut BlockReader, pc: &mut Context) -> Option<Definition> {
    block.skip_spaces();
    let (line, first_segment) = block.peek_line()?;
    let start = block.position().0 as usize;
    let (width, mut pos) = indent_width(&line, 0);
    if width > 3 {
        return None;
    }
    if width != 0 {
        pos += 1;
    }
    if line[pos as usize] != b'[' {
        return None;
    }
    block.advance(pos + 1);
    let segments = block.find_closure(b'[', b']')?;
    let label = block.values(&segments);
    if is_blank(&label) || block.peek() != b':' {
        return None;
    }
    block.advance(1);
    block.skip_spaces();
    let destination = parse_link_destination(block)?;
    let ends_line = |block: &BlockReader| block.peek_line().is_none_or(|(line, _)| is_blank(&line));
    let is_new_line = ends_line(block);
    let end = block.position().0 as usize;
    let mut define = |end: usize| {
        pc.add_reference(&label, destination.clone());
        Some(Definition {
            first_segment,
            start,
            end,
        })
    };
    let spaces = block.skip_spaces();
    let opener = block.peek();
    let Some(closer) = title_closer(opener) else {
        return if is_new_line { define(end + 1) } else { None };
    };
    if spaces == 0 {
        return None;
    }
    block.advance(1);
    if block.find_closure(opener, closer).is_none() {
        if !is_new_line {
            return None;
        }
        block.advance_line();
        return define(end + 1);
    }
    if !ends_line(block) {
        return if is_new_line { define(end) } else { None };
    }
    define(block.position().0 as usize + 1)
}
