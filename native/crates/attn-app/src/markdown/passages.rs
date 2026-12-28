use std::ops::Range;

use attn_protocol::MarkdownAnnotationAnchor;
use attn_ui::markdown::{DIALECT, front_matter, typeset};
use rune::{SelectedText, TextSelection};
use rune_kit::Markdown;
use rune_kit::markdown::{Block as Parsed, Rendered, TextStep, parse_with_transform};

use super::anchoring::{Block, Blocks, Found, SOURCE, content_hash};

#[derive(Debug)]
struct Placed {
    block: usize,
    start: usize,
    units: Vec<(usize, usize)>,
}

#[derive(Debug)]
pub(crate) struct Passages {
    written: String,
    rendered: Rendered,
    pub(crate) blocks: Blocks,
    placed: Vec<Option<Placed>>,
}

impl Passages {
    /// The passages of `markdown`, which reads `source` as [`typeset`] sets it.
    pub(crate) fn read(source: &str, markdown: &Markdown) -> Passages {
        let rendered = markdown.rendered();
        let lines = Lines::of(source);
        let mut blocks = Vec::new();
        let mut owners: Vec<(Vec<TextStep>, usize)> = Vec::new();
        let mut number = 0;
        let parsed = parse_with_transform(source, DIALECT, &typeset(source));
        let after_front_matter = usize::from(front_matter(source).is_some());
        for (i, parsed) in parsed.iter().enumerate().skip(after_front_matter) {
            let Range { start, end } = rendered.block_sources().get(i).cloned().unwrap_or(0..0);
            let range = start..start + source[start..end].trim_end().len();
            let kind = kind(parsed, &source[range.clone()]);
            let at = vec![TextStep::Block(i)];
            owners.push((at.clone(), blocks.len()));
            blocks.push(Block {
                id: format!("b{number}-{kind}"),
                start_line: lines.at(range.start),
                end_line: lines.at(range.end.saturating_sub(1).max(range.start)),
                text: Vec::new(),
                parent: None,
                start_in_parent: 0,
            });
            number += 1;
            items(
                parsed,
                &at,
                blocks.len() - 1,
                &mut number,
                &mut blocks,
                &mut owners,
            );
        }
        let mut placed = Vec::new();
        for (index, text) in rendered.texts().enumerate() {
            let Some(&(_, innermost)) = owners
                .iter()
                .filter(|(at, _)| rendered.place(index).starts_with(at))
                .max_by_key(|(at, _)| at.len())
            else {
                placed.push(None);
                continue;
            };
            let chain = chain(&blocks, innermost);
            for (n, &b) in chain.iter().enumerate() {
                if !blocks[b].text.is_empty() {
                    blocks[b].text.push(u16::from(b'\n'));
                }
                if let Some(&child) = chain.get(n + 1)
                    && blocks[child].text.is_empty()
                {
                    blocks[child].start_in_parent = blocks[b].text.len();
                }
            }
            let start = blocks[innermost].text.len();
            let mut units = Vec::new();
            let mut unit = 0;
            for (byte, c) in text.char_indices() {
                units.push((byte, unit));
                let mut buf = [0; 2];
                let encoded = c.encode_utf16(&mut buf);
                for &b in &chain {
                    blocks[b].text.extend_from_slice(encoded);
                }
                unit += encoded.len();
            }
            units.push((text.len(), unit));
            let written = rendered.source_ranges(source, index, 0..text.len());
            if let Some((first, last)) = written.first().zip(written.last()) {
                let (first, last) = (
                    lines.at(first.start),
                    lines.at(last.end.saturating_sub(1).max(first.start)),
                );
                if start == 0 && blocks[innermost].parent.is_some() {
                    blocks[innermost].start_line = first;
                }
                for &b in &chain[1..] {
                    blocks[b].end_line = blocks[b].end_line.max(last);
                }
            }
            placed.push(Some(Placed {
                block: innermost,
                start,
                units,
            }));
        }
        blocks.push(Block {
            id: SOURCE.to_owned(),
            start_line: 1,
            end_line: lines.at(source.len()),
            text: source.encode_utf16().collect(),
            parent: None,
            start_in_parent: 0,
        });
        Passages {
            written: source.to_owned(),
            rendered,
            blocks: Blocks {
                blocks,
                hash: content_hash(source),
            },
            placed,
        }
    }

    pub(crate) fn anchor(
        &self,
        selection: &TextSelection,
        root: &str,
        part: Option<(usize, &str)>,
    ) -> Option<MarkdownAnnotationAnchor> {
        let in_part = part.and_then(|(start, source)| {
            let blocks = self.rendered.block_sources();
            let first = blocks.iter().position(|b| b.contains(&start))?;
            Some((first, super::read_as(source).rendered()))
        });
        let text_at = |root: &str, piece: &SelectedText| match part {
            None => self.rendered.text_at(root, piece),
            Some(_) => {
                let (first, local) = in_part.as_ref()?;
                let (index, selected) = local.text_at(root, piece)?;
                let (TextStep::Block(block), rest) = local.place(index).split_first()? else {
                    return None;
                };
                let top = TextStep::Block(first + block);
                let here = |i: &usize| self.rendered.place(*i).split_first() == Some((&top, rest));
                Some(((0..self.placed.len()).find(here)?, selected))
            }
        };
        let pieces: Vec<(&Placed, Range<usize>)> = selection
            .texts()
            .iter()
            .filter(|t| t.is_selected())
            .filter_map(|t| {
                let (above, _) = t.path().split_once(&format!("{root}/"))?;
                let (index, selected) = text_at(&format!("{above}{root}"), t)?;
                Some((self.placed.get(index)?.as_ref()?, selected))
            })
            .collect();
        self.anchor_pieces(&pieces)
    }

    /// The document's source, which every range of these passages is in.
    pub(crate) fn written(&self) -> &str {
        &self.written
    }

    pub(crate) fn anchor_of_source(&self, range: Range<usize>) -> Option<MarkdownAnnotationAnchor> {
        self.anchor_of_drawn(&range)
            .or_else(|| self.anchor_of_undrawn(range))
    }

    pub(crate) fn anchor_of_block(&self, line: i64) -> Option<MarkdownAnnotationAnchor> {
        let blocks = &self.blocks.blocks;
        let drawn = (blocks.iter())
            .position(|b| b.parent.is_none() && b.start_line == line && b.id != SOURCE)
            .and_then(|at| self.blocks.anchor(at, 0, blocks[at].text.len()));
        drawn.or_else(|| {
            let lines = Lines::of(&self.written);
            let mut ranges = self.rendered.block_sources().iter();
            let range = ranges.find(|r| lines.at(r.start) == line)?;
            self.anchor_of_undrawn(range.clone())
        })
    }

    fn anchor_of_undrawn(&self, range: Range<usize>) -> Option<MarkdownAnnotationAnchor> {
        let words = self.written.get(range.clone())?;
        let start = range.start + words.len() - words.trim_start().len();
        let units = |text: &str| text.encode_utf16().count();
        let from = units(&self.written[..start]);
        let source = self.blocks.blocks.iter().position(|b| b.id == SOURCE)?;
        self.blocks.anchor(source, from, from + units(words.trim()))
    }

    fn draws(&self, byte: usize) -> bool {
        let mut sources = self.rendered.block_sources().iter();
        let Some(block) = sources.position(|source| source.contains(&byte)) else {
            return false;
        };
        (self.placed.iter().enumerate()).any(|(index, placed)| {
            placed.is_some() && self.rendered.place(index).first() == Some(&TextStep::Block(block))
        })
    }

    fn anchor_of_drawn(&self, range: &Range<usize>) -> Option<MarkdownAnnotationAnchor> {
        let words = self.written.get(range.clone())?;
        if !self.draws(range.start + words.find(|c: char| !c.is_whitespace())?) {
            return None;
        }
        let mut pieces: Vec<(&Placed, Range<usize>)> = Vec::new();
        for (index, (text, placed)) in self.rendered.texts().zip(&self.placed).enumerate() {
            let Some(placed) = placed else { continue };
            let in_range = |shown: Range<usize>| {
                let written = self.rendered.source_ranges(&self.written, index, shown);
                let mut written = written.iter();
                written.any(|at| at.start < range.end && range.start < at.end)
            };
            if !in_range(0..text.len()) {
                continue;
            }
            let shown = text
                .char_indices()
                .map(|(at, c)| at..at + c.len_utf8())
                .filter(|at| in_range(at.clone()));
            let ends = shown.fold(None, |ends: Option<Range<usize>>, at| {
                Some(ends.map_or(at.start, |ends| ends.start)..at.end)
            });
            pieces.extend(ends.map(|shown| (placed, shown)));
        }
        self.anchor_pieces(&pieces)
    }

    fn anchor_pieces(
        &self,
        pieces: &[(&Placed, Range<usize>)],
    ) -> Option<MarkdownAnnotationAnchor> {
        let (first, first_range) = pieces.first()?;
        let owner = first.block;
        let start = first.start + first.unit(first_range.start);
        let end = pieces
            .iter()
            .rev()
            .find_map(|(p, r)| {
                self.offset_in(p.block, owner)
                    .map(|o| o + p.start + p.unit(r.end))
            })
            .unwrap_or(self.blocks.blocks[owner].text.len());
        let text = &self.blocks.blocks[owner].text;
        let space = |u: u16| char::from_u32(u32::from(u)).is_some_and(char::is_whitespace);
        let (mut start, mut end) = (start.min(text.len()), end.min(text.len()));
        while start < end && space(text[start]) {
            start += 1;
        }
        while end > start && space(text[end - 1]) {
            end -= 1;
        }
        self.blocks.anchor(owner, start, end)
    }

    pub(crate) fn source(&self, found: Found) -> Vec<Range<usize>> {
        let owner = &self.blocks.blocks[found.block];
        if owner.id == SOURCE {
            let bytes = |units: &[u16]| String::from_utf16_lossy(units).len();
            let start = bytes(&owner.text[..found.start]);
            let end = start + bytes(&owner.text[found.start..found.end]);
            return std::iter::once(start..end).collect();
        }
        let mut out = Vec::new();
        for (index, placed) in self.placed.iter().enumerate() {
            let Some(placed) = placed else { continue };
            let Some(offset) = self.offset_in(placed.block, found.block) else {
                continue;
            };
            let from = offset + placed.start;
            let to = from + placed.units.last().map_or(0, |u| u.1);
            let (a, b) = (found.start.max(from), found.end.min(to));
            if a >= b {
                continue;
            }
            let shown = placed.byte(a - from)..placed.byte(b - from);
            let written = self.rendered.source_ranges(&self.written, index, shown);
            out.extend(written);
        }
        out
    }

    fn offset_in(&self, mut block: usize, ancestor: usize) -> Option<usize> {
        let mut offset = 0;
        while block != ancestor {
            let b = &self.blocks.blocks[block];
            offset += b.start_in_parent;
            block = b.parent?;
        }
        Some(offset)
    }
}

impl Placed {
    fn unit(&self, byte: usize) -> usize {
        self.units
            .iter()
            .find(|(b, _)| *b >= byte)
            .map_or(0, |u| u.1)
    }

    fn byte(&self, unit: usize) -> usize {
        self.units
            .iter()
            .find(|(_, u)| *u >= unit)
            .map_or(0, |u| u.0)
    }
}

fn items(
    parsed: &Parsed,
    at: &[TextStep],
    parent: usize,
    number: &mut usize,
    blocks: &mut Vec<Block>,
    owners: &mut Vec<(Vec<TextStep>, usize)>,
) {
    let inner = |children: &[Parsed],
                 at: &[TextStep],
                 parent: usize,
                 number: &mut usize,
                 blocks: &mut Vec<Block>,
                 owners: &mut Vec<(Vec<TextStep>, usize)>| {
        for (j, child) in children.iter().enumerate() {
            let mut deeper = at.to_vec();
            deeper.push(TextStep::Block(j));
            items(child, &deeper, parent, number, blocks, owners);
        }
    };
    match parsed {
        Parsed::List { items: list, .. } => {
            for (k, item) in list.iter().enumerate() {
                let mut item_at = at.to_vec();
                item_at.push(TextStep::Item(k));
                let start_line = blocks[parent].start_line;
                owners.push((item_at.clone(), blocks.len()));
                blocks.push(Block {
                    id: format!("b{number}-list-item"),
                    start_line,
                    end_line: start_line,
                    text: Vec::new(),
                    parent: Some(parent),
                    start_in_parent: blocks[parent].text.len(),
                });
                *number += 1;
                let me = blocks.len() - 1;
                inner(item, &item_at, me, number, blocks, owners);
            }
        }
        Parsed::Quote(children) => inner(children, at, parent, number, blocks, owners),
        _ => {}
    }
}

fn chain(blocks: &[Block], block: usize) -> Vec<usize> {
    let mut chain = vec![block];
    while let Some(parent) = blocks[*chain.last().expect("never empty")].parent {
        chain.push(parent);
    }
    chain.reverse();
    chain
}

fn kind(parsed: &Parsed, source: &str) -> &'static str {
    match parsed {
        Parsed::Heading(..) => "heading",
        Parsed::Code(_) | Parsed::Diff(_) | Parsed::Mermaid(_) => "code",
        Parsed::List { .. } => "list",
        Parsed::Quote(_) if source.trim_start().starts_with("<details") => "details",
        Parsed::Quote(_) => "blockquote",
        Parsed::Rule => "thematic-break",
        Parsed::Table(_) => "table",
        _ => "paragraph",
    }
}

struct Lines(Vec<usize>);

impl Lines {
    fn of(source: &str) -> Lines {
        Lines(
            std::iter::once(0)
                .chain(source.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
        )
    }

    fn at(&self, byte: usize) -> i64 {
        self.0.partition_point(|&start| start <= byte) as i64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = "---\ntitle: x\n---\n# Plan\n\nCache the `tile` layout.\n\n- first\n- second\n  - deep one\n\n> quoted\n";

    fn read(source: &str) -> Passages {
        Passages::read(
            source,
            &Markdown::new(source.to_owned())
                .dialect(attn_ui::markdown::DIALECT)
                .input_transform(typeset(source)),
        )
    }

    fn found(p: &Passages, id: &str, word: &str) -> Found {
        let block = p
            .blocks
            .blocks
            .iter()
            .position(|b| b.id == id)
            .unwrap_or_else(|| panic!("no {id}"));
        let text = String::from_utf16(&p.blocks.blocks[block].text).unwrap();
        let start = text
            .find(word)
            .unwrap_or_else(|| panic!("{word} not in {text:?}"));
        let start = text[..start].encode_utf16().count();
        Found {
            block,
            start,
            end: start + word.encode_utf16().count(),
        }
    }

    #[test]
    fn blocks_are_the_top_level_blocks_and_list_items_in_document_order() {
        let p = read(DOC);
        let summary: Vec<(&str, i64, i64, String)> = p
            .blocks
            .blocks
            .iter()
            .filter(|b| b.id != SOURCE)
            .map(|b| {
                (
                    b.id.as_str(),
                    b.start_line,
                    b.end_line,
                    String::from_utf16(&b.text).unwrap(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            [
                ("b0-heading", 4, 4, "Plan".to_owned()),
                ("b1-paragraph", 6, 6, "Cache the tile layout.".to_owned()),
                ("b2-list", 8, 10, "first\nsecond\ndeep one".to_owned()),
                ("b3-list-item", 8, 8, "first".to_owned()),
                ("b4-list-item", 9, 10, "second\ndeep one".to_owned()),
                ("b5-list-item", 10, 10, "deep one".to_owned()),
                ("b6-blockquote", 12, 12, "quoted".to_owned()),
            ]
        );
    }

    #[test]
    fn a_passage_maps_back_to_the_source_it_was_written_in() {
        let p = read(DOC);
        let cases = [
            ("b1-paragraph", "tile layout", "tile` layout"),
            ("b5-list-item", "deep", "deep"),
            ("b2-list", "second\ndeep", "second\n  - deep"),
        ];
        for (id, word, written) in cases {
            let ranges = p.source(found(&p, id, word));
            let (first, last) = (ranges.first().unwrap().start, ranges.last().unwrap().end);
            assert_eq!(&DOC[first..last], written, "{id} {word}");
        }
    }

    #[test]
    fn a_comment_on_undrawn_words_follows_them_when_the_text_above_changes() {
        let diagram = "```mermaid\nflowchart LR\n  A[Start] --> B[End]\n```\n";
        let before = format!("---\ntitle: é\n---\n\nStart here.\n\n{diagram}\nStart again.\n");
        let after = before.replace("Start here.", "Start here.\n\nMore.\n\nStart.");
        for (words, line) in [("title: é", 2), ("Start", 9), ("```mermaid", 7)] {
            let from = match words {
                "Start" => before.find("A[Start").unwrap() + 2,
                _ => before.find(words).unwrap(),
            };
            let anchor = read(&before)
                .anchor_of_source(from..from + words.len())
                .unwrap_or_else(|| panic!("{words} takes an anchor"));
            assert_eq!((anchor.exact.as_str(), anchor.start_line), (words, line));
            let after_read = read(&after);
            let super::super::anchoring::Resolved::Moved(found, _) =
                after_read.blocks.resolve(&anchor)
            else {
                panic!("{words} is found again");
            };
            let at = match words {
                "Start" => after.find("A[Start").unwrap() + 2,
                _ => after.find(words).unwrap(),
            };
            assert_eq!(after_read.source(found), vec![at..at + words.len()]);
        }
    }
}
