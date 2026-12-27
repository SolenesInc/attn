use std::collections::HashSet;
use std::fmt::Write;

use attn_protocol::{MarkdownAnnotation, MarkdownAnnotationAnchor};
use attn_transcript::prompts::render_text;

use crate::annotations::{AnnotationDocumentSource, SourceKind};

pub const DELETION: &str = "deletion";

pub const GLOBAL: &str = "global";

pub const QUESTION: &str = "question";

pub const EDIT: &str = "edit";

pub const APPROVE: &str = "approve";

pub const REQUEST_CHANGES: &str = "request_changes";

pub const COMMENT: &str = "comment";

const RECIPIENT: &str = "annotation-markdown";

pub fn format_markdown_annotation_payload(
    source: &AnnotationDocumentSource,
    machine: &str,
    marks: &[MarkdownAnnotation],
    orphaned: &HashSet<String>,
) -> String {
    let (entries, summary) = format_markdown_entries(&in_reading_order(marks), 1, orphaned);
    let values = [
        ("has_title", flag(!source.seed_title.is_empty())),
        ("seed", flag(source.kind == SourceKind::Seed)),
        ("seed_id", &source.seed_id),
        ("title", &source.seed_title),
        ("path", &source.path),
        ("machine", machine),
        ("count", &marks.len().to_string()),
        ("singular", flag(marks.len() == 1)),
        ("entries", &entries),
        ("summary_rows", &summary),
    ];
    render_text(RECIPIENT, "submit", &values)
}

pub fn format_review_payload(
    source: &AnnotationDocumentSource,
    machine: &str,
    verdict: &str,
    marks: &[MarkdownAnnotation],
    orphaned: &HashSet<String>,
) -> String {
    let (edits, marks): (Vec<_>, Vec<_>) = in_reading_order(marks)
        .into_iter()
        .partition(|mark| mark.r#type == EDIT);
    let (entries, _) = format_markdown_entries(&marks, 1, orphaned);
    let (edit_entries, _) = format_markdown_entries(&edits, marks.len() + 1, orphaned);
    let values = [
        ("path", source.path.as_str()),
        ("machine", machine),
        ("document", &shell_quote(&source.path)),
        ("has_marks", flag(!marks.is_empty())),
        ("count", &marks.len().to_string()),
        ("singular", flag(marks.len() == 1)),
        ("entries", &entries),
        ("has_edits", flag(!edits.is_empty())),
        ("edit_count", &edits.len().to_string()),
        ("edit_singular", flag(edits.len() == 1)),
        ("edit_entries", &edit_entries),
        ("approve", flag(verdict == APPROVE)),
        ("request_changes", flag(verdict == REQUEST_CHANGES)),
    ];
    render_text(RECIPIENT, "review", &values)
}

pub fn format_question_payload(
    source: &AnnotationDocumentSource,
    machine: &str,
    question: &MarkdownAnnotation,
) -> String {
    let mark = MarkValues::of(question);
    let values = [
        ("path", source.path.as_str()),
        ("machine", machine),
        ("document", &shell_quote(&source.path)),
        ("id", &question.id),
        ("has_file", flag(mark.has_file)),
        ("place", &mark.place),
        ("fence", &mark.fence),
        ("quote", mark.quote),
        ("comment", text(&question.text)),
    ];
    render_text(RECIPIENT, "question", &values)
}

fn in_reading_order(marks: &[MarkdownAnnotation]) -> Vec<&MarkdownAnnotation> {
    let (mut globals, mut anchored): (Vec<_>, Vec<_>) =
        marks.iter().partition(|mark| mark.r#type == GLOBAL);
    anchored.sort_by_key(|mark| reading_place(mark));
    globals.sort_by_key(|mark| mark.created_at);
    anchored.append(&mut globals);
    anchored
}

fn reading_place(mark: &MarkdownAnnotation) -> [i64; 3] {
    mark.anchor.as_ref().map_or([0; 3], |anchor| {
        [
            anchor.start_line,
            anchor.file_start_line.unwrap_or_default(),
            anchor.start,
        ]
    })
}

fn format_markdown_entries(
    sorted: &[&MarkdownAnnotation],
    first: usize,
    orphaned: &HashSet<String>,
) -> (String, String) {
    let mut entries = String::new();
    let mut labels: Vec<(&str, usize)> = Vec::new();
    for (at, mark) in sorted.iter().enumerate() {
        let values = MarkValues::of(mark);
        if values.quick_label && mark.r#type != DELETION && mark.r#type != GLOBAL {
            match labels.iter_mut().find(|(label, _)| *label == values.label) {
                Some((_, count)) => *count += 1,
                None => labels.push((values.label, 1)),
            }
        }
        entries += &values.entry(mark, first + at, orphaned.contains(&mark.id));
    }
    let mut rows = String::new();
    for (label, count) in labels {
        let _ = writeln!(rows, "- **{label}**: {count}");
    }
    (entries, rows)
}

struct MarkValues<'a> {
    start_line: i64,
    end_line: i64,
    quote: &'a str,
    has_file: bool,
    place: String,
    fence: String,
    quick_label: bool,
    label: &'a str,
}

impl<'a> MarkValues<'a> {
    pub fn of(mark: &'a MarkdownAnnotation) -> Self {
        let anchor = mark.anchor.as_ref();
        let quote = anchor.map_or("", |anchor| &anchor.exact);
        let label = match text(&mark.quick_label_text) {
            "" => text(&mark.quick_label_id),
            label => label,
        };
        Self {
            start_line: anchor.map_or(0, |anchor| anchor.start_line),
            end_line: anchor.map_or(0, |anchor| anchor.end_line),
            quote,
            has_file: anchor.is_some_and(|anchor| !text(&anchor.file).is_empty()),
            place: anchor.map(file_place).unwrap_or_default(),
            fence: code_fence(quote),
            quick_label: !text(&mark.quick_label_id).is_empty(),
            label,
        }
    }

    fn entry(&self, mark: &MarkdownAnnotation, index: usize, orphaned: bool) -> String {
        let (answer, tip) = (text(&mark.answer), text(&mark.quick_label_tip));
        let (was, now) = (text(&mark.edit_was), text(&mark.edit_now));
        let values = [
            ("has_anchor", flag(mark.anchor.is_some() && !self.has_file)),
            ("multiline", flag(self.end_line > self.start_line)),
            ("start_line", &self.start_line.to_string()),
            ("end_line", &self.end_line.to_string()),
            ("quote", self.quote),
            ("comment", text(&mark.text)),
            ("deletion", flag(mark.r#type == DELETION)),
            ("global", flag(mark.r#type == GLOBAL)),
            ("question", flag(mark.r#type == QUESTION)),
            ("has_answer", flag(!answer.is_empty())),
            ("answer", answer),
            ("edit", flag(mark.r#type == EDIT)),
            ("was", was),
            ("now", now),
            ("was_fence", &code_fence(was)),
            ("now_fence", &code_fence(now)),
            ("has_file", flag(self.has_file)),
            ("place", &self.place),
            ("fence", &self.fence),
            ("quick_label", flag(self.quick_label)),
            ("label", self.label),
            ("tip", tip),
            ("has_tip", flag(!tip.is_empty())),
            ("index", &index.to_string()),
            ("orphaned", flag(orphaned)),
        ];
        render_text(RECIPIENT, "entry", &values)
    }
}

fn file_place(anchor: &MarkdownAnnotationAnchor) -> String {
    let Some(file) = &anchor.file else {
        return String::new();
    };
    let from = anchor.file_start_line.unwrap_or_default();
    match anchor.file_end_line.unwrap_or_default() {
        to if to > from => format!("{file}:{from}–{to}"),
        _ => format!("{file}:{from}"),
    }
}

fn code_fence(code: &str) -> String {
    let longest = code.split(|c| c != '`').map(str::len).max();
    "`".repeat(longest.unwrap_or_default().saturating_add(1).max(3))
}

fn shell_quote(value: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_./+@%".contains(c);
    if !value.is_empty() && value.chars().all(plain) {
        return value.into();
    }
    format!("'{}'", value.replace('\'', r"'\''"))
}

fn text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

fn flag(value: bool) -> &'static str {
    if value { "true" } else { "false" }
}
