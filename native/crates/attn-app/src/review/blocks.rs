use std::collections::HashMap;
use std::rc::Rc;

use attn_protocol::{MarkdownAnnotation, ReviewRow, ReviewStop};
use attn_ui::Tokens;
use attn_ui::blocks::{MarkIn, Stack, edged};
use attn_ui::system::{Reading, grounded, read_as};
use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd, TextMergeStream};
use rune::{El, Image, Link, Span, col, text};
use rune_kit::markdown::Markdown;

use crate::markdown::ids::{Drawn, Ids};
use crate::markdown::{Document, ids, linked, links};

pub(crate) fn is_document(path: &str) -> bool {
    path.to_lowercase().ends_with(".md")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) rows: (usize, usize),
    pub(crate) from: i64,
    pub(crate) to: i64,
    pub(crate) source: String,
    pub(crate) kind: Kind,
    pub(crate) changed: bool,
    pub(crate) was: Option<String>,
    pub(crate) deleted_before: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Paragraph,
    ListItem,
    Heading(u8),
    Other,
}

impl Kind {
    fn prose(self) -> bool {
        !matches!(self, Kind::Other)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Blocks {
    pub(crate) blocks: Vec<Block>,
    pub(crate) removed_after: Option<String>,
}

const OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS)
    .union(Options::ENABLE_YAML_STYLE_METADATA_BLOCKS)
    .union(Options::ENABLE_FOOTNOTES);

fn block_lines(source: &str) -> Vec<(Kind, usize, usize)> {
    let breaks: Vec<usize> = source.match_indices('\n').map(|(i, _)| i).collect();
    let line_of = |byte: usize| breaks.partition_point(|&b| b < byte) + 1;
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut in_list = false;
    let mut start: Option<(Kind, usize)> = None;
    for (event, range) in Parser::new_ext(source, OPTIONS).into_offset_iter() {
        match event {
            Event::Start(tag) => {
                let top = depth == 0 || (in_list && depth == 1);
                if depth == 0 && matches!(tag, Tag::List(_)) {
                    in_list = true;
                } else if top && start.is_none() {
                    let kind = match tag {
                        Tag::Paragraph => Kind::Paragraph,
                        Tag::Item => Kind::ListItem,
                        Tag::Heading { level, .. } => Kind::Heading(heading(level)),
                        _ => Kind::Other,
                    };
                    start = Some((kind, range.start));
                }
                depth += 1;
            }
            Event::End(tag) => {
                depth -= 1;
                if depth == 0 && matches!(tag, TagEnd::List(_)) {
                    in_list = false;
                } else if (depth == 0 || (in_list && depth == 1))
                    && let Some((kind, from)) = start.take()
                {
                    let text = source[from..range.end].trim_end();
                    out.push((kind, line_of(from), line_of(from + text.len().max(1) - 1)));
                }
            }
            Event::Rule | Event::Html(_) if depth == 0 => {
                let text = source[range.clone()].trim_end();
                out.push((
                    Kind::Other,
                    line_of(range.start),
                    line_of(range.start + text.len().max(1) - 1),
                ));
            }
            _ => {}
        }
    }
    unclaimed(source, out)
}

fn unclaimed(source: &str, mut blocks: Vec<(Kind, usize, usize)>) -> Vec<(Kind, usize, usize)> {
    let lines: Vec<&str> = source.split('\n').collect();
    let mut held = vec![false; lines.len() + 1];
    for (_, from, to) in &blocks {
        for h in &mut held[*from..=(*to).min(lines.len())] {
            *h = true;
        }
    }
    let mut run: Option<usize> = None;
    for (i, text) in lines.iter().enumerate() {
        let line = i + 1;
        let free = !held[line] && !text.trim().is_empty();
        match (free, run) {
            (true, None) => run = Some(line),
            (false, Some(from)) => {
                blocks.push((Kind::Other, from, line - 1));
                run = None;
            }
            _ => {}
        }
    }
    if let Some(from) = run {
        blocks.push((Kind::Other, from, lines.len()));
    }
    blocks.sort_by_key(|(_, from, _)| *from);
    blocks
}

fn heading(level: HeadingLevel) -> u8 {
    level as u8
}

fn side(rows: &[ReviewRow], side: &[usize]) -> Vec<(Kind, Vec<usize>, String)> {
    let source = side
        .iter()
        .map(|&i| rows[i].text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    block_lines(&source)
        .into_iter()
        .map(|(kind, start, end)| {
            let held = side
                .get(start - 1..end.min(side.len()))
                .unwrap_or_default()
                .to_vec();
            let source = held
                .iter()
                .map(|&i| rows[i].text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            (kind, held, source)
        })
        .collect()
}

pub(crate) fn blocks(rows: &[ReviewRow]) -> Blocks {
    let of = |keep: fn(&ReviewRow) -> bool| {
        (0..rows.len())
            .filter(|&i| keep(&rows[i]))
            .collect::<Vec<_>>()
    };
    let now = side(rows, &of(|r| r.now.is_some()));
    let before = side(rows, &of(|r| r.old.is_some()));
    let mut block_of: Vec<Option<usize>> = vec![None; rows.len()];
    for (b, (_, held, _)) in now.iter().enumerate() {
        for &i in held {
            block_of[i] = Some(b);
        }
    }
    let mut out: Vec<Block> = now
        .iter()
        .map(|(kind, held, source)| Block {
            rows: (
                held.first().copied().unwrap_or(0),
                held.last().copied().unwrap_or(0),
            ),
            from: held.first().and_then(|&i| rows[i].now).unwrap_or(0),
            to: held.last().and_then(|&i| rows[i].now).unwrap_or(0),
            source: source.clone(),
            kind: *kind,
            changed: held.iter().any(|&i| rows[i].kind == "+"),
            was: None,
            deleted_before: None,
        })
        .collect();
    let mut pairs: Vec<Vec<usize>> = before
        .iter()
        .map(|(_, held, _)| {
            let mut paired: Vec<usize> = Vec::new();
            for b in held.iter().filter_map(|&i| block_of[i]) {
                if !paired.contains(&b) {
                    paired.push(b);
                }
            }
            paired
        })
        .collect();
    let mut paired_now = vec![false; now.len()];
    for &b in pairs.iter().flatten() {
        paired_now[b] = true;
    }
    for (index, (_, held, _)) in now.iter().enumerate() {
        let Some(&first) = held.first() else { continue };
        if paired_now[index] {
            continue;
        }
        let replaced = before.iter().enumerate().rev().find(|(i, (_, old, _))| {
            pairs[*i].is_empty() && old.last().is_some_and(|&l| l < first)
        });
        let Some((replaced, (_, old, _))) = replaced else {
            continue;
        };
        let last = *old.last().expect("found with a last row");
        let between = &rows[last + 1..first];
        if (last + 1..first).any(|i| block_of[i].is_some())
            || between
                .iter()
                .any(|r| r.kind == " " && !r.text.trim().is_empty())
        {
            continue;
        }
        pairs[replaced] = vec![index];
    }
    let mut was: Vec<Vec<String>> = vec![Vec::new(); out.len()];
    let mut deleted: Vec<String> = Vec::new();
    for ((_, old, source), paired) in before.iter().zip(&pairs) {
        if paired.is_empty() {
            deleted.push(source.clone());
            continue;
        }
        let lost = old.iter().any(|&i| rows[i].kind == "-");
        for &b in paired {
            if lost || paired.len() > 1 {
                out[b].changed = true;
            }
            was[b].push(source.clone());
        }
        if !deleted.is_empty() {
            out[paired[0]].deleted_before = Some(deleted.join("\n\n"));
            deleted.clear();
        }
    }
    for (block, was) in out.iter_mut().zip(was) {
        if block.changed && !was.is_empty() {
            block.was = Some(was.join("\n\n"));
        }
    }
    Blocks {
        blocks: out,
        removed_after: (!deleted.is_empty()).then(|| deleted.join("\n\n")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mark {
    Code,
    Emphasis,
    Strong,
    Delete,
    Link,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Word {
    pub(crate) text: String,
    pub(crate) marks: Vec<Mark>,
    pub(crate) href: Option<String>,
}

pub(crate) fn words(source: &str) -> Vec<Word> {
    let mut out = Vec::new();
    let mut marks: Vec<Mark> = Vec::new();
    let mut hrefs: Vec<String> = Vec::new();
    let mut push = |text: &str, marks: &[Mark], href: Option<&String>| {
        out.extend(text.split_whitespace().map(|w| Word {
            text: w.to_owned(),
            marks: marks.to_vec(),
            href: href.cloned(),
        }));
    };
    for event in TextMergeStream::new(Parser::new_ext(source, OPTIONS)) {
        match event {
            Event::Start(Tag::Emphasis) => marks.push(Mark::Emphasis),
            Event::Start(Tag::Strong) => marks.push(Mark::Strong),
            Event::Start(Tag::Strikethrough) => marks.push(Mark::Delete),
            Event::Start(Tag::Link { dest_url, .. }) => {
                marks.push(Mark::Link);
                hrefs.push(dest_url.to_string());
            }
            Event::End(TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough) => {
                marks.pop();
            }
            Event::End(TagEnd::Link) => {
                marks.pop();
                hrefs.pop();
            }
            Event::Code(text) => {
                let mut coded = marks.clone();
                coded.push(Mark::Code);
                push(&text, &coded, hrefs.last());
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                push(&text, &marks, hrefs.last())
            }
            _ => {}
        }
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Same,
    Added,
    Removed,
}

/// Cells of the word table a diff may fill; the largest prose block in attn's 332 markdown
/// files is 588 words, about 345,000 cells against itself.
const MAX_WORD_DIFF_CELLS: usize = 4_000_000;

/// The word changes from `was` to `now`, or None when the table would pass the cells budget.
pub(crate) fn diff_words(was: &[Word], now: &[Word]) -> Option<Vec<(Op, Word)>> {
    let (n, m) = (was.len(), now.len());
    if (n + 1) * (m + 1) > MAX_WORD_DIFF_CELLS {
        return None;
    }
    let width = m + 1;
    let mut table = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * width + j] = if was[i] == now[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if was[i] == now[j] {
            ops.push((Op::Same, now[j].clone()));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            ops.push((Op::Removed, was[i].clone()));
            i += 1;
        } else {
            ops.push((Op::Added, now[j].clone()));
            j += 1;
        }
    }
    ops.extend(was[i..].iter().map(|w| (Op::Removed, w.clone())));
    ops.extend(now[j..].iter().map(|w| (Op::Added, w.clone())));
    Some(ops)
}

pub(crate) fn rewording(block: &Block) -> Option<Vec<(Op, Word)>> {
    let was = block.was.as_deref().filter(|_| block.kind.prose())?;
    let ops = diff_words(&words(was), &words(&block.source))?;
    let changed = ops.iter().filter(|(op, _)| *op != Op::Same).count();
    (changed * 2 <= ops.len()).then_some(ops)
}

fn underlined(span: Span, ids: &Ids, href: &str, t: &Tokens) -> Span {
    match ids.drawn(href) {
        Drawn::Marked(_) => ids::span(span, t),
        Drawn::Ordinary | Drawn::Gone => span.underline(t.accent),
    }
}

fn worded(ops: &[(Op, Word)], key: String, document: &Document, t: &Tokens) -> El {
    let mut said = String::new();
    let (mut spans, mut strikes) = (Vec::new(), Vec::new());
    let mut linked: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for (op, word) in ops {
        if !said.is_empty() {
            said.push(' ');
        }
        let (start, end) = (said.len(), said.len() + word.text.len());
        said.push_str(&word.text);
        let mut span = Span::new(start, end);
        let href = word.href.as_deref().unwrap_or_default();
        for mark in &word.marks {
            span = match mark {
                Mark::Code => span.mono(),
                Mark::Strong => span.bold(),
                Mark::Emphasis => span.italic(),
                Mark::Link if !document.verdict(href).follows => span,
                Mark::Link => {
                    match linked.last_mut() {
                        Some((range, last)) if *last == href && range.end + 1 == start => {
                            range.end = end
                        }
                        _ => linked.push((start..end, href.to_owned())),
                    }
                    underlined(span, &document.ids, href, t)
                }
                Mark::Delete => {
                    strikes.push((start, end, None));
                    span
                }
            };
        }
        if !word
            .marks
            .iter()
            .any(|m| matches!(m, Mark::Code | Mark::Link))
        {
            for (at, href) in ids::links(&document.ids, &word.text) {
                span = underlined(span, &document.ids, &href, t);
                linked.push((start + at.start..start + at.end, href));
            }
        }
        match op {
            Op::Added => {
                span = grounded(span.color(t.success), t.success.alpha(0.15));
                added.push(word.text.as_str());
            }
            Op::Removed => {
                span = span.color(t.error);
                strikes.push((start, end, Some(t.error)));
                removed.push(word.text.as_str());
            }
            Op::Same => {}
        }
        spans.push(span);
    }
    let (pressed, menu) = (document.clone(), document.clone());
    let worded = linked
        .into_iter()
        .fold(text(said), |line, (range, href)| {
            let line = match document.ids.drawn(&href) {
                Drawn::Marked(mark) => line.inline_icon(range.start, mark.icon(MarkIn::Reading, t)),
                Drawn::Ordinary | Drawn::Gone => line,
            };
            line.link(Link::new(range, href))
        })
        .on_link(
            move |state: &mut crate::State, href: &str, tx: &mut rune::Tx| {
                let text = pressed.references();
                links::press(state, &pressed, text, href, links::follow_pressed, tx)
            },
        )
        .on_link_secondary(
            move |_: &mut crate::State, href: &str, at, tx: &mut rune::Tx| {
                links::press_menu(&menu, menu.references(), href, at, links::follow, tx)
            },
        )
        .key(key)
        .description(format!(
            "added: {}; removed: {}",
            added.join(" "),
            removed.join(" ")
        ))
        .color(t.text_primary)
        .spans(spans)
        .strikes(strikes)
        .wrap();
    let worded = document.references().keys(read_as(worded, Reading::Text));
    ids::pointed(worded, ids::Cards::All)
}

type File<'a> = (&'a Document, &'a Rc<HashMap<String, Option<Image>>>);

fn drawn(source: &str, (document, pictures): File, t: &Tokens) -> El {
    let laid = attn_ui::system::laid_out_as_set(
        crate::markdown::look(t),
        attn_ui::blocks::DOCUMENT,
        None,
        t,
    );
    let read = linked(
        Markdown::new(source.to_owned())
            .dialect(attn_ui::markdown::DIALECT)
            .input_transform(attn_ui::markdown::typeset(source)),
        document.clone(),
        pictures.clone(),
        t,
    )
    .style(laid.style);
    let read =
        attn_ui::system::dress_with_mentions(read, t, ids::is_mention).build(attn_ui::kit(t));
    let read = attn_ui::system::held(read, laid.widest);
    ids::pointed(document.references().keys(read), ids::Cards::All)
}

fn was(source: &str, key: String, file: File, t: &Tokens) -> El {
    edged(
        col().w_full().child(drawn(source, file, t)),
        t.error,
        false,
        t,
    )
    .key(key)
    .role("group")
    .description("removed")
    .w_full()
    .fill(t.error.alpha(0.06))
    .opacity(0.7)
}

pub(super) fn view(
    (tile, key, editor): (&str, &str, bool),
    stop: &ReviewStop,
    file: File,
    (rows, read): (&[ReviewRow], &Blocks),
    (cursor, selected): (Option<usize>, Option<(usize, usize)>),
    marks: &[(i64, &MarkdownAnnotation)],
    t: &Tokens,
) -> El {
    let within = |b: &Block, line: i64| line >= b.from && line <= b.to;
    let unplaced = stop
        .notes
        .iter()
        .filter(|n| {
            !read
                .blocks
                .iter()
                .any(|b| n.now_from > 0 && within(b, n.now_to))
        })
        .map(|n| super::stop::note(n, super::stop::note_indent(), t));
    let shown = read.blocks.iter().enumerate().flat_map(|(i, b)| {
        let keyed = super::stop::row_key(key, i);
        let before = b
            .deleted_before
            .as_deref()
            .map(|d| was(d, format!("{keyed}.deleted"), file, t))
            .map(|deleted| file.0.references().marks(deleted));
        let body = match rewording(b) {
            Some(ops) => col().child(worded(&ops, format!("{keyed}.words"), file.0, t)),
            None => Stack::tight()
                .children(
                    b.was
                        .as_deref()
                        .map(|w| was(w, format!("{keyed}.was"), file, t)),
                )
                .child(drawn(&b.source, file, t)),
        };
        let in_range = b.from <= stop.now_to && b.to >= stop.now_from;
        let edge = if b.changed {
            t.success
        } else if in_range {
            t.border
        } else {
            t.border.alpha(0.0)
        };
        let block = edged(body.w_full(), edge, cursor == Some(i), t)
            .key(keyed.clone())
            .role("group")
            .label(format!(
                "{} block, line{} {}",
                if b.changed { "changed" } else { "unchanged" },
                if b.to > b.from { "s" } else { "" },
                if b.to > b.from {
                    format!("{}–{}", b.from, b.to)
                } else {
                    b.from.to_string()
                }
            ))
            .w_full();
        let block = match selected {
            Some((a, b)) if i >= a && i <= b && cursor != Some(i) => {
                block.fill(t.accent.alpha(0.1))
            }
            _ => block,
        };
        let block = super::prose_press(block, tile, keyed, file.0);
        let notes = stop
            .notes
            .iter()
            .filter(move |n| n.now_from > 0 && within(b, n.now_to))
            .map(|n| super::stop::note(n, super::stop::note_indent(), t));
        let marked = marks
            .iter()
            .filter(move |(at, _)| within(b, *at))
            .map(|(_, m)| super::marks::mark_row(m, t));
        before
            .into_iter()
            .chain(std::iter::once(block))
            .chain(notes)
            .chain(marked)
            .collect::<Vec<_>>()
    });
    let after = read
        .removed_after
        .as_deref()
        .map(|d| was(d, format!("{key}.removed"), file, t))
        .map(|removed| file.0.references().marks(removed));
    let empty = (read.blocks.is_empty() && read.removed_after.is_none())
        .then(|| super::stop::empty(key, t));
    let first = read
        .blocks
        .iter()
        .position(|b| b.from <= stop.now_to && b.to >= stop.now_from)
        .unwrap_or(0);
    let source = super::file_press(
        super::stop::action("source", "↵", format!("{key}.file"), t),
        tile,
        super::stop::row_key(key, first),
    );
    let editor = editor.then(|| {
        let (tile, path) = (tile.to_owned(), stop.path.clone());
        super::stop::action("editor", "o", format!("{key}.editor"), t)
            .label("Open in the editor")
            .on_press(move |state: &mut crate::State, tx: &mut rune::Tx| {
                super::open_in_editor(state, &tile, path.clone(), tx)
            })
    });
    super::stop::card(key, stop, rows, t)
        .child(super::stop::header(
            key,
            stop,
            rows,
            editor.into_iter().chain([source]),
            t,
        ))
        .children(unplaced)
        .children(shown)
        .children(after)
        .children(empty)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: &str, old: Option<i64>, now: Option<i64>, text: &str) -> ReviewRow {
        ReviewRow {
            kind: kind.into(),
            old,
            now,
            text: text.into(),
            ..Default::default()
        }
    }

    fn rows(diff: &str) -> Vec<ReviewRow> {
        let (mut old, mut now) = (0, 0);
        diff.lines()
            .map(|l| {
                let (kind, text) = l.split_at(1);
                match kind {
                    "+" => {
                        now += 1;
                        row("+", None, Some(now), text)
                    }
                    "-" => {
                        old += 1;
                        row("-", Some(old), None, text)
                    }
                    _ => {
                        old += 1;
                        now += 1;
                        row(" ", Some(old), Some(now), text)
                    }
                }
            })
            .collect()
    }

    type Seen = (
        i64,
        i64,
        Kind,
        bool,
        Option<&'static str>,
        Option<&'static str>,
    );

    #[test]
    fn the_blocks_of_a_document_stop() {
        let cases: &[(&str, &[Seen], Option<&str>)] = &[
            (
                " # Title\n \n Same text.",
                &[
                    (1, 1, Kind::Heading(1), false, None, None),
                    (3, 3, Kind::Paragraph, false, None, None),
                ],
                None,
            ),
            (
                " # Title\n \n-Old words here.\n+New words here.",
                &[
                    (1, 1, Kind::Heading(1), false, None, None),
                    (3, 3, Kind::Paragraph, true, Some("Old words here."), None),
                ],
                None,
            ),
            (
                " One.\n \n-Gone.\n-\n Two.",
                &[
                    (1, 1, Kind::Paragraph, false, None, None),
                    (3, 3, Kind::Paragraph, false, None, Some("Gone.")),
                ],
                None,
            ),
            (
                " One.\n \n-Gone at the end.",
                &[(1, 1, Kind::Paragraph, false, None, None)],
                Some("Gone at the end."),
            ),
            (
                " - first\n-- second\n+- second, now longer\n - third",
                &[
                    (1, 1, Kind::ListItem, false, None, None),
                    (2, 2, Kind::ListItem, true, Some("- second"), None),
                    (3, 3, Kind::ListItem, false, None, None),
                ],
                None,
            ),
            (
                " A line\n+that grew\n end.",
                &[(1, 3, Kind::Paragraph, true, Some("A line\nend."), None)],
                None,
            ),
            (
                " ```go\n-x := 1\n+x := 2\n ```",
                &[(1, 3, Kind::Other, true, Some("```go\nx := 1\n```"), None)],
                None,
            ),
            ("-All of it.", &[], Some("All of it.")),
            (
                " [ref]: http://x\n \n-Old.\n+New.",
                &[
                    (1, 1, Kind::Other, false, None, None),
                    (3, 3, Kind::Paragraph, true, Some("Old."), None),
                ],
                None,
            ),
            (
                " A note[^1].\n \n-[^1]: was\n+[^1]: now",
                &[
                    (1, 1, Kind::Paragraph, false, None, None),
                    (3, 3, Kind::Other, true, Some("[^1]: was"), None),
                ],
                None,
            ),
        ];
        for (diff, want, after) in cases {
            let got = blocks(&rows(diff));
            let seen: Vec<_> = got
                .blocks
                .iter()
                .map(|b| {
                    (
                        b.from,
                        b.to,
                        b.kind,
                        b.changed,
                        b.was.clone(),
                        b.deleted_before.clone(),
                    )
                })
                .collect();
            let want: Vec<_> = want
                .iter()
                .map(|(f, t, k, c, w, d)| {
                    (*f, *t, *k, *c, w.map(str::to_owned), d.map(str::to_owned))
                })
                .collect();
            assert_eq!(seen, want, "{diff}");
            assert_eq!(got.removed_after.as_deref(), *after, "{diff}");
        }
    }
}
