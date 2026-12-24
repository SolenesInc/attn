mod question;

use std::fmt;

use attn_rt::golang::quote;
pub use question::{
    EarlierQuestion, MAX_CHOICES, QuestionRules, choice_label, format_number, is_whole,
    parse_number, parse_question_opener, question, valid_question_key, validate_number_answer,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineError {
    pub line: usize,
    pub message: String,
}

impl LineError {
    fn new(line: usize, message: impl Into<String>) -> LineError {
        LineError {
            line,
            message: message.into(),
        }
    }
}

impl fmt::Display for LineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for LineError {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Block {
    pub line: usize,
    /// Empty for prose.
    pub opener: String,
    pub lines: Vec<String>,
}

impl Block {
    pub fn is_part(&self) -> bool {
        !self.opener.is_empty()
    }

    pub fn text(&self) -> String {
        self.lines.join("\n").trim_matches('\n').to_owned()
    }
}

const PART_FENCE: &str = ":::";
const CONTAINER_FENCE: &str = "::::";

pub struct Syntax<Opens: Fn(&str) -> bool> {
    pub opens: Opens,
    pub containers: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Unclosed,
    StrayCloser,
    StrayDirective,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LexError {
    pub line: usize,
    pub refusal: Refusal,
    pub directive: String,
}

impl<Opens: Fn(&str) -> bool> Syntax<Opens> {
    /// The blocks up to the first refusal, and that refusal.
    pub fn blocks(&self, markdown: &str) -> (Vec<Block>, Option<LexError>) {
        let text = markdown.replace("\r\n", "\n");
        let lines: Vec<&str> = text.split('\n').collect();
        let mut blocks = Vec::new();
        let mut prose = Block::default();
        let flush = |prose: &mut Block, blocks: &mut Vec<Block>| {
            let prose = std::mem::take(prose);
            if !prose.text().trim().is_empty() {
                blocks.push(prose);
            }
        };
        let mut fence = Fence::default();
        let mut i = 0;
        while i < lines.len() {
            let line = lines[i];
            let trimmed = line.trim();
            let opens = (self.opens)(trimmed);
            if !fence.is_open() && !opens && is_directive(trimmed) {
                return (blocks, Some(self.stray(trimmed, i + 1)));
            }
            if fence.is_open() || !opens {
                fence.track(line);
                if prose.lines.is_empty() {
                    prose.line = i + 1;
                }
                prose.lines.push(line.to_owned());
                i += 1;
                continue;
            }
            let Some(end) = self.part_end(&lines, i) else {
                let unclosed = LexError {
                    line: i + 1,
                    refusal: Refusal::Unclosed,
                    directive: trimmed.to_owned(),
                };
                return (blocks, Some(unclosed));
            };
            flush(&mut prose, &mut blocks);
            blocks.push(Block {
                line: i + 1,
                opener: trimmed.to_owned(),
                lines: lines[i + 1..end].iter().map(|&line| line.into()).collect(),
            });
            i = end + 1;
        }
        flush(&mut prose, &mut blocks);
        (blocks, None)
    }

    fn is_container(&self, opener: &str) -> bool {
        self.containers && opener.starts_with(CONTAINER_FENCE)
    }

    fn part_end(&self, lines: &[&str], open: usize) -> Option<usize> {
        let container = self.is_container(lines[open].trim());
        let closer = if container {
            CONTAINER_FENCE
        } else {
            PART_FENCE
        };
        let mut fence = Fence::default();
        for (j, line) in lines.iter().enumerate().skip(open + 1) {
            if !fence.is_open() {
                let trimmed = line.trim();
                if trimmed == closer {
                    return Some(j);
                }
                if (self.opens)(trimmed) && (!container || self.is_container(trimmed)) {
                    return None;
                }
            }
            fence.track(line);
        }
        None
    }

    fn stray(&self, directive: &str, line: usize) -> LexError {
        let closer = directive == PART_FENCE || (self.containers && directive == CONTAINER_FENCE);
        LexError {
            line,
            refusal: if closer {
                Refusal::StrayCloser
            } else {
                Refusal::StrayDirective
            },
            directive: directive.to_owned(),
        }
    }
}

fn is_directive(trimmed: &str) -> bool {
    trimmed.starts_with(PART_FENCE)
}

/// The blocks up to the first line that is wrong, and what is wrong with it.
pub fn question_blocks(markdown: &str) -> (Vec<Block>, Option<LineError>) {
    let syntax = Syntax {
        opens: |trimmed: &str| parse_question_opener(trimmed).is_some(),
        containers: false,
    };
    let (blocks, refused) = syntax.blocks(markdown);
    let refused = refused.map(|refused| match refused.refusal {
        Refusal::Unclosed => LineError::new(refused.line, "question block has no closing :::"),
        _ => stray_directive(&refused.directive, refused.line),
    });
    (blocks, refused)
}

fn stray_directive(directive: &str, line: usize) -> LineError {
    if directive == PART_FENCE {
        return LineError::new(line, "::: closes no question block");
    }
    let directive = quote(directive);
    LineError::new(
        line,
        format!(
            "{directive} opens no question block; use :::question, :::question-multi, :::question-text, :::question-file, :::question-int or :::question-number"
        ),
    )
}

#[derive(Clone, Debug, Default)]
pub struct Fence {
    marker: String,
}

impl Fence {
    pub fn is_open(&self) -> bool {
        !self.marker.is_empty()
    }

    pub fn track(&mut self, line: &str) {
        let trimmed = line.trim();
        if let Some(mark) = self.marker.chars().next() {
            if trimmed.starts_with(&self.marker) && trimmed.trim_matches(mark).is_empty() {
                self.marker.clear();
            }
            return;
        }
        for mark in ['`', '~'] {
            let info = trimmed.trim_start_matches(mark);
            let run = trimmed.len() - info.len();
            if run >= 3 {
                if mark == '~' || !info.contains('`') {
                    self.marker = mark.to_string().repeat(run);
                }
                return;
            }
        }
    }
}
