//! What an ask says, asks and shows, and how an answer reads.
//!
//! Call what reads markdown through `files::run`: 64 KiB of nested quotes take 1 to 2 seconds, as they do in Go
//! (2026-12-24, release build), and a message can be longer.

mod answer;
mod commands;
mod images;
mod links;
mod plain;
mod references;
mod worker;

use std::collections::HashMap;
use std::time::SystemTime;

use attn_documents::document::{
    Block, EarlierQuestion, Fence, LineError, QuestionRules, parse_question_opener, question,
    question_blocks, valid_question_key,
};
use attn_foundation::shortid;
use attn_protocol::go_values::ASK_MAX_MARKDOWN_BYTES;
use attn_protocol::{AskDefault, AskPart, AskQuestion};
use attn_rt::golang::{parse_rfc3339, quote, rfc3339};

pub use answer::{
    ArtifactNames, MAX_ANSWER_BYTES, Sent, answered, awaits_answer, dismissed, files_by_question,
    follow_up, follow_up_to_bot, outcome, question_and_answer, reply, reply_to_bot, run_duration,
    run_status,
};
pub use commands::{Command, SHELLS, commands};
pub use images::{image_paths, image_type, resolve_image, shown_images};
pub use links::link_targets;
pub use plain::{plain, plain_paragraphs};
pub use references::{Place, references};
pub use worker::{answer_from_bot, question_to_bot, users_answer_to_bot};

pub const MAX_QUESTIONS: usize = 12;
const MAX_SUBJECT_RUNES: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Reading {
    /// For an ask that opens: a line that is wrong is refused.
    Strict,
    /// For an ask that was opened: a line that is wrong is part of the question's context.
    Tolerant,
}

pub fn parse(markdown: &str, opened_at: SystemTime) -> Result<Vec<AskPart>, String> {
    parts(markdown, opened_at, Reading::Strict)
}

pub fn read(markdown: &str, opened_at: SystemTime) -> Result<Vec<AskPart>, String> {
    parts(markdown, opened_at, Reading::Tolerant)
}

fn parts(markdown: &str, opened_at: SystemTime, reading: Reading) -> Result<Vec<AskPart>, String> {
    let most = ASK_MAX_MARKDOWN_BYTES as usize;
    if markdown.len() > most {
        return Err(format!(
            "an ask holds at most {} KiB of markdown",
            most >> 10
        ));
    }
    if markdown.trim().is_empty() {
        return Err("an ask needs markdown".into());
    }
    let (blocks, unreadable) = question_blocks(markdown);
    let keys = question_keys(&blocks, reading).map_err(|err| err.to_string())?;
    let mut parts = Vec::with_capacity(blocks.len());
    let mut rules = QuestionRules {
        strict: reading == Reading::Strict,
        validate_when: true,
        ..QuestionRules::default()
    };
    for (i, block) in blocks.iter().enumerate() {
        let Some(key) = &keys[i] else {
            parts.push(AskPart {
                markdown: Some(block.text()),
                ..AskPart::default()
            });
            continue;
        };
        rules.self_key = key.clone();
        rules.later_keys = HashMap::new();
        for (later, key) in blocks.iter().zip(&keys).skip(i + 1) {
            if let Some(key) = key {
                rules.later_keys.entry(key.clone()).or_insert(later.line);
            }
        }
        let (mut asked, after) = question(block, &rules).map_err(|err| err.to_string())?;
        if let Some(default) = &mut asked.default {
            rules.earlier_default_line = Some(block.line);
            default.due_at = rfc3339(opened_at + after.unwrap_or_default());
        }
        asked.key = key.clone();
        rules.earlier.push(EarlierQuestion {
            line: block.line,
            question: asked.clone(),
        });
        parts.push(AskPart {
            question: Some(asked),
            ..AskPart::default()
        });
    }
    match unreadable {
        Some(err) => Err(err.to_string()),
        None => Ok(parts),
    }
}

/// The key of each block that asks a question.
fn question_keys(blocks: &[Block], reading: Reading) -> Result<Vec<Option<String>>, LineError> {
    let mut keys = Vec::with_capacity(blocks.len());
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut questions = 0;
    for block in blocks {
        if !block.is_part() {
            keys.push(None);
            continue;
        }
        let refused = |message| {
            Err(LineError {
                line: block.line,
                message,
            })
        };
        questions += 1;
        if questions > MAX_QUESTIONS {
            return refused(format!("an ask holds at most {MAX_QUESTIONS} questions"));
        }
        let (_, _, given) = parse_question_opener(&block.opener).unwrap_or_default();
        let mut key = format!("q{questions}");
        if valid_question_key(given) {
            key = given.to_string();
        } else if !given.is_empty() && reading == Reading::Strict {
            return refused(format!(
                "question key {} must start with a lowercase letter and use only lowercase letters, digits, - or _",
                quote(given)
            ));
        }
        match seen.get(&key) {
            Some(earlier) if reading == Reading::Strict => {
                return refused(format!(
                    "question key {} is already used on line {earlier}; give each question a unique key",
                    quote(&key)
                ));
            }
            Some(_) => {}
            None => {
                seen.insert(key.clone(), block.line);
            }
        }
        keys.push(Some(key));
    }
    Ok(keys)
}

/// The question that names a default, and its default.
pub fn defaulted(parts: &[AskPart]) -> Option<(&AskQuestion, &AskDefault)> {
    questions(parts).find_map(|question| Some((question, question.default.as_ref()?)))
}

pub fn default_due_at(parts: &[AskPart]) -> Option<SystemTime> {
    parse_rfc3339(&defaulted(parts)?.1.due_at)
}

pub fn questions(parts: &[AskPart]) -> impl Iterator<Item = &AskQuestion> {
    parts.iter().filter_map(|part| part.question.as_ref())
}

pub fn subject(explicit: &str, parts: &[AskPart]) -> String {
    let explicit = first_line(explicit);
    if !explicit.is_empty() {
        return explicit;
    }
    if let Some(question) = questions(parts).next() {
        return truncate(&question.prompt, MAX_SUBJECT_RUNES);
    }
    for markdown in parts.iter().filter_map(|part| part.markdown.as_ref()) {
        let mut fence = Fence::default();
        for line in markdown.split('\n') {
            let in_code = fence.is_open();
            fence.track(line);
            if in_code || fence.is_open() {
                continue;
            }
            let text = line.trim().trim_start_matches(['#', '>', '*', '-', ' ']);
            if !text.trim().is_empty() {
                return truncate(text.trim(), MAX_SUBJECT_RUNES);
            }
        }
    }
    "Question".into()
}

fn first_line(text: &str) -> String {
    let line = text.trim().split('\n').next().unwrap_or_default();
    truncate(line.trim(), MAX_SUBJECT_RUNES)
}

fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_string();
    }
    let kept: String = text.chars().take(limit - 1).collect();
    format!("{}…", kept.trim())
}

pub fn new_id() -> String {
    shortid::new("a-")
}
