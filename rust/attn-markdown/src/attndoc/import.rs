use crate::nested::deep;
use sha2::{Digest, Sha256};

use super::doc::{Block, Doc, Mark, Run, SCHEMA_VERSION};
use crate::goldmark::{self, Alignment, Kind, NodeId, Tree, decode_rune, is_punct, look_up_entity};
use crate::json::{Map, Value, json};

pub fn import_markdown(markdown: &str) -> Doc {
    let (frontmatter, body) = split_leading_frontmatter(markdown.as_bytes());
    Doc {
        v: SCHEMA_VERSION,
        page: None,
        blocks: blocks_of(body),
        extra: frontmatter
            .map(|text| ("frontmatter".to_owned(), Value::String(go_string(text))))
            .into_iter()
            .collect(),
    }
}

/// Reads a --- section at the top as text of the document.
pub fn import_blocks(markdown: &str) -> Vec<Block> {
    blocks_of(markdown.as_bytes())
}

fn blocks_of(source: &[u8]) -> Vec<Block> {
    let document = goldmark::parse(source);
    let importer = Importer {
        source,
        tree: &document.tree,
        seed_hash: hex(&Sha256::digest(source)[..8]),
    };
    importer.convert_children(document.root, "")
}

/// The front matter with the blank lines after it, and the text that follows.
pub fn split_frontmatter(markdown: &str) -> Option<(&str, &str)> {
    let (frontmatter, _) = split_leading_frontmatter(markdown.as_bytes());
    Some(markdown.split_at(frontmatter?.len()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn go_string(bytes: &[u8]) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.to_owned();
    }
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    while !rest.is_empty() {
        let (rune, size) = decode_rune(rest);
        out.push(rune);
        rest = &rest[size..];
    }
    out
}

struct Importer<'a> {
    source: &'a [u8],
    tree: &'a Tree,
    seed_hash: String,
}

fn attrs<const N: usize>(entries: [(&str, Value); N]) -> Map {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

impl Importer<'_> {
    fn block(&self, path: &str, t: &str) -> Block {
        let digest = Sha256::digest(format!("{}:{path}", self.seed_hash));
        Block::new(format!("b_{}", hex(&digest[..4])), t)
    }

    fn convert_children(&self, parent: NodeId, prefix: &str) -> Vec<Block> {
        let mut out = Vec::new();
        for (i, node) in self.tree.children(parent).enumerate() {
            let path = if prefix.is_empty() {
                i.to_string()
            } else {
                format!("{prefix}.{i}")
            };
            out.extend(self.convert_node(node, &path));
        }
        out
    }

    fn convert_node(&self, node: NodeId, path: &str) -> Vec<Block> {
        deep(|| {
            let block = |t: &str| self.block(path, t);
            vec![match self.tree.kind(node) {
                &Kind::Heading { level } => Block {
                    attrs: if level > 3 {
                        attrs([("level", json!(level))])
                    } else {
                        Map::new()
                    },
                    c: self.collect_runs(node),
                    ..block(match level {
                        1 => "h1",
                        2 => "h2",
                        _ => "h3",
                    })
                },
                Kind::Paragraph => match self.single_image(node) {
                    Some(image) => image_block(block("image"), image, self),
                    None => Block {
                        c: self.collect_runs(node),
                        ..block("p")
                    },
                },
                Kind::TextBlock => Block {
                    c: self.collect_runs(node),
                    ..block("p")
                },
                Kind::FencedCodeBlock { info } => {
                    let info = info
                        .map(|info| info.value(self.source).into_owned())
                        .unwrap_or_default();
                    let language = info.split(|&b| b == b' ').next().unwrap_or_default();
                    let language = go_string(language).trim().to_owned();
                    let c = plain_run(self.lines_text(node));
                    if equal_fold_mermaid(&language) {
                        Block {
                            c,
                            ..block("mermaid")
                        }
                    } else {
                        Block {
                            attrs: if language.is_empty() {
                                Map::new()
                            } else {
                                attrs([("lang", json!(language))])
                            },
                            c,
                            ..block("code")
                        }
                    }
                }
                Kind::CodeBlock => Block {
                    c: plain_run(self.lines_text(node)),
                    ..block("code")
                },
                Kind::ThematicBreak => block("divider"),
                Kind::Blockquote => match self.callout(node, path) {
                    Some((tone, kids)) => Block {
                        attrs: attrs([("tone", json!(tone))]),
                        kids: kids.into(),
                        ..block("callout")
                    },
                    None => Block {
                        kids: self.convert_children(node, path).into(),
                        ..block("quote")
                    },
                },
                &Kind::List { marker, start, .. } => {
                    let ordered = matches!(marker, b'.' | b')');
                    let items: Vec<NodeId> = self.tree.children(node).collect();
                    let is_todo = |&item: &NodeId| !ordered && self.has_task_check_box(item);
                    let all_todo = !items.is_empty() && items.iter().all(is_todo);
                    let kids: Vec<_> = items
                        .iter()
                        .enumerate()
                        .map(|(i, item)| {
                            self.convert_item(*item, &format!("{path}.{i}"), is_todo(item))
                        })
                        .collect();
                    if all_todo {
                        return kids;
                    }
                    Block {
                        attrs: if ordered && start != 1 {
                            attrs([("start", json!(start))])
                        } else {
                            Map::new()
                        },
                        kids: kids.into(),
                        ..block(if ordered { "ol" } else { "ul" })
                    }
                }
                Kind::Table { alignments } => self.convert_table(node, alignments, path),
                Kind::HtmlBlock { closure, .. } => {
                    let mut raw = self.raw_lines(node);
                    if let Some(closure) = closure {
                        raw.extend_from_slice(&closure.value(self.source));
                    }
                    Block {
                        c: plain_run(go_string(&raw).trim_end_matches('\n').to_owned()),
                        ..block("raw_md")
                    }
                }
                _ => {
                    let raw = self.lines_text(node).trim_end_matches('\n').to_owned();
                    if raw.is_empty() {
                        return Vec::new();
                    }
                    Block {
                        c: plain_run(raw),
                        ..block("raw_md")
                    }
                }
            }]
        })
    }

    fn callout(&self, quote: NodeId, path: &str) -> Option<(&'static str, Vec<Block>)> {
        let first = self.tree.first_child(quote)?;
        if !matches!(self.tree.kind(first), Kind::Paragraph) {
            return None;
        }
        let runs = self.collect_runs(first);
        let plain = plain_text(&runs);
        let (tone, rest) = cut_callout_marker(&plain)?;
        let mut kids = Vec::new();
        let mut index = 0;
        if !rest.trim().is_empty() {
            let c = trim_leading_marker(&runs, plain.len() - rest.len());
            if !c.is_empty() {
                kids.push(Block {
                    c,
                    ..self.block(&format!("{path}.0"), "p")
                });
                index = 1;
            }
        }
        for sibling in self.tree.children(quote).skip(1) {
            kids.extend(self.convert_node(sibling, &format!("{path}.{index}")));
            index += 1;
        }
        Some((tone, kids))
    }

    fn check_box(&self, block: NodeId) -> Option<bool> {
        match self.tree.kind(self.tree.first_child(block)?) {
            Kind::TaskCheckBox { checked } => Some(*checked),
            _ => None,
        }
    }

    fn has_task_check_box(&self, item: NodeId) -> bool {
        self.tree
            .first_child(item)
            .is_some_and(|first| self.check_box(first).is_some())
    }

    fn convert_item(&self, item: NodeId, path: &str, todo: bool) -> Block {
        deep(|| {
            let mut block = self.block(path, if todo { "todo" } else { "li" });
            let mut checked = false;
            for (i, child) in self.tree.children(item).enumerate() {
                if i == 0 && matches!(self.tree.kind(child), Kind::Paragraph | Kind::TextBlock) {
                    block.c = self.collect_runs(child);
                    if todo {
                        checked = self.check_box(child).unwrap_or(false);
                        block.c = trim_leading_space(block.c);
                    }
                    continue;
                }
                block
                    .kids
                    .extend(self.convert_node(child, &format!("{path}.{i}")));
            }
            if todo {
                block.attrs = attrs([("checked", json!(checked))]);
            }
            block
        })
    }

    fn convert_table(&self, table: NodeId, alignments: &[Alignment], path: &str) -> Block {
        let count = alignments.len();
        let columns: Vec<String> = (1..=count).map(|i| format!("c{i}")).collect();
        let mut cols = Map::new();
        for (i, alignment) in alignments.iter().enumerate() {
            let width = 100 / count + usize::from(i < 100 % count);
            let mut column = attrs([("w", json!(width))]);
            let align = match alignment {
                Alignment::None => None,
                Alignment::Left => Some("left"),
                Alignment::Center => Some("center"),
                Alignment::Right => Some("right"),
            };
            if let Some(align) = align {
                column.insert("align".to_owned(), json!(align));
            }
            cols.insert(columns[i].clone(), Value::Object(column));
        }
        let row = |(r, row): (usize, NodeId)| {
            let path = format!("{path}.r{r}");
            let cells = self.tree.children(row).enumerate().map(|(c, cell)| Block {
                attrs: attrs([("col", json!(format!("c{}", c + 1)))]),
                c: self.collect_runs(cell),
                ..self.block(&format!("{path}.c{c}"), "td")
            });
            Block {
                attrs: if matches!(self.tree.kind(row), Kind::TableHeader) {
                    attrs([("header", json!(true))])
                } else {
                    Map::new()
                },
                kids: cells.collect(),
                ..self.block(&path, "tr")
            }
        };
        Block {
            kids: self.tree.children(table).enumerate().map(row).collect(),
            attrs: attrs([("col_order", json!(columns)), ("cols", Value::Object(cols))]),
            ..self.block(path, "table")
        }
    }

    fn single_image(&self, paragraph: NodeId) -> Option<NodeId> {
        let first = self.tree.first_child(paragraph)?;
        (self.tree.child_count(paragraph) == 1
            && matches!(self.tree.kind(first), Kind::Image { .. }))
        .then_some(first)
    }

    fn raw_lines(&self, node: NodeId) -> Vec<u8> {
        let mut out = Vec::new();
        for line in self.tree.lines(node) {
            out.extend_from_slice(&line.value(self.source));
        }
        out
    }

    fn lines_text(&self, node: NodeId) -> String {
        let raw = self.raw_lines(node);
        go_string(raw.strip_suffix(b"\n").unwrap_or(&raw))
    }

    fn collect_runs(&self, node: NodeId) -> Vec<Run> {
        let mut runs = Vec::new();
        self.walk_inline(node, &mut Vec::new(), &mut runs);
        coalesce_runs(runs)
    }

    fn walk_inline(&self, parent: NodeId, marks: &mut Vec<Mark>, out: &mut Vec<Run>) {
        deep(|| {
            for child in self.tree.children(parent) {
                let mark = match self.tree.kind(child) {
                    Kind::TaskCheckBox { .. } => continue,
                    Kind::Text(text) => {
                        let raw = text.segment.value(self.source);
                        let value = if text.raw {
                            go_string(&raw)
                        } else {
                            unescape_markdown_text(&raw)
                        };
                        push_run(out, value, marks);
                        if text.hard_line_break {
                            push_run(out, "\n".to_owned(), marks);
                        } else if text.soft_line_break {
                            push_run(out, " ".to_owned(), marks);
                        }
                        continue;
                    }
                    Kind::RawHtml { segments } => {
                        let raw: Vec<u8> = segments
                            .iter()
                            .flat_map(|segment| segment.value(self.source).into_owned())
                            .collect();
                        let raw = go_string(&raw);
                        let raw = if is_br_tag(raw.trim()) {
                            "\n".to_owned()
                        } else {
                            raw
                        };
                        push_run(out, raw, marks);
                        continue;
                    }
                    Kind::CodeSpan => {
                        let code: Vec<u8> = self
                            .tree
                            .children(child)
                            .filter_map(|text| match self.tree.kind(text) {
                                Kind::Text(text) => {
                                    Some(text.segment.value(self.source).into_owned())
                                }
                                _ => None,
                            })
                            .flatten()
                            .collect();
                        marks.push(tagged("code"));
                        push_run(out, go_string(&code), marks);
                        marks.pop();
                        continue;
                    }
                    Kind::AutoLink { value, protocol } => {
                        let label = go_string(&value.value(self.source));
                        let url = match protocol {
                            Some(protocol) => format!("{protocol}://{label}"),
                            None => label.clone(),
                        };
                        marks.push(link_mark(url));
                        push_run(out, label, marks);
                        marks.pop();
                        continue;
                    }
                    Kind::Image { destination } => {
                        let destination = go_string(destination);
                        let alt = plain_text(&self.collect_runs(child)).trim().to_owned();
                        marks.push(link_mark(destination.clone()));
                        push_run(out, if alt.is_empty() { destination } else { alt }, marks);
                        marks.pop();
                        continue;
                    }
                    Kind::Emphasis { level: 2 } => tagged("b"),
                    Kind::Emphasis { .. } => tagged("i"),
                    Kind::Strikethrough => tagged("s"),
                    Kind::Link { destination } => link_mark(go_string(destination)),
                    _ => {
                        self.walk_inline(child, marks, out);
                        continue;
                    }
                };
                marks.push(mark);
                self.walk_inline(child, marks, out);
                marks.pop();
            }
        })
    }
}

fn image_block(block: Block, image: NodeId, importer: &Importer) -> Block {
    let Kind::Image { destination } = importer.tree.kind(image) else {
        return block;
    };
    let mut attrs = attrs([("src", json!(go_string(destination)))]);
    let alt = plain_text(&importer.collect_runs(image));
    let alt = alt.trim();
    if !alt.is_empty() {
        attrs.insert("alt".to_owned(), json!(alt));
    }
    Block { attrs, ..block }
}

fn equal_fold_mermaid(language: &str) -> bool {
    language.eq_ignore_ascii_case("mermaid")
}

fn is_br_tag(tag: &str) -> bool {
    let Some(rest) = tag
        .get(..3)
        .filter(|open| open.eq_ignore_ascii_case("<br"))
        .map(|_| &tag[3..])
    else {
        return false;
    };
    matches!(
        rest.trim_start_matches(['\t', '\n', '\u{c}', '\r', ' ']),
        ">" | "/>"
    )
}

fn tagged(tag: &str) -> Mark {
    Mark {
        tag: tag.to_owned(),
        args: Vec::new(),
    }
}

fn link_mark(destination: String) -> Mark {
    Mark {
        tag: "link".to_owned(),
        args: vec![Value::String(destination)],
    }
}

fn push_run(out: &mut Vec<Run>, text: String, marks: &[Mark]) {
    out.push(Run {
        text,
        marks: marks.to_vec(),
    });
}

fn plain_text(runs: &[Run]) -> String {
    runs.iter().map(|run| run.text.as_str()).collect()
}

fn plain_run(text: String) -> Vec<Run> {
    if text.is_empty() {
        return Vec::new();
    }
    vec![Run {
        text,
        marks: Vec::new(),
    }]
}

pub fn coalesce_runs(runs: Vec<Run>) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for run in runs.into_iter().filter(|run| !run.text.is_empty()) {
        match out.last_mut() {
            Some(last) if last.marks == run.marks => last.text.push_str(&run.text),
            _ => out.push(run),
        }
    }
    out
}

fn trim_leading_space(runs: Vec<Run>) -> Vec<Run> {
    let mut rest = runs
        .into_iter()
        .skip_while(|run| run.text.trim_start_matches([' ', '\t']).is_empty());
    let Some(mut first) = rest.next() else {
        return Vec::new();
    };
    first.text = first.text.trim_start_matches([' ', '\t']).to_owned();
    std::iter::once(first).chain(rest).collect()
}

fn trim_leading_marker(runs: &[Run], drop: usize) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    let mut remaining = drop;
    for run in runs {
        if remaining >= run.text.len() {
            remaining -= run.text.len();
            continue;
        }
        let mut text = &run.text[remaining..];
        remaining = 0;
        if out.is_empty() {
            text = text.trim_start_matches([' ', '\n']);
        }
        if !text.is_empty() {
            push_run(&mut out, text.to_owned(), &run.marks);
        }
    }
    out
}

fn cut_callout_marker(text: &str) -> Option<(&'static str, &str)> {
    [
        ("[!NOTE]", "info"),
        ("[!TIP]", "tip"),
        ("[!IMPORTANT]", "important"),
        ("[!WARNING]", "warning"),
        ("[!CAUTION]", "caution"),
    ]
    .into_iter()
    .find_map(|(prefix, tone)| {
        let marker = text.get(..prefix.len())?;
        let after = &text[prefix.len()..];
        (marker.eq_ignore_ascii_case(prefix)
            && (after.is_empty() || after.starts_with(['\n', ' '])))
        .then(|| (tone, after.trim_start_matches([' ', '\n'])))
    })
}

fn unescape_markdown_text(source: &[u8]) -> String {
    if !source.iter().any(|b| matches!(b, b'\\' | b'&')) {
        return go_string(source);
    }
    let mut out = Vec::with_capacity(source.len());
    let mut i = 0;
    while i < source.len() {
        match source[i] {
            b'\\' if source.get(i + 1).is_some_and(|&next| is_punct(next)) => {
                out.push(source[i + 1]);
                i += 2;
            }
            b'&' => match resolve_html_entity(&source[i..]) {
                Some((resolved, consumed)) => {
                    out.extend_from_slice(resolved.as_bytes());
                    i += consumed;
                }
                None => {
                    out.push(b'&');
                    i += 1;
                }
            },
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    go_string(&out)
}

fn resolve_html_entity(text: &[u8]) -> Option<(String, usize)> {
    let window = &text[1..text.len().min(36)];
    let semicolon = window.iter().position(|&b| b == b';')?;
    let consumed = semicolon + 2;
    let body = &window[..semicolon];
    let number = |digits: &[u8], radix, longest| {
        if digits.is_empty()
            || digits.len() > longest
            || !digits.iter().all(|&b| (b as char).is_digit(radix))
        {
            return None;
        }
        let value = u32::from_str_radix(std::str::from_utf8(digits).ok()?, radix).ok()?;
        let rune = char::from_u32(value).filter(|&rune| rune != '\0');
        Some((rune.unwrap_or('\u{fffd}').to_string(), consumed))
    };
    match body {
        [b'#', b'x' | b'X', digits @ ..] => number(digits, 16, 6),
        [b'#', digits @ ..] => number(digits, 10, 7),
        _ => look_up_entity(body).map(|resolved| (resolved.to_owned(), consumed)),
    }
}

fn next_line(text: &[u8], start: usize) -> (&[u8], usize) {
    match text[start..].iter().position(|&b| b == b'\n') {
        Some(end) => (&text[start..start + end], start + end + 1),
        None => (&text[start..], text.len()),
    }
}

fn is_fence(mut line: &[u8]) -> bool {
    while let Some(rest) = line.strip_suffix(b"\r") {
        line = rest;
    }
    line == b"---"
}

fn split_leading_frontmatter(text: &[u8]) -> (Option<&[u8]>, &[u8]) {
    let whole = (None, text);
    let (first, after_open) = next_line(text, 0);
    if after_open == first.len() || !is_fence(first) {
        return whole;
    }
    let mut offset = after_open;
    loop {
        let (line, next) = next_line(text, offset);
        if is_fence(line) {
            if !looks_like_yaml_frontmatter(&text[after_open..offset]) {
                return whole;
            }
            let mut body = next;
            while body < text.len() {
                let (line, after) = next_line(text, body);
                if !go_string(line).trim().is_empty() {
                    break;
                }
                body = after;
            }
            return (Some(&text[..body]), &text[body..]);
        }
        if next == text.len() {
            return whole;
        }
        offset = next;
    }
}

fn looks_like_yaml_frontmatter(frontmatter: &[u8]) -> bool {
    let frontmatter = go_string(frontmatter);
    if frontmatter.trim().is_empty() {
        return true;
    }
    let mut has_key = false;
    for line in frontmatter.split('\n') {
        let line = line.trim_end_matches('\r');
        if line.trim().is_empty() || line.starts_with([' ', '\t', '#']) {
            continue;
        }
        let Some((key, rest)) = line.split_once(':') else {
            return false;
        };
        let named = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
        if key.is_empty()
            || !key.chars().all(named)
            || !(rest.is_empty() || rest.starts_with([' ', '\t']))
        {
            return false;
        }
        has_key = true;
    }
    has_key
}
