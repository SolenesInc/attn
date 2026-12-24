use super::ast::{Delimiter, Kind, NodeId};
use super::parser::Context;
use super::util::{is_punct_rune, is_space_rune, to_rune};

fn calc_consumption(opener: &Delimiter, closer: &Delimiter) -> isize {
    if (opener.can_close || closer.can_open)
        && (opener.original_length + closer.original_length) % 3 == 0
        && closer.original_length % 3 != 0
    {
        return 0;
    }
    if opener.length >= 2 && closer.length >= 2 {
        2
    } else {
        1
    }
}

pub(super) fn scan_delimiter(
    line: &[u8],
    before: char,
    segment: super::text::Segment,
) -> Delimiter {
    let char = line[0];
    let length = line.iter().take_while(|&&b| b == char).count();
    let after = if length == line.len() {
        ' '
    } else {
        to_rune(line, length as isize)
    };
    let before_punct = is_punct_rune(before);
    let before_space = is_space_rune(before);
    let after_punct = is_punct_rune(after);
    let after_space = is_space_rune(after);
    let is_left = !after_space && (!after_punct || before_space || before_punct);
    let is_right = !before_space && (!before_punct || after_space || after_punct);
    let (can_open, can_close) = if char == b'_' {
        (
            is_left && (!is_right || before_punct),
            is_right && (!is_left || after_punct),
        )
    } else {
        (is_left, is_right)
    };
    let length = length as isize;
    Delimiter {
        segment: segment.with_stop(segment.start + length),
        can_open,
        can_close,
        length,
        original_length: length,
        char,
        previous: None,
        next: None,
    }
}

pub(super) fn push_delimiter(pc: &mut Context, id: NodeId) {
    match pc.last_delimiter {
        Some(last) if pc.first_delimiter.is_some() => {
            pc.tree.delimiter_mut(last).next = Some(id);
            pc.tree.delimiter_mut(id).previous = Some(last);
        }
        _ => pc.first_delimiter = Some(id),
    }
    pc.last_delimiter = Some(id);
}

fn remove_delimiter(pc: &mut Context, id: NodeId) {
    let Delimiter {
        segment,
        length,
        previous,
        next,
        ..
    } = *pc.tree.delimiter(id);
    match previous {
        None => pc.first_delimiter = next,
        Some(previous) => {
            pc.tree.delimiter_mut(previous).next = next;
            if let Some(next) = next {
                pc.tree.delimiter_mut(next).previous = Some(previous);
            }
        }
    }
    if next.is_none() {
        pc.last_delimiter = previous;
    }
    if let Some(first) = pc.first_delimiter {
        pc.tree.delimiter_mut(first).previous = None;
    }
    if let Some(last) = pc.last_delimiter {
        pc.tree.delimiter_mut(last).next = None;
    }
    let delimiter = pc.tree.delimiter_mut(id);
    delimiter.next = None;
    delimiter.previous = None;
    if length != 0 {
        pc.tree.merge_or_replace_text(id, segment);
    } else if let Some(parent) = pc.tree.parent(id) {
        pc.tree.remove_child(parent, id);
    }
}

fn clear_delimiters(bottom: Option<NodeId>, pc: &mut Context) {
    let mut current = pc.last_delimiter;
    while let Some(node) = current {
        if current == bottom {
            return;
        }
        current = pc.tree.previous_sibling(node);
        if matches!(pc.tree.kind(node), Kind::Delimiter(_)) {
            remove_delimiter(pc, node);
        }
    }
}

fn consume(pc: &mut Context, id: NodeId, n: isize) {
    let delimiter = pc.tree.delimiter_mut(id);
    delimiter.length -= n;
    delimiter.segment = delimiter
        .segment
        .with_stop(delimiter.segment.start + delimiter.length);
}

#[derive(Clone, Copy)]
pub(super) struct LastDelimiterBeforeLink(pub(super) Option<NodeId>);

pub(super) fn process_delimiters(opened_link: Option<LastDelimiterBeforeLink>, pc: &mut Context) {
    let Some(last) = pc.last_delimiter else {
        return;
    };
    let mut closer = pc.first_delimiter;
    if let Some(LastDelimiterBeforeLink(bottom)) = opened_link {
        closer = None;
        if bottom != Some(last) {
            let mut current = pc.tree.previous_sibling(last);
            while let Some(node) = current
                && current != bottom
            {
                if matches!(pc.tree.kind(node), Kind::Delimiter(_)) {
                    closer = Some(node);
                }
                current = pc.tree.previous_sibling(node);
            }
        }
    }
    let bottom = opened_link.and_then(|LastDelimiterBeforeLink(bottom)| bottom);
    while let Some(closing) = closer {
        let closing_delimiter = pc.tree.delimiter(closing).clone();
        if !closing_delimiter.can_close {
            closer = closing_delimiter.next;
            continue;
        }
        let mut maybe_opener = false;
        let mut found = None;
        let mut candidate = closing_delimiter.previous;
        while let Some(opening) = candidate
            && candidate != bottom
        {
            let opener = pc.tree.delimiter(opening);
            if opener.can_open && opener.char == closing_delimiter.char {
                maybe_opener = true;
                let consumed = calc_consumption(opener, &closing_delimiter);
                if consumed > 0 {
                    found = Some((opening, consumed));
                    break;
                }
            }
            candidate = opener.previous;
        }
        let Some((opening, consumed)) = found else {
            if !maybe_opener && !closing_delimiter.can_open {
                remove_delimiter(pc, closing);
            }
            closer = closing_delimiter.next;
            continue;
        };
        consume(pc, opening, consumed);
        consume(pc, closing, consumed);
        let node = pc.tree.add(if closing_delimiter.char == b'~' {
            Kind::Strikethrough
        } else {
            Kind::Emphasis { level: consumed }
        });
        let parent = pc.tree.parent(opening).expect("delimiter is in the tree");
        let mut child = pc.tree.next_sibling(opening);
        while let Some(moved) = child
            && moved != closing
        {
            child = pc.tree.next_sibling(moved);
            pc.tree.append_child(node, moved);
        }
        pc.tree.insert_after(parent, opening, node);
        let mut between = pc.tree.delimiter(opening).next;
        while let Some(unused) = between
            && unused != closing
        {
            between = pc.tree.delimiter(unused).next;
            remove_delimiter(pc, unused);
        }
        if pc.tree.delimiter(opening).length == 0 {
            remove_delimiter(pc, opening);
        }
        if pc.tree.delimiter(closing).length == 0 {
            closer = pc.tree.delimiter(closing).next;
            remove_delimiter(pc, closing);
        }
    }
    clear_delimiters(bottom, pc);
}
