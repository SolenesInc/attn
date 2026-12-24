use super::ast::{Kind, LinkLabelState, NodeId};
use super::delimiter::{LastDelimiterBeforeLink, process_delimiters};
use super::parser::Context;
use super::text::{BlockReader, Segment};
use super::util::{is_blank, is_punct, is_space, to_link_reference};
use crate::nested::deep;

const MAX_LABEL_LENGTH: usize = 999;

fn link_label_state_length(pc: &Context, id: NodeId) -> isize {
    let state = pc.tree.label(id);
    match (state.first, state.last) {
        (Some(first), Some(last)) => {
            pc.tree.label(last).segment.stop - pc.tree.label(first).segment.start
        }
        _ => 0,
    }
}

fn push_link_label_state(pc: &mut Context, id: NodeId) {
    let Some(list) = pc.link_labels else {
        let state = pc.tree.label_mut(id);
        state.first = Some(id);
        state.last = Some(id);
        pc.link_labels = Some(id);
        return;
    };
    let last = pc.tree.label(list).last;
    pc.tree.label_mut(list).last = Some(id);
    if let Some(last) = last {
        pc.tree.label_mut(last).next = Some(id);
    }
    pc.tree.label_mut(id).prev = last;
}

fn remove_link_label_state(pc: &mut Context, id: NodeId) {
    let Some(mut list) = pc.link_labels else {
        return;
    };
    let LinkLabelState {
        prev, next, last, ..
    } = *pc.tree.label(id);
    match (prev, next) {
        (None, None) => pc.link_labels = None,
        (None, Some(next)) => {
            list = next;
            let state = pc.tree.label_mut(next);
            state.first = Some(id);
            state.last = last;
            state.prev = None;
            pc.link_labels = Some(next);
        }
        (Some(prev), next) => {
            pc.tree.label_mut(prev).next = next;
            if let Some(next) = next {
                pc.tree.label_mut(next).prev = Some(prev);
            }
        }
    }
    if pc.link_labels.is_some() && next.is_none() {
        pc.tree.label_mut(list).last = prev;
    }
    let state = pc.tree.label_mut(id);
    state.next = None;
    state.prev = None;
    state.first = None;
    state.last = None;
}

pub(super) fn parse_link(
    parent: NodeId,
    block: &mut BlockReader,
    pc: &mut Context,
) -> Option<NodeId> {
    let (line, segment) = block.peek_line()?;
    match line[0] {
        b'!' if line.get(1) == Some(&b'[') => {
            block.advance(1);
            return Some(open_link_label(block, segment.start + 1, true, pc));
        }
        b'!' => return None,
        b'[' => return Some(open_link_label(block, segment.start, false, pc)),
        _ => {}
    }

    let list = pc.link_labels?;
    let Some(last) = pc.tree.label(list).last else {
        pc.link_bottoms.pop();
        return None;
    };
    block.advance(1);
    remove_link_label_state(pc, last);
    let label = pc.tree.label(last).clone();
    let not_a_link = |pc: &mut Context| {
        pc.tree.merge_or_replace_text(last, label.segment);
        pc.link_bottoms.pop();
        None
    };
    if link_label_state_length(pc, list) >= MAX_LABEL_LENGTH as isize {
        return not_a_link(pc);
    }
    if !label.is_image && contains_link(pc, Some(last)) {
        return not_a_link(pc);
    }

    let (saved_line, saved) = block.position();
    let link = match block.peek() {
        b'(' => parse_inline_link(parent, last, block, pc),
        b'[' => match parse_reference_link(parent, last, block, pc) {
            ReferenceLink::Found(link) => Some(link),
            ReferenceLink::Unknown => return not_a_link(pc),
            ReferenceLink::None => None,
        },
        _ => None,
    };
    let link = match link {
        Some(link) => link,
        None => {
            block.set_position(saved_line, saved);
            let reference = block.value(Segment::new(label.segment.stop, segment.start));
            if reference.len() > MAX_LABEL_LENGTH {
                return not_a_link(pc);
            }
            let Some(destination) = pc.references.get(&to_link_reference(&reference)).cloned()
            else {
                return not_a_link(pc);
            };
            new_link(parent, destination, last, pc)
        }
    };
    if let Some(label_parent) = pc.tree.parent(last) {
        pc.tree.remove_child(label_parent, last);
    }
    if label.is_image
        && let Kind::Link { destination } = pc.tree.kind(link)
    {
        let destination = destination.clone();
        *pc.tree.kind_mut(link) = Kind::Image { destination };
    }
    Some(link)
}

fn contains_link(pc: &Context, first: Option<NodeId>) -> bool {
    deep(|| {
        std::iter::successors(first, |&node| pc.tree.next_sibling(node)).any(|node| {
            matches!(pc.tree.kind(node), Kind::Link { .. })
                || contains_link(pc, pc.tree.first_child(node))
        })
    })
}

fn open_link_label(
    block: &mut BlockReader,
    pos: isize,
    is_image: bool,
    pc: &mut Context,
) -> NodeId {
    pc.link_bottoms
        .push(LastDelimiterBeforeLink(pc.last_delimiter));
    let start = if is_image { pos - 1 } else { pos };
    let state = pc.tree.add(Kind::LinkLabelState(LinkLabelState {
        segment: Segment::new(start, pos + 1),
        is_image,
        prev: None,
        next: None,
        first: None,
        last: None,
    }));
    push_link_label_state(pc, state);
    block.advance(1);
    state
}

fn new_link(parent: NodeId, destination: Vec<u8>, last: NodeId, pc: &mut Context) -> NodeId {
    let link = pc.tree.add(Kind::Link { destination });
    let bottom = pc.link_bottoms.pop();
    process_delimiters(bottom, pc);
    let mut child = pc.tree.next_sibling(last);
    while let Some(node) = child {
        child = pc.tree.next_sibling(node);
        pc.tree.remove_child(parent, node);
        pc.tree.append_child(link, node);
    }
    link
}

enum ReferenceLink {
    Found(NodeId),
    Unknown,
    None,
}

fn parse_reference_link(
    parent: NodeId,
    last: NodeId,
    block: &mut BlockReader,
    pc: &mut Context,
) -> ReferenceLink {
    let (_, original) = block.position();
    block.advance(1);
    let Some(segments) = block.find_closure(b'[', b']') else {
        return ReferenceLink::None;
    };
    let mut reference = block.values(&segments);
    if is_blank(&reference) {
        let start = pc.tree.label(last).segment.stop;
        reference = block.value(Segment::new(start, original.start - 1));
    }
    if reference.len() > MAX_LABEL_LENGTH {
        return ReferenceLink::Unknown;
    }
    match pc.references.get(&to_link_reference(&reference)).cloned() {
        Some(destination) => ReferenceLink::Found(new_link(parent, destination, last, pc)),
        None => ReferenceLink::Unknown,
    }
}

fn parse_inline_link(
    parent: NodeId,
    last: NodeId,
    block: &mut BlockReader,
    pc: &mut Context,
) -> Option<NodeId> {
    block.advance(1);
    block.skip_spaces();
    let mut destination = Vec::new();
    if block.peek() != b')' {
        destination = parse_link_destination(block)?;
        block.skip_spaces();
        if block.peek() != b')' {
            skip_link_title(block)?;
            block.skip_spaces();
            if block.peek() != b')' {
                return None;
            }
        }
    }
    block.advance(1);
    Some(new_link(parent, destination, last, pc))
}

pub(super) fn parse_link_destination(block: &mut BlockReader) -> Option<Vec<u8>> {
    block.skip_spaces();
    let (line, _) = block.peek_line()?;
    let escaped = |i: usize| line[i] == b'\\' && i + 1 < line.len() && is_punct(line[i + 1]);
    if block.peek() == b'<' {
        let mut i = 1;
        while i < line.len() {
            if escaped(i) {
                i += 2;
                continue;
            }
            if line[i] == b'>' {
                block.advance(i as isize + 1);
                return Some(line[1..i].to_vec());
            }
            i += 1;
        }
        return None;
    }
    let mut opened = 0;
    let mut i = 0;
    while i < line.len() {
        if escaped(i) {
            i += 2;
            continue;
        }
        match line[i] {
            b'(' => opened += 1,
            b')' if opened == 0 => break,
            b')' => opened -= 1,
            c if is_space(c) => break,
            _ => {}
        }
        i += 1;
    }
    block.advance(i as isize);
    (i != 0).then(|| line[..i].to_vec())
}

fn skip_link_title(block: &mut BlockReader) -> Option<()> {
    block.skip_spaces();
    let opener = block.peek();
    let closer = title_closer(opener)?;
    block.advance(1);
    block.find_closure(opener, closer).map(|_| ())
}

pub(super) fn title_closer(opener: u8) -> Option<u8> {
    match opener {
        b'"' | b'\'' => Some(opener),
        b'(' => Some(b')'),
        _ => None,
    }
}

pub(super) fn close_block(pc: &mut Context) {
    pc.link_bottoms.clear();
    let mut current = pc.link_labels;
    while let Some(state) = current {
        current = pc.tree.label(state).next;
        remove_link_label_state(pc, state);
        let text = pc.tree.add_text(pc.tree.label(state).segment, false);
        if let Some(parent) = pc.tree.parent(state) {
            pc.tree.replace_child(parent, state, text);
        }
    }
}
