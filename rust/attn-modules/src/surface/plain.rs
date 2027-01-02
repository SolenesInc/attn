use attn_markdown::json::{Map, Value};
use attn_markdown::nested::deep;
use attn_rt::golang::filepath;

use super::frame::{ROOT, Refusal, Surface};
use super::read::{self, Json, mismatch, mismatch_of};

// Go's bufio.Scanner refuses a line this long.
const MAX_LINE: usize = 16 << 20;

/// One parsed line or object describing a surface update: either a whole tree in nodes, incremental ops, or a hello
/// handshake. The nodes and each op are kept as they are written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub hello: i64,
    pub app: String,
    pub surface: String,
    pub title: String,
    pub nodes: Option<Vec<u8>>,
    pub ops: Option<Vec<Vec<u8>>>,
}

impl Frame {
    fn has_a_field(&self) -> bool {
        self.nodes.is_some() || self.ops.is_some() || self.hello > 0
    }
}

/// Parses a surface file or stream body into frames, and gives the title. It accepts either a single JSON object
/// (pretty-printed or compact) or JSON Lines, reusing the exact wire shapes a module program writes.
pub fn parse_input(data: &[u8]) -> Result<(Vec<Frame>, String), String> {
    let trimmed = trim_space(data);
    if trimmed.is_empty() {
        return Err("the surface input is empty".into());
    }
    if let Ok(single) = decode_frame(trimmed)
        && single.has_a_field()
    {
        let title = single.title.clone();
        return Ok((vec![single], title));
    }
    let mut frames = Vec::new();
    let mut title = String::new();
    for (number, line) in (1..).zip(trimmed.split(|byte| *byte == b'\n')) {
        if line.len() >= MAX_LINE {
            return Err("bufio.Scanner: token too long".into());
        }
        let line = trim_space(line);
        if line.is_empty() {
            continue;
        }
        let frame = decode_frame(line).map_err(|err| format!("line {number}: {err}"))?;
        if !frame.has_a_field() {
            return Err(format!("line {number}: expected nodes, ops or hello"));
        }
        if title.is_empty() {
            title.clone_from(&frame.title);
        }
        frames.push(frame);
    }
    if frames.is_empty() {
        return Err("the surface input holds no frames".into());
    }
    Ok((frames, title))
}

/// Go's bytes.TrimSpace.
fn trim_space(mut data: &[u8]) -> &[u8] {
    let space = |part: &[u8]| {
        std::str::from_utf8(part)
            .is_ok_and(|text| !text.is_empty() && text.chars().all(char::is_whitespace))
    };
    while let Some(width) = (1..=data.len().min(3)).find(|width| space(&data[..*width])) {
        data = &data[width..];
    }
    while let Some(width) = (1..=data.len().min(3)).find(|width| space(&data[data.len() - width..]))
    {
        data = &data[..data.len() - width];
    }
    data
}

fn decode_frame(raw: &[u8]) -> Result<Frame, String> {
    let (value, more) = read::first(raw)?;
    let frame = frame_of(&value)?;
    if more {
        return Err("unexpected trailing data".into());
    }
    if frame.nodes.is_some() && frame.ops.is_some() {
        return Err("a surface frame gives ops or nodes, not both".into());
    }
    Ok(frame)
}

fn frame_of(found: &Json<'_>) -> Result<Frame, String> {
    let mut frame = Frame::default();
    let fields = match &found.kind {
        read::Kind::Null => return Ok(frame),
        read::Kind::Object(fields) => fields,
        _ => return Err(mismatch(found, "Frame", "", "surface.Frame")),
    };
    for (name, value) in fields {
        let text = |into: &mut String| match &value.kind {
            read::Kind::Null => Ok(()),
            read::Kind::String(text) => {
                into.clone_from(text);
                Ok(())
            }
            _ => Err(mismatch(value, "Frame", name, "string")),
        };
        if read::names(name, "hello") {
            match value.kind {
                read::Kind::Null => {}
                read::Kind::Number => {
                    let number = String::from_utf8_lossy(value.raw);
                    frame.hello = number.parse().map_err(|_| {
                        mismatch_of(&format!("number {number}"), "Frame", name, "int")
                    })?;
                }
                _ => return Err(mismatch(value, "Frame", name, "int")),
            }
        } else if read::names(name, "app") {
            text(&mut frame.app)?;
        } else if read::names(name, "surface") {
            text(&mut frame.surface)?;
        } else if read::names(name, "title") {
            text(&mut frame.title)?;
        } else if read::names(name, "nodes") {
            frame.nodes = Some(value.raw.to_vec());
        } else if read::names(name, "ops") {
            frame.ops = match &value.kind {
                read::Kind::Null => None,
                read::Kind::Array(items) => {
                    Some(items.iter().map(|item| item.raw.to_vec()).collect())
                }
                _ => return Err(mismatch(value, "Frame", name, "[]jsontext.Value")),
            };
        }
    }
    Ok(frame)
}

/// Applies parsed frames to the surface in order, returning any refusals from the catalog check.
pub fn apply_frames(s: &mut Surface, frames: &[Frame]) -> Vec<Refusal> {
    let mut refused = Vec::new();
    for frame in frames {
        match (&frame.nodes, &frame.ops) {
            (Some(_), Some(_)) => {
                refused.push(Refusal::because("a frame gives ops or nodes, not both"));
            }
            (Some(nodes), None) => refused.extend(s.replace(nodes)),
            (None, Some(ops)) => refused.extend(s.apply(ops)),
            (None, None) => {}
        }
    }
    refused
}

impl Surface {
    /// Rewrites relative src paths on media nodes against the folder so the app finds them.
    pub fn resolve_media(&mut self, base: &str) {
        if base.is_empty() {
            return;
        }
        let resolved: Vec<(String, String)> = self
            .nodes
            .iter()
            .filter(|(_, node)| node.kind == "media")
            .filter_map(|(id, node)| {
                let src = node.props.as_ref()?.get("src")?.as_str()?;
                let relative = !src.is_empty() && !filepath::is_abs(src);
                relative.then(|| (id.clone(), filepath::join(&[base, src])))
            })
            .collect();
        for (id, src) in resolved {
            let props = [("src".to_string(), Value::String(src))];
            let _ = self.set(&id, props.into_iter().collect());
        }
    }

    /// The files the surface shows: each media node's src, and each file a node drags out.
    pub fn files(&self) -> Vec<&str> {
        let mut paths = Vec::new();
        for node in self.nodes.values() {
            let prop = |name: &str| node.props.as_ref()?.get(name)?.as_str();
            let shown = prop("src").filter(|_| node.kind == "media");
            let named = shown.into_iter().chain(prop("file"));
            paths.extend(named.filter(|path| !path.is_empty()));
        }
        paths
    }

    /// The number of nodes in the surface.
    pub fn count(&self) -> usize {
        self.nodes.len()
    }

    /// Advances the surface's baseline to its current state so later changes report only what was made after this.
    pub fn commit(&mut self) {
        self.before.clear();
        self.order.clear();
    }

    /// The stored form of all current nodes, matching `<data>/nodes`.
    pub fn snapshot(&self) -> Map {
        self.nodes
            .iter()
            .map(|(id, node)| (id.clone(), node.stored()))
            .collect()
    }
}

/// Renders the surface as plain text, following each kind's plain form in the catalog.
pub fn plain(s: &Surface) -> String {
    let out = blocks(s, ROOT);
    if out.is_empty() {
        return String::new();
    }
    out.join("\n") + "\n"
}

fn blocks(s: &Surface, parent: &str) -> Vec<String> {
    s.children(parent)
        .iter()
        .map(|child| deep(|| plain_node(s, child)))
        .filter(|block| !block.is_empty())
        .collect()
}

fn plain_node(s: &Surface, id: &str) -> String {
    let Some(node) = s.node(id) else {
        return String::new();
    };
    let prop = |key: &str| node.props.as_ref().and_then(|props| props.get(key));
    let text = |key: &str| prop(key).and_then(Value::as_str).unwrap_or_default();
    let flag = |key: &str| prop(key).and_then(Value::as_bool).unwrap_or_default();
    match node.kind.as_str() {
        "row" => {
            let parts: Vec<String> = blocks(s, id)
                .iter()
                .map(|block| block.replace('\n', " "))
                .collect();
            parts.join("  ")
        }
        "col" | "form" => {
            let mut lines = Vec::new();
            if !text("head").is_empty() {
                lines.push(text("head").to_string());
            }
            lines.extend(blocks(s, id));
            if !text("submit").is_empty() {
                lines.push(format!("({})", text("submit")));
            }
            lines.join("\n")
        }
        "card" => {
            let mut lines = vec!["---".to_string()];
            lines.extend(blocks(s, id).iter().map(|block| indent(block, "  ")));
            lines.join("\n")
        }
        "text" | "md" => text("text").to_string(),
        "badge" => format!("[{}]", text("text")),
        "date" => text("value").to_string(),
        "check" => {
            let mark = if flag("checked") { "[x]" } else { "[ ]" };
            match text("label") {
                "" => mark.to_string(),
                label => format!("{mark} {label}"),
            }
        }
        "field" => {
            let value = match text("value") {
                "" => text("placeholder"),
                value => value,
            };
            let line = format!("> {value}");
            match text("label") {
                "" => line,
                label => format!("{label}\n{line}"),
            }
        }
        "button" => format!("({})", text("label")),
        "choice" => {
            let mut lines = Vec::new();
            if !text("label").is_empty() {
                lines.push(text("label").to_string());
            }
            let multiple = flag("multiple");
            let (picked, recommended) = (text("value"), text("recommended"));
            for (i, option) in string_list(prop("options")).into_iter().enumerate() {
                let mark = match (multiple, option == picked) {
                    (false, false) => "( )",
                    (false, true) => "(*)",
                    (true, false) => "[ ]",
                    (true, true) => "[x]",
                };
                let suffix = if !recommended.is_empty() && option == recommended {
                    " (recommended)"
                } else {
                    ""
                };
                lines.push(format!("{}. {mark} {option}{suffix}", i + 1));
            }
            lines.join("\n")
        }
        "steps" => {
            let kids = s.children(id);
            let sections: Vec<String> = kids
                .iter()
                .enumerate()
                .map(|(i, child)| {
                    let header = format!("[{}/{}]", i + 1, kids.len());
                    match deep(|| plain_node(s, child)) {
                        block if block.is_empty() => header,
                        block => format!("{header}\n{block}"),
                    }
                })
                .collect();
            sections.join("\n\n")
        }
        "facts" => {
            let lines: Vec<String> = string_rows(prop("rows"))
                .into_iter()
                .filter_map(|row| match row[..] {
                    [] => None,
                    [one] => Some(one.to_string()),
                    [label, value, ..] => Some(format!("{label}: {value}")),
                })
                .collect();
            lines.join("\n")
        }
        "items" => {
            let mut lines = vec![text("label").to_string()];
            for row in string_rows(prop("rows")) {
                let marked = |(i, line): (usize, &&str)| match i {
                    0 => format!("- {line}"),
                    _ => format!("  {line}"),
                };
                lines.extend(row.iter().enumerate().map(marked));
            }
            lines.join("\n")
        }
        "table" => plain_table(
            text("caption"),
            &string_list(prop("head")),
            &string_rows(prop("rows")),
        ),
        "media" => {
            let label = match text("alt") {
                "" => text("src"),
                alt => alt,
            };
            let line = format!("[media: {label}]");
            match text("caption") {
                "" => line,
                caption => format!("{line}\n{caption}"),
            }
        }
        _ => String::new(),
    }
}

fn indent(text: &str, prefix: &str) -> String {
    let lines: Vec<String> = text
        .split('\n')
        .map(|line| format!("{prefix}{line}"))
        .collect();
    lines.join("\n")
}

fn string_list(value: Option<&Value>) -> Vec<&str> {
    let items = value.and_then(Value::as_array);
    items
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

fn string_rows(value: Option<&Value>) -> Vec<Vec<&str>> {
    let rows = value.and_then(Value::as_array);
    rows.into_iter()
        .flatten()
        .map(|row| string_list(Some(row)))
        .collect()
}

fn plain_table(caption: &str, head: &[&str], rows: &[Vec<&str>]) -> String {
    let columns = rows.iter().map(Vec::len).fold(head.len(), usize::max);
    let mut widths = vec![0; columns];
    for cells in std::iter::once(head).chain(rows.iter().map(Vec::as_slice)) {
        for (width, cell) in widths.iter_mut().zip(cells) {
            *width = cell.chars().count().max(*width);
        }
    }
    let format_row = |cells: &[&str]| {
        let parts: Vec<String> = widths
            .iter()
            .enumerate()
            .map(|(i, width)| {
                let cell = cells.get(i).copied().unwrap_or_default();
                let pad = width.saturating_sub(cell.chars().count());
                format!("{cell}{}", " ".repeat(pad))
            })
            .collect();
        parts.join("  ").trim_end_matches(' ').to_string()
    };
    let mut lines = Vec::new();
    if !caption.is_empty() {
        lines.push(caption.to_string());
    }
    if !head.is_empty() {
        lines.push(format_row(head));
        let separators: Vec<String> = widths
            .iter()
            .map(|width| "-".repeat((*width).max(1)))
            .collect();
        lines.push(separators.join("  "));
    }
    lines.extend(rows.iter().map(|row| format_row(row)));
    lines.join("\n")
}
