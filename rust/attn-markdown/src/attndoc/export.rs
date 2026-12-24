use crate::nested::deep;
use std::collections::HashMap;

use super::doc::{Block, Doc, Run};
use crate::json::Value;

pub fn frontmatter_of(doc: &Doc) -> &str {
    doc.extra
        .get("frontmatter")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

pub fn export_markdown(doc: &Doc) -> String {
    let frontmatter = frontmatter_of(doc);
    let parts = export_blocks(&doc.blocks, 0);
    if parts.is_empty() {
        return frontmatter.to_owned();
    }
    format!("{frontmatter}{}\n", parts.join("\n\n"))
}

fn export_blocks(blocks: &[Block], indent: usize) -> Vec<String> {
    let mut parts = Vec::new();
    for group in blocks.chunk_by(|a, b| a.t == "todo" && b.t == "todo") {
        if group[0].t == "todo" {
            let todos: Vec<String> = group.iter().map(|todo| export_todo(todo, indent)).collect();
            parts.push(todos.join("\n"));
            continue;
        }
        parts.extend(
            group
                .iter()
                .map(|block| export_block(block, indent))
                .filter(|part| !part.is_empty()),
        );
    }
    parts
}

fn string_attr<'a>(block: &'a Block, key: &str) -> &'a str {
    block
        .attrs
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
}

fn int_attr(block: &Block, key: &str) -> Option<i64> {
    block.attrs.get(key).and_then(Value::as_i64)
}

fn bool_attr(block: &Block, key: &str) -> bool {
    block
        .attrs
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or_default()
}

pub fn export_block(block: &Block, indent: usize) -> String {
    deep(|| {
        let kids = || export_blocks(&block.kids, 0).join("\n\n");
        match block.t.as_str() {
            "h1" => format!("# {}", export_single_line_runs(&block.c)),
            "h2" => format!("## {}", export_single_line_runs(&block.c)),
            "h3" => {
                let level = int_attr(block, "level")
                    .filter(|level| (4..=6).contains(level))
                    .unwrap_or(3);
                format!(
                    "{} {}",
                    "#".repeat(level as usize),
                    export_single_line_runs(&block.c)
                )
            }
            "p" => export_prose_runs(&block.c, 0),
            "divider" => "---".to_owned(),
            "code" => export_fenced_code(string_attr(block, "lang"), &block.plain_text()),
            "mermaid" => export_fenced_code("mermaid", &block.plain_text()),
            "image" => format!(
                "![{}]({})",
                escape_markdown_alt(string_attr(block, "alt")),
                string_attr(block, "src")
            ),
            "raw_md" => block.plain_text(),
            "quote" => prefix_blockquote(&kids()),
            "callout" => {
                let tag = callout_alert_tag(string_attr(block, "tone"));
                let inner = kids();
                if inner.is_empty() {
                    format!("> {tag}")
                } else {
                    format!("> {tag}\n{}", prefix_blockquote(&inner))
                }
            }
            "toggle" => {
                let summary = export_single_line_runs(&block.c);
                let inner = kids();
                match (summary.is_empty(), inner.is_empty()) {
                    (true, _) => inner,
                    (false, true) => format!("**{summary}**"),
                    (false, false) => format!("**{summary}**\n\n{inner}"),
                }
            }
            "ul" => export_list(&block.kids, None, indent),
            "ol" => {
                let start = int_attr(block, "start")
                    .filter(|start| *start > 0)
                    .unwrap_or(1);
                export_list(&block.kids, Some(start), indent)
            }
            "todo" => export_todo(block, indent),
            "table" => export_table(block),
            "columns" => {
                let mut parts = Vec::new();
                for column in &block.kids {
                    if column.t == "col" {
                        parts.extend(export_blocks(&column.kids, 0));
                    } else {
                        parts.extend(Some(export_block(column, 0)).filter(|part| !part.is_empty()));
                    }
                }
                parts.join("\n\n")
            }
            "col" => kids(),
            _ => {
                let mut parts = Vec::new();
                parts.extend(Some(export_prose_runs(&block.c, 0)).filter(|text| !text.is_empty()));
                parts.extend(export_blocks(&block.kids, indent));
                parts.join("\n\n")
            }
        }
    })
}

pub fn export_todo(block: &Block, indent: usize) -> String {
    let mark = if bool_attr(block, "checked") {
        "x"
    } else {
        " "
    };
    export_item(block, &format!("- [{mark}] "), indent, indent + 2)
}

fn export_item(item: &Block, prefix: &str, indent: usize, child_indent: usize) -> String {
    deep(|| {
        let line = format!(
            "{}{prefix}{}",
            " ".repeat(indent),
            export_prose_runs(&item.c, child_indent)
        );
        let nested = export_nested_list_kids(&item.kids, child_indent);
        if nested.is_empty() {
            return line;
        }
        format!("{line}\n{nested}")
    })
}

fn export_list(items: &[Block], start: Option<i64>, indent: usize) -> String {
    let mut number = start;
    let mut lines = Vec::new();
    for item in items {
        if item.t == "todo" {
            lines.push(export_todo(item, indent));
            continue;
        }
        let prefix = match &mut number {
            Some(number) => {
                let prefix = format!("{number}. ");
                *number = number.wrapping_add(1);
                prefix
            }
            None => "- ".to_owned(),
        };
        lines.push(export_item(item, &prefix, indent, indent + prefix.len()));
    }
    lines.join("\n")
}

fn export_nested_list_kids(kids: &[Block], indent: usize) -> String {
    let mut lines = Vec::new();
    for kid in kids {
        let is_list = matches!(kid.t.as_str(), "ul" | "ol" | "todo");
        let rendered = export_block(kid, if is_list { indent } else { 0 });
        if rendered.is_empty() {
            continue;
        }
        if is_list {
            lines.push(rendered);
        } else {
            let indent = " ".repeat(indent);
            lines.extend(rendered.split('\n').map(|line| format!("{indent}{line}")));
        }
    }
    lines.join("\n")
}

fn column_order(table: &Block, first: &Block) -> Vec<String> {
    let stored: Option<Vec<String>> = table
        .attrs
        .get("col_order")
        .and_then(Value::as_array)
        .and_then(|ids| {
            ids.iter()
                .map(|id| match id {
                    Value::Null => Some(String::new()),
                    id => id.as_str().map(str::to_owned),
                })
                .collect()
        });
    if let Some(stored) = stored.filter(|ids| !ids.is_empty()) {
        return stored;
    }
    first
        .kids
        .iter()
        .enumerate()
        .map(|(i, cell)| match string_attr(cell, "col") {
            "" => format!("c{}", i + 1),
            id => id.to_owned(),
        })
        .collect()
}

fn column_alignments(table: &Block) -> HashMap<&str, &str> {
    let Some(columns) = table.attrs.get("cols").and_then(Value::as_object) else {
        return HashMap::new();
    };
    columns
        .iter()
        .map(|(id, column)| {
            let align = match column {
                Value::Null => Some(""),
                Value::Object(fields) => match fields.get("align") {
                    None | Some(Value::Null) => Some(""),
                    Some(align) => align.as_str(),
                },
                _ => None,
            };
            align.map(|align| (id.as_str(), align))
        })
        .collect::<Option<_>>()
        .unwrap_or_default()
}

fn table_line(cells: &[&str]) -> String {
    format!("| {} |", cells.join(" | "))
}

fn export_table(table: &Block) -> String {
    let Some(first) = table.kids.first() else {
        return String::new();
    };
    let order = column_order(table, first);
    if order.is_empty() {
        return String::new();
    }
    let alignments = column_alignments(table);
    let rule: Vec<&str> = order
        .iter()
        .map(|id| match alignments.get(id.as_str()) {
            Some(&"center") => ":---:",
            Some(&"right") => "---:",
            _ => "---",
        })
        .collect();
    let format_row = |row: &Block| {
        let mut by_column = HashMap::new();
        for (i, cell) in row.kids.iter().enumerate() {
            let id = match (string_attr(cell, "col"), order.get(i)) {
                ("", Some(id)) => id,
                (id, _) => id,
            };
            by_column.insert(id, format_table_cell(&cell.c));
        }
        let cells: Vec<&str> = order
            .iter()
            .map(|id| {
                by_column
                    .get(id.as_str())
                    .map(String::as_str)
                    .unwrap_or_default()
            })
            .collect();
        table_line(&cells)
    };
    let (header, rows) = if bool_attr(first, "header") {
        (format_row(first), &table.kids[1..])
    } else {
        (table_line(&vec![""; order.len()]), &table.kids[..])
    };
    let mut lines = vec![header, table_line(&rule)];
    lines.extend(rows.iter().map(format_row));
    lines.join("\n")
}

pub fn format_table_cell(runs: &[Run]) -> String {
    export_runs(runs, "\n")
        .replace('|', "\\|")
        .replace('\n', "<br>")
}

fn longest_backtick_run(text: &str) -> usize {
    text.split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default()
}

fn export_fenced_code(language: &str, code: &str) -> String {
    let fence = "`".repeat(3.max(longest_backtick_run(code) + 1));
    if code.is_empty() {
        return format!("{fence}{language}\n{fence}");
    }
    format!("{fence}{language}\n{code}\n{fence}")
}

fn callout_alert_tag(tone: &str) -> &'static str {
    let tone: String = tone
        .chars()
        .filter_map(|c| c.to_lowercase().next())
        .collect();
    match tone.as_str() {
        "warning" => "[!WARNING]",
        "tip" => "[!TIP]",
        "important" => "[!IMPORTANT]",
        "caution" | "danger" | "error" => "[!CAUTION]",
        _ => "[!NOTE]",
    }
}

fn prefix_blockquote(text: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect();
    lines.join("\n")
}

pub fn export_prose_runs(runs: &[Run], continuation_indent: usize) -> String {
    export_runs(runs, &format!("\\\n{}", " ".repeat(continuation_indent)))
}

pub fn export_single_line_runs(runs: &[Run]) -> String {
    export_runs(runs, "<br>")
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Link,
    Strike,
    Bold,
    Italic,
}

#[derive(Clone)]
struct StyledRun<'a> {
    text: &'a str,
    code: bool,
    bold: bool,
    italic: bool,
    strike: bool,
    link: String,
}

impl<'a> StyledRun<'a> {
    fn new(run: &'a Run) -> Self {
        let mut styled = Self {
            text: &run.text,
            code: false,
            bold: false,
            italic: false,
            strike: false,
            link: String::new(),
        };
        for mark in &run.marks {
            let target = mark
                .args
                .first()
                .and_then(Value::as_str)
                .unwrap_or_default();
            match mark.tag.as_str() {
                "code" => styled.code = true,
                "b" => styled.bold = true,
                "i" => styled.italic = true,
                "s" => styled.strike = true,
                "link" if !target.is_empty() => styled.link = target.to_owned(),
                "seed" if !target.is_empty() && styled.link.is_empty() => {
                    styled.link = format!("attn://seed/{target}");
                }
                "doc" if styled.link.is_empty() => styled.link = target.to_owned(),
                _ => {}
            }
        }
        styled
    }

    fn shares(&self, style: Style, other: &Self) -> bool {
        match style {
            Style::Link => !self.link.is_empty() && self.link == other.link,
            Style::Strike => self.strike && other.strike,
            Style::Bold => self.bold && other.bold,
            Style::Italic => self.italic && other.italic,
        }
    }

    fn without(&self, style: Style) -> Self {
        let mut run = self.clone();
        match style {
            Style::Link => run.link.clear(),
            Style::Strike => run.strike = false,
            Style::Bold => run.bold = false,
            Style::Italic => run.italic = false,
        }
        run
    }
}

fn export_runs(runs: &[Run], line_break: &str) -> String {
    let styled: Vec<StyledRun> = runs.iter().map(StyledRun::new).collect();
    export_styled_runs(&styled, line_break)
}

fn export_styled_runs(runs: &[StyledRun], line_break: &str) -> String {
    styled_groups(runs, line_break)
        .map(|(text, _)| text)
        .collect()
}

/// The markdown of each group of runs that share their widest style, with how many runs the group has.
fn styled_groups<'r>(
    mut runs: &'r [StyledRun<'r>],
    line_break: &'r str,
) -> impl Iterator<Item = (String, usize)> + 'r {
    std::iter::from_fn(move || {
        let (text, count) = first_group(runs, line_break)?;
        runs = &runs[count..];
        Some((text, count))
    })
}

fn first_group(runs: &[StyledRun], line_break: &str) -> Option<(String, usize)> {
    let first = runs.first()?;
    let mut widest = None;
    let mut span = 0;
    for style in [Style::Link, Style::Strike, Style::Bold, Style::Italic] {
        let shared = runs
            .iter()
            .take_while(|run| first.shares(style, run))
            .count();
        if shared > span {
            (widest, span) = (Some(style), shared);
        }
    }
    let Some(style) = widest else {
        let text = if first.code {
            wrap_code_span(&first.text.replace('\n', " "))
        } else {
            first.text.replace('\n', line_break)
        };
        return Some((text, 1));
    };
    let inner: Vec<StyledRun> = runs[..span].iter().map(|run| run.without(style)).collect();
    let inner = export_styled_runs(&inner, line_break);
    let text = match style {
        Style::Link => format!("[{inner}]({})", first.link),
        Style::Strike => wrap_inline_delimiter(&inner, "~~"),
        Style::Bold => wrap_inline_delimiter(&inner, "**"),
        Style::Italic => wrap_inline_delimiter(&inner, "*"),
    };
    Some((text, span))
}

/// The markdown that a group of runs became, and where in the block's markdown it stands.
pub struct RunGroup {
    pub start: usize,
    pub runs: std::ops::Range<usize>,
    pub markdown: String,
}

impl RunGroup {
    pub fn end(&self) -> usize {
        self.start + self.markdown.len()
    }
}

pub fn export_run_groups(runs: &[Run], line_break: &str, escape_pipe: bool) -> Vec<RunGroup> {
    let styled: Vec<StyledRun> = runs.iter().map(StyledRun::new).collect();
    let mut groups = Vec::new();
    let (mut start, mut first) = (0, 0);
    for (mut markdown, count) in styled_groups(&styled, line_break) {
        if escape_pipe {
            markdown = markdown.replace('|', "\\|");
        }
        let group = RunGroup {
            start,
            runs: first..first + count,
            markdown,
        };
        (start, first) = (group.end(), first + count);
        groups.push(group);
    }
    groups
}

fn wrap_inline_delimiter(text: &str, delimiter: &str) -> String {
    let blank = [' ', '\t'];
    let inner = text.trim_matches(blank);
    if inner.is_empty() {
        return text.to_owned();
    }
    let lead = &text[..text.len() - text.trim_start_matches(blank).len()];
    let trail = &text[text.trim_end_matches(blank).len()..];
    format!("{lead}{delimiter}{inner}{delimiter}{trail}")
}

fn wrap_code_span(text: &str) -> String {
    let ticks = "`".repeat(longest_backtick_run(text) + 1);
    let touches_tick = text.starts_with('`') || text.ends_with('`');
    let loses_spaces =
        text.starts_with(' ') && text.ends_with(' ') && !text.trim_matches(' ').is_empty();
    if touches_tick || loses_spaces {
        return format!("{ticks} {text} {ticks}");
    }
    format!("{ticks}{text}{ticks}")
}

fn escape_markdown_alt(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}
