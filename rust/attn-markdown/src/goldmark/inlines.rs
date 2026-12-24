use super::ast::{Kind, NodeId};
use super::delimiter::{push_delimiter, scan_delimiter};
use super::gfm::{parse_linkify, parse_strikethrough, parse_task_check_box};
use super::link::parse_link;
use super::parser::{Context, Dialect};
use super::raw_html::parse_raw_html;
use super::text::{BlockReader, Segment};
use super::util::{find_email_index, find_url_index, is_blank};

pub(super) type InlineParser = fn(NodeId, &mut BlockReader, &mut Context) -> Option<NodeId>;

pub(super) fn for_trigger(dialect: Dialect, trigger: u8) -> &'static [InlineParser] {
    match (dialect, trigger) {
        (_, b'!' | b']') => &[parse_link],
        (_, b'`') => &[parse_code_span],
        (_, b'<') => &[parse_auto_link, parse_raw_html],
        (Dialect::Gfm, b'[') => &[parse_task_check_box, parse_link],
        (Dialect::Gfm, b'*' | b'_') => &[parse_emphasis, parse_linkify],
        (Dialect::Gfm, b'~') => &[parse_strikethrough, parse_linkify],
        (Dialect::Gfm, b' ' | b'(') => &[parse_linkify],
        (Dialect::CellParagraphs, b'[') => &[parse_link],
        (Dialect::CellParagraphs, b'*' | b'_') => &[parse_emphasis],
        _ => &[],
    }
}

fn parse_auto_link(_: NodeId, block: &mut BlockReader, pc: &mut Context) -> Option<NodeId> {
    let (line, segment) = block.peek_line()?;
    let mut stop = find_email_index(&line[1..]);
    if stop < 0 {
        stop = find_url_index(&line[1..]);
    }
    if stop < 0 {
        return None;
    }
    stop += 1;
    if line.get(stop as usize) != Some(&b'>') {
        return None;
    }
    block.advance(stop + 1);
    Some(pc.tree.add(Kind::AutoLink {
        value: Segment::new(segment.start + 1, segment.start + stop),
        protocol: None,
    }))
}

fn parse_emphasis(_: NodeId, block: &mut BlockReader, pc: &mut Context) -> Option<NodeId> {
    let before = block.preceding_character();
    let (line, segment) = block.peek_line()?;
    let delimiter = scan_delimiter(&line, before, segment);
    block.advance(delimiter.original_length);
    let node = pc.tree.add(Kind::Delimiter(delimiter));
    push_delimiter(pc, node);
    Some(node)
}

fn parse_code_span(_: NodeId, block: &mut BlockReader, pc: &mut Context) -> Option<NodeId> {
    let (line, start_segment) = block.peek_line()?;
    let opener = line.iter().take_while(|&&b| b == b'`').count();
    block.advance(opener as isize);
    let (saved_line, saved) = block.position();
    let mut segments: Vec<Segment> = Vec::new();
    'lines: loop {
        let Some((line, segment)) = block.peek_line() else {
            block.set_position(saved_line, saved);
            let text = start_segment.with_stop(start_segment.start + opener as isize);
            return Some(pc.tree.add_text(text, false));
        };
        let mut i = 0;
        while i < line.len() {
            if line[i] != b'`' {
                i += 1;
                continue;
            }
            let closure = line[i..].iter().take_while(|&&b| b == b'`').count();
            i += closure;
            if closure == opener {
                let segment = segment.with_stop(segment.start + (i - closure) as isize);
                if !segment.is_empty() {
                    segments.push(segment);
                }
                block.advance(i as isize);
                break 'lines;
            }
        }
        segments.push(segment);
        block.advance_line();
    }
    if !segments.iter().all(|s| is_blank(&s.value(block.source))) {
        let breaks = |i: isize| matches!(block.source[i as usize], b' ' | b'\n');
        let last = segments.len() - 1;
        if !segments[0].is_empty()
            && breaks(segments[0].start)
            && !segments[last].is_empty()
            && breaks(segments[last].stop - 1)
        {
            segments[0] = segments[0].with_start(segments[0].start + 1);
            segments[last] = segments[last].with_stop(segments[last].stop - 1);
        }
    }
    let node = pc.tree.add(Kind::CodeSpan);
    for segment in segments {
        let text = pc.tree.add_text(segment, true);
        pc.tree.append_child(node, text);
    }
    Some(node)
}
