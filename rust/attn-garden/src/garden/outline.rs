use std::collections::BTreeSet;
use std::sync::LazyLock;

use attn_protocol::go_values::{REFUSAL_INVALID_INPUT, REFUSAL_NOT_FOUND};
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use regex::Regex;

use super::{Refusable, refuse};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutlinePart {
    pub heading: String,
    pub bytes: usize,
    pub ids: Vec<String>,
}

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is valid")
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(#{1,6})[ \t]+(.*?)[ \t]*$"));
static ITEM_ID: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^(?:[-*+][ \t]+)?\**([A-Z][0-9]+)\**[.:)][ \t*]"));
static LIST_MARKER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:[-*+]|[0-9]+[.)])[ \t]"));
static ID_REF: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[A-Za-z][0-9]+$"));

struct Line<'a> {
    text: &'a str,
    in_fence: bool,
    heading: Option<(usize, &'a str)>,
    id: &'a str,
}

impl Line<'_> {
    fn blank(&self) -> bool {
        self.text.trim().is_empty()
    }

    fn indented(&self) -> bool {
        self.text.starts_with([' ', '\t'])
    }

    fn starts_list_item(&self) -> bool {
        LIST_MARKER.is_match(self.text)
    }
}

fn lines_of(body: &str) -> Vec<Line<'_>> {
    let mut fence = None;
    let lines = body.split('\n').map(|text| {
        let mut line = Line {
            text,
            in_fence: false,
            heading: None,
            id: "",
        };
        let content = text.trim_end_matches('\r');
        let trimmed = content.trim_start_matches([' ', '\t']);
        if let Some(open) = fence {
            line.in_fence = true;
            if trimmed.starts_with(open) {
                fence = None;
            }
            return line;
        }
        fence = ["```", "~~~"]
            .into_iter()
            .find(|mark| trimmed.starts_with(mark));
        if fence.is_some() {
            return line;
        }
        if let Some(found) = HEADING.captures(content) {
            let (_, [marks, heading]) = found.extract();
            line.heading = Some((marks.len(), heading));
        } else if let Some(found) = ITEM_ID.captures(content) {
            let (_, [id]) = found.extract();
            line.id = id;
        }
        line
    });
    lines.collect()
}

struct Part<'a> {
    heading: &'a str,
    start: usize,
    end: usize,
}

fn parts_of<'a>(lines: &[Line<'a>]) -> Vec<Part<'a>> {
    let mut parts: Vec<Part> = Vec::new();
    for (start, line) in lines.iter().enumerate() {
        let Some((1 | 2, heading)) = line.heading else {
            continue;
        };
        if let Some(before) = parts.last_mut() {
            before.end = start;
        }
        let end = lines.len();
        parts.push(Part {
            heading,
            start,
            end,
        });
    }
    parts
}

fn join(lines: &[Line]) -> String {
    let texts: Vec<&str> = lines.iter().map(|line| line.text).collect();
    let text = texts.join("\n");
    text.trim_end_matches(['\r', '\n', '\t', ' ']).into()
}

/// The parts of a body under its first two levels of headings, with the ids of the items in each.
pub fn outline(body: &str) -> Vec<OutlinePart> {
    let lines = lines_of(body);
    outline_of(&lines, &parts_of(&lines))
}

fn outline_of(lines: &[Line], parts: &[Part]) -> Vec<OutlinePart> {
    let parts = parts.iter().map(|part| {
        let mut ids: Vec<String> = Vec::new();
        for line in &lines[part.start + 1..part.end] {
            if !line.id.is_empty() && !ids.iter().any(|id| id == line.id) {
                ids.push(line.id.into());
            }
        }
        OutlinePart {
            heading: part.heading.into(),
            bytes: join(&lines[part.start..part.end]).len(),
            ids,
        }
    });
    parts.collect()
}

/// One part of a body, by its heading or the start of it, or the items that start with an id.
pub fn section(body: &str, reference: &str) -> Refusable<String> {
    let reference = reference.trim();
    let lines = lines_of(body);
    let parts = parts_of(&lines);
    let inventory = || describe(&outline_of(&lines, &parts));
    let text = |part: &Part| join(&lines[part.start..part.end]);
    if ID_REF.is_match(reference) {
        let id = reference.to_ascii_uppercase();
        let items = items_starting_with(&lines, &parts, &id);
        if !items.is_empty() {
            return Ok(items);
        }
        return refuse(
            REFUSAL_NOT_FOUND,
            format!("no item starts with {id}; the parts are: {}", inventory()),
        );
    }
    if let Some(part) = parts
        .iter()
        .find(|part| equal_fold(part.heading, reference))
    {
        return Ok(text(part));
    }
    let start = to_lower(reference);
    let begun = |part: &&Part| !start.is_empty() && to_lower(part.heading).starts_with(&start);
    let begun: Vec<&Part> = parts.iter().filter(begun).collect();
    match &begun[..] {
        [part] => Ok(text(part)),
        [] => refuse(
            REFUSAL_NOT_FOUND,
            format!(
                "no part matches {}; the parts are: {}",
                quote(reference),
                inventory()
            ),
        ),
        several => {
            let headings: Vec<&str> = several.iter().map(|part| part.heading).collect();
            refuse(
                REFUSAL_INVALID_INPUT,
                format!(
                    "{} begins {} headings: {}; give more of the one you want",
                    quote(reference),
                    several.len(),
                    headings.join(", ")
                ),
            )
        }
    }
}

fn items_starting_with(lines: &[Line], parts: &[Part], id: &str) -> String {
    let mut blocks = Vec::new();
    let mut last_heading = None;
    for (at, line) in lines.iter().enumerate() {
        if line.id != id {
            continue;
        }
        let part = parts
            .iter()
            .find(|part| part.start < at && at < part.end)
            .map(|part| part.start);
        if let Some(start) = part.filter(|_| part != last_heading) {
            blocks.push(lines[start].text.to_string());
            last_heading = part;
        }
        blocks.push(join(&lines[at..item_end(lines, at)]));
    }
    blocks.join("\n\n")
}

fn item_end(lines: &[Line], start: usize) -> usize {
    let in_list = lines[start].starts_list_item();
    for (at, line) in lines.iter().enumerate().skip(start + 1) {
        if line.in_fence {
            continue;
        }
        if line.heading.is_some() || !line.id.is_empty() {
            return at;
        }
        if line.blank() || line.indented() {
            continue;
        }
        let starts_list = line.starts_list_item();
        if in_list && starts_list {
            return at;
        }
        if lines[at - 1].blank() && (in_list || !starts_list) {
            return at;
        }
    }
    lines.len()
}

fn describe(outline: &[OutlinePart]) -> String {
    if outline.is_empty() {
        return "none, the body has no headings".into();
    }
    let parts = outline.iter().map(|part| match id_ranges(&part.ids) {
        ids if ids.is_empty() => part.heading.clone(),
        ids => format!("{} {ids}", part.heading),
    });
    parts.collect::<Vec<_>>().join(" · ")
}

/// The ids by letter, with three or more in a row as a range.
fn id_ranges(ids: &[String]) -> String {
    let mut by_letter: Vec<(&str, BTreeSet<i64>)> = Vec::new();
    for id in ids {
        let (letter, number) = id.split_at(1);
        let Ok(number) = number.parse() else {
            continue;
        };
        match by_letter.iter_mut().find(|(known, _)| *known == letter) {
            Some((_, numbers)) => {
                numbers.insert(number);
            }
            None => by_letter.push((letter, BTreeSet::from([number]))),
        }
    }
    let mut ranges = Vec::new();
    for (letter, numbers) in by_letter {
        let mut runs: Vec<(i64, i64)> = Vec::new();
        for number in numbers {
            match runs.last_mut() {
                Some((_, last)) if *last + 1 == number => *last = number,
                _ => runs.push((number, number)),
            }
        }
        for (first, last) in runs {
            match last - first {
                0 => ranges.push(format!("{letter}{first}")),
                1 => ranges.extend([format!("{letter}{first}"), format!("{letter}{last}")]),
                _ => ranges.push(format!("{letter}{first}–{letter}{last}")),
            }
        }
    }
    ranges.join(", ")
}
