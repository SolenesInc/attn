use std::sync::LazyLock;

use attn_protocol::ReviewProblem;
use attn_rt::golang::filepath::{clean, is_abs};
use attn_rt::golang::quote;
use attn_rt::golang::text::equal_fold;
use regex::Regex;

pub const FRAME_BRIEF: &str = "brief";
pub const FRAME_WALKTHROUGH: &str = "walkthrough";
pub const FRAME_MAP: &str = "map";

#[derive(Clone, Debug, Default)]
pub(super) struct Field {
    pub(super) key: String,
    pub(super) value: String,
    pub(super) line: i64,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Frontmatter {
    fields: Vec<Field>,
    /// The lines before the text, or 0 without a frontmatter.
    pub(super) body_start: usize,
}

impl Frontmatter {
    pub(super) fn get(&self, key: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.key == key)
    }

    /// The value of a key, or nothing.
    pub(super) fn value(&self, key: &str) -> &str {
        self.get(key).map_or("", |field| &field.value)
    }

    /// The key, when its value is an absolute path.
    pub(super) fn absolute(&self, key: &str) -> Option<&Field> {
        self.get(key).filter(|field| is_abs(&field.value))
    }
}

#[derive(Debug, Default)]
pub(super) struct Document {
    pub(super) meta: Frontmatter,
    pub(super) stops: Vec<Stop>,
    pub(super) flows: Vec<Flow>,
    pub(super) not_shown: Vec<NotShown>,
    pub(super) problems: Vec<ReviewProblem>,
}

#[derive(Clone, Debug)]
pub(super) struct Stop {
    pub(super) line: i64,
    pub(super) path: String,
    pub(super) from: i64,
    pub(super) to: i64,
    pub(super) notes: Vec<Note>,
}

#[derive(Clone, Debug)]
pub(super) struct Note {
    pub(super) line: i64,
    pub(super) from: i64,
    pub(super) to: i64,
    pub(super) look: bool,
    pub(super) text: String,
}

#[derive(Debug, Default)]
pub(super) struct Flow {
    pub(super) line: i64,
    start: i64,
    /// What the diagram's fence says after `mermaid`: `before`, `after` or something else.
    pub(super) side: String,
    pub(super) is_undrawable: bool,
    pub(super) participants: Vec<Participant>,
    pub(super) messages: Vec<Message>,
    pub(super) note: Option<Caption>,
    pub(super) groups: Vec<Group>,
    open: Vec<Group>,
}

#[derive(Clone, Debug)]
pub(super) struct Caption {
    line: i64,
    pub(super) text: String,
}

/// A block, such as `alt`, or a section of one, such as `else`.
#[derive(Clone, Debug)]
pub(super) struct Group {
    pub(super) line: i64,
    pub(super) kind: String,
    pub(super) label: String,
    /// The lines of the first and the last message in it.
    pub(super) messages: Option<(i64, i64)>,
    /// The line of the block that a section divides.
    pub(super) block: Option<i64>,
}

#[derive(Clone, Debug)]
pub(super) struct Participant {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) is_actor: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Message {
    pub(super) line: i64,
    pub(super) from: String,
    pub(super) to: String,
    pub(super) arrow: String,
    pub(super) text: String,
    pub(super) stop: Option<(i64, Range)>,
    pub(super) note: Option<Caption>,
    /// The line of the innermost block or section that holds it.
    section: Option<i64>,
}

#[derive(Clone, Debug)]
pub(super) struct Range {
    pub(super) path: String,
    pub(super) from: i64,
    pub(super) to: i64,
}

#[derive(Clone, Debug)]
pub(super) struct NotShown {
    pub(super) line: i64,
    pub(super) path: String,
    pub(super) reason: String,
}

pub(super) fn split_lines(text: &str) -> Vec<&str> {
    match text {
        "" => Vec::new(),
        _ => text
            .strip_suffix('\n')
            .unwrap_or(text)
            .split('\n')
            .collect(),
    }
}

pub(super) fn parse_frontmatter(lines: &[&str]) -> Frontmatter {
    let mut meta = Frontmatter::default();
    if lines.first().is_none_or(|line| line.trim() != "---") {
        return meta;
    }
    for (i, line) in lines.iter().enumerate().skip(1) {
        if line.trim() == "---" {
            meta.body_start = i + 1;
            return meta;
        }
        if let Some((key, value)) = line.split_once(':') {
            meta.fields.push(Field {
                key: key.trim().into(),
                value: value.trim().into(),
                line: number(i),
            });
        }
    }
    Frontmatter::default()
}

pub(super) fn frontmatter(text: &str) -> Frontmatter {
    parse_frontmatter(&split_lines(text))
}

pub fn is_review(text: &str) -> bool {
    frontmatter(text).value("attn") == "review"
}

/// The line that a reader counts for an index.
fn number(index: usize) -> i64 {
    index as i64 + 1
}

/// An underscore stands for Go's `\s`, which is of ASCII.
macro_rules! patterns {
    ($($name:ident = $pattern:literal;)*) => {$(
        static $name: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(&$pattern.replace('_', r"[\t\n\f\r ]")).expect("the pattern is valid")
        });
    )*};
}

patterns! {
    STOP_HEADING = r"^([^\t\n\f\r ]+):([0-9]+)(?:_*[-–—]_*([0-9]+))?$";
    NOTE_ITEM = r"^- L([0-9]+)(?:_*[-–—]_*L?([0-9]+))?(!?):_*(.*)$";
    NOTE_LIKE = r"^_*[-*+]_*\**_*[Ll]_*[0-9]";
    FENCE = r"^_*(```+|~~~+)_*([^\t\n\f\r ]*)_*([^\t\n\f\r ]*)";
    FLOW_MESSAGE = r"^_*([^\t\n\f\r %:;+\-][^:;]*?)_*(-{1,2}(?:>>|>|x|\)))([+\-]?)_*([^:;]+?)_*:(.*)$";
    PARTICIPANT = r"^_*(participant|actor)_+(.+?)(?:_+as_+(.+?))?_*$";
    FLOW_STOP = r"^_*%%_*stop:_*(.*?)_*$";
    FLOW_NOTE = r"(?i)^_*note_+(?:left_+of|right_+of|over)_+([^:]+?)_*:(.*)$";
    FLOW_BLOCK = r"^_*(rect|opt|loop|alt|critical|par|break)(?:_+(.*?))?_*$";
    FLOW_SECTION = r"^_*(else|option|and)(?:_+(.*?))?_*$";
    FLOW_END = r"^_*end_*$";
}

fn count(digits: &str) -> i64 {
    digits.parse().unwrap_or(i64::MAX)
}

#[derive(Default)]
struct Reading<'a> {
    stop: Option<usize>,
    in_note: bool,
    in_not_shown: bool,
    fence: Option<&'a str>,
    flow: Option<Flow>,
}

pub(super) fn parse(text: &str) -> Document {
    let lines = split_lines(text);
    let mut doc = Document {
        meta: parse_frontmatter(&lines),
        ..Document::default()
    };
    let mut at = Reading::default();
    for (i, line) in lines.iter().enumerate().skip(doc.meta.body_start) {
        let number = number(i);
        if let Some(mark) = at.fence {
            if line.trim().starts_with(mark) {
                doc.close_flow(at.flow.take(), number);
                at.fence = None;
            } else if let Some(open) = at.flow.as_mut().filter(|open| number > open.start) {
                open.line(line, number, &mut doc.problems);
            }
        } else if let Some(found) = FENCE.captures(line) {
            let (_, [mark, language, side]) = found.extract();
            at.fence = Some(mark);
            at.in_note = false;
            if language == "mermaid"
                && let Some(skipped) = sequence_diagram_at(&lines[i + 1..], mark)
            {
                at.flow = Some(Flow {
                    line: number,
                    start: number + 1 + skipped as i64,
                    side: side.into(),
                    ..Flow::default()
                });
            }
        } else {
            doc.line(&mut at, line, number);
        }
    }
    doc.close_flow(at.flow, number(lines.len()));
    doc
}

/// How many lines a diagram has before the one that says it is a sequence diagram.
fn sequence_diagram_at(lines: &[&str], mark: &str) -> Option<usize> {
    let mut in_frontmatter = false;
    for (i, line) in lines.iter().enumerate() {
        let line = line.trim();
        if line.starts_with(mark) {
            return None;
        } else if line == "---" {
            in_frontmatter = !in_frontmatter;
        } else if !(in_frontmatter || line.is_empty() || line.starts_with("%%")) {
            return line.starts_with("sequenceDiagram").then_some(i);
        }
    }
    None
}

fn parse_range(text: &str) -> Option<Range> {
    let found = STOP_HEADING.captures(text.trim_matches('`'))?;
    let from = count(&found[2]);
    Some(Range {
        path: found[1].into(),
        from,
        to: found.get(3).map_or(from, |to| count(to.as_str())),
    })
}

impl Document {
    pub(super) fn problem(&mut self, line: i64, message: impl Into<String>) {
        self.problems.push(ReviewProblem {
            line,
            message: message.into(),
        });
    }

    fn line(&mut self, at: &mut Reading, line: &str, number: i64) {
        let was_in_note = std::mem::take(&mut at.in_note);
        if let Some(heading) = line.strip_prefix("## ") {
            at.stop = None;
            at.in_not_shown = equal_fold(heading.trim(), "Not shown");
        } else if line.starts_with("# ") {
            at.stop = None;
            at.in_not_shown = false;
        } else if let Some(heading) = line.strip_prefix("### ") {
            at.in_not_shown = false;
            at.stop = self.stop_heading(heading.trim(), number);
        } else if at.in_not_shown {
            if let Some(item) = line.strip_prefix("- ") {
                let (path, reason) = item.split_once(": ").unwrap_or((item, ""));
                self.not_shown.push(NotShown {
                    line: number,
                    path: path.trim().trim_matches('`').into(),
                    reason: reason.trim().into(),
                });
            }
        } else if let Some(found) = NOTE_ITEM.captures(line) {
            let Some(stop) = at.stop else {
                let line = quote(line);
                self.problem(number, format!("the note {line} sits outside a stop. Put it under a `### path:from-to` heading."));
                return;
            };
            let mut from = count(&found[1]);
            let mut to = found.get(2).map_or(from, |to| count(to.as_str()));
            if to < from {
                self.problem(
                    number,
                    format!("the note L{from}-{to} runs backwards. Write L{to}-{from}."),
                );
                (from, to) = (to, from);
            }
            self.stops[stop].notes.push(Note {
                line: number,
                from,
                to,
                look: &found[3] == "!",
                text: found[4].into(),
            });
            at.in_note = true;
        } else if was_in_note && line.starts_with("  ") && !line.trim().is_empty() {
            at.in_note = true;
            if let Some(note) = at.stop.and_then(|stop| self.stops[stop].notes.last_mut()) {
                note.text += " ";
                note.text += line.trim();
            }
        } else if at.stop.is_some() && NOTE_LIKE.is_match(line) {
            let line = quote(line.trim());
            self.problem(number, format!("{line} looks like a note but does not parse. Write `- L12: text`, `- L12-14: text`, or `- L12!: text` for the place to look."));
        }
    }

    fn stop_heading(&mut self, text: &str, number: i64) -> Option<usize> {
        let written = text.trim_matches('`');
        let Some(Range {
            path,
            mut from,
            mut to,
        }) = parse_range(text)
        else {
            if !text.contains([' ', '\t']) && text.contains(['.', '/']) {
                self.problem(number, format!("the stop {text} has no range. Write `### {written}:<from>-<to>` with lines at head."));
            }
            return None;
        };
        if is_abs(&path) || path != clean(&path) || path.starts_with("../") {
            self.problem(number, format!("the stop path {path} must be relative to the repository root, like internal/store/store.go."));
            return None;
        }
        if to < from {
            (from, to) = (to, from);
            if from >= 1 {
                self.problem(
                    number,
                    format!("the stop {written} runs backwards. Write {path}:{from}-{to}."),
                );
            }
        }
        if from < 1 {
            (from, to) = (1, to.max(1));
            self.problem(number, format!("the stop {written} starts before line 1. Lines count from 1: write {path}:{from}-{to}."));
        }
        self.stops.push(Stop {
            line: number,
            path,
            from,
            to,
            notes: Vec::new(),
        });
        Some(self.stops.len() - 1)
    }

    fn close_flow(&mut self, open: Option<Flow>, number: i64) {
        if let Some(mut flow) = open {
            flow.close(number, &mut self.problems);
            self.flows.push(flow);
        }
    }
}

const ONE_STOP: &str = "and a message ties to one stop. Tie these lines to a message of their own, or widen that stop.";

fn block_of(section: &str) -> &'static str {
    match section {
        "else" => "alt",
        "option" => "critical",
        _ => "par",
    }
}

fn say(problems: &mut Vec<ReviewProblem>, line: i64, message: String) {
    problems.push(ReviewProblem { line, message });
}

impl Flow {
    /// A problem in how the diagram tells its story. Once a line that attn cannot draw has made the diagram a mermaid
    /// figure, those no longer apply.
    fn story_problem(&self, problems: &mut Vec<ReviewProblem>, line: i64, message: String) {
        if !self.is_undrawable {
            say(problems, line, message);
        }
    }

    fn line(&mut self, line: &str, number: i64, problems: &mut Vec<ReviewProblem>) {
        if let Some(found) = FLOW_STOP.captures(line) {
            self.tie(&found[1], number, problems);
        } else if let Some(found) = FLOW_MESSAGE.captures(line) {
            let (from, to) = (&found[1], &found[4]);
            let from = self.participant(from, "", false);
            let to = self.participant(to, "", false);
            for group in &mut self.open {
                let first = group.messages.map_or(number, |(first, _)| first);
                group.messages = Some((first, number));
            }
            self.messages.push(Message {
                line: number,
                from,
                to,
                arrow: found[2].into(),
                text: found[5].trim().into(),
                stop: None,
                note: None,
                section: self.section(),
            });
        } else if let Some(found) = PARTICIPANT.captures(line) {
            let label = found.get(3).map_or("", |label| label.as_str());
            self.participant(&found[2], label, &found[1] == "actor");
        } else if let Some(found) = FLOW_NOTE.captures(line) {
            for id in found[1].split(',') {
                self.participant(id, "", false);
            }
            let text = found[2].trim().into();
            self.caption(Caption { line: number, text }, problems);
        } else if let Some(found) = FLOW_BLOCK.captures(line) {
            self.open.push(Group {
                line: number,
                kind: found[1].into(),
                label: found.get(2).map_or("", |label| label.as_str()).into(),
                messages: None,
                block: None,
            });
        } else if let Some(found) = FLOW_SECTION.captures(line) {
            let label = found.get(2).map_or("", |label| label.as_str());
            self.divide(&found[1], label, number, problems);
        } else if FLOW_END.is_match(line) {
            if self.open.is_empty() {
                self.story_problem(problems, number, "`end` closes no block. Remove it, or open the block it ends with rect, opt, loop, alt, critical, par or break.".into());
            } else {
                self.close_block(problems);
            }
        } else {
            let line = line.trim();
            let says_nothing = matches!(line, "" | "sequenceDiagram") || line.starts_with("%%");
            if !says_nothing && !self.is_undrawable {
                self.is_undrawable = true;
                say(
                    problems,
                    number,
                    format!(
                        "attn draws participants, actors, messages, notes and the blocks rect, opt, loop, alt, critical, par and break; `{line}` is outside that, so this diagram shows as a mermaid figure and the Map frame cannot walk it. Remove the line, or say it in the prose."
                    ),
                );
            }
        }
    }

    /// Ties the last message to the lines that a stop shows.
    fn tie(&mut self, written: &str, number: i64, problems: &mut Vec<ReviewProblem>) {
        let Some(last) = self.messages.last_mut() else {
            say(problems, number, "`%% stop:` comes before any message. Put it on the line after the message it ties to a stop.".into());
            return;
        };
        let Some(range) = parse_range(written) else {
            say(
                problems,
                number,
                format!(
                    "`%% stop: {written}` does not name a range. Write `%% stop: path:from-to`."
                ),
            );
            return;
        };
        if let Some((tied, _)) = last.stop {
            let line = last.line;
            say(
                problems,
                number,
                format!(
                    "the message on line {line} is already tied to a stop by `%% stop:` on line {tied}, {ONE_STOP}"
                ),
            );
            return;
        }
        last.stop = Some((number, range));
    }

    fn section(&self) -> Option<i64> {
        self.open.last().map(|group| group.line)
    }

    fn caption(&mut self, note: Caption, problems: &mut Vec<ReviewProblem>) {
        let section = self.section();
        let Some(last) = self.messages.last_mut() else {
            match (&self.note, section) {
                (_, Some(_)) => self.no_message_to_caption(note.line, problems),
                (Some(first), None) => {
                    let first = first.line;
                    self.story_problem(problems, note.line, format!("the diagram already has its caption on line {first}, and a diagram has one. Merge the two notes."));
                }
                (None, None) => self.note = Some(note),
            }
            return;
        };
        if last.section != section {
            self.no_message_to_caption(note.line, problems);
        } else if let Some(first) = &last.note {
            let (line, first) = (last.line, first.line);
            self.story_problem(problems, note.line, format!("the message on line {line} already has its caption on line {first}, and a message has one. Merge the two notes."));
        } else {
            last.note = Some(note);
        }
    }

    fn no_message_to_caption(&self, line: i64, problems: &mut Vec<ReviewProblem>) {
        self.story_problem(problems, line, "a Note captions the message right before it in the same block, and this one has none. Move it under a message in its block, or put the text in the block's label.".into());
    }

    fn divide(&mut self, kind: &str, label: &str, line: i64, problems: &mut Vec<ReviewProblem>) {
        let block_kind = block_of(kind);
        let is_divided = self.open.last().is_some_and(|last| last.block.is_some());
        let block = self.open.iter().rev().nth(usize::from(is_divided));
        let Some(block) = block.filter(|block| block.kind == block_kind) else {
            self.story_problem(problems, line, format!("`{kind}` divides a block opened by `{block_kind}`, and this line is inside none. Open the block with `{block_kind}`, or remove the line."));
            return;
        };
        let block = block.line;
        if is_divided {
            self.close_group(problems);
        }
        self.open.push(Group {
            line,
            kind: kind.into(),
            label: label.into(),
            messages: None,
            block: Some(block),
        });
    }

    /// Closes the innermost block, with the section that is open in it.
    fn close_block(&mut self, problems: &mut Vec<ReviewProblem>) {
        if self.open.last().is_some_and(|last| last.block.is_some()) {
            self.close_group(problems);
        }
        self.close_group(problems);
    }

    fn close_group(&mut self, problems: &mut Vec<ReviewProblem>) {
        let Some(group) = self.open.pop() else {
            return;
        };
        if group.messages.is_some() {
            self.groups.push(group);
            return;
        }
        let (kind, line) = (group.kind, group.line);
        self.story_problem(problems, line, format!("the `{kind}` on line {line} holds no message, so there is nothing to draw it around. Put a message in it, or remove it."));
    }

    fn close(&mut self, number: i64, problems: &mut Vec<ReviewProblem>) {
        while let Some(block) = self.open.iter().rev().find(|group| group.block.is_none()) {
            let (kind, line) = (&block.kind, block.line);
            let message = format!(
                "the `{kind}` block on line {line} has no `end`. Add `end` after its last message, before line {number}."
            );
            self.story_problem(problems, line, message);
            self.close_block(problems);
        }
        self.groups.sort_by_key(|group| group.line);
    }

    fn participant(&mut self, id: &str, label: &str, is_actor: bool) -> String {
        let (id, label) = (id.trim(), label.trim());
        match self.participants.iter_mut().find(|known| known.id == id) {
            Some(known) => {
                if !label.is_empty() {
                    known.label = label.into();
                }
                known.is_actor |= is_actor;
            }
            None => self.participants.push(Participant {
                id: id.into(),
                label: if label.is_empty() { id } else { label }.into(),
                is_actor,
            }),
        }
        id.into()
    }
}
