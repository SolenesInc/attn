// Derived from OpenAI Codex rust-v0.172.0, codex-rs/shell-command/src/bash.rs
// (Copyright 2025 OpenAI, Apache License 2.0; see NOTICE). Changed for attn:
// `read` unwraps `bash -lc '<script>'` itself and refuses an empty script, a
// carriage return, vertical tab or form feed, and words that only a line
// continuation separates.

use std::ops::Range;
use std::path::Path;

use tree_sitter::{Node, Parser, Tree};
use tree_sitter_bash::LANGUAGE as BASH;

pub fn read(script: &str) -> Option<Vec<Vec<String>>> {
    if script.contains(['\r', '\u{b}', '\u{c}']) {
        return None;
    }
    let commands = parse_shell_script_into_commands(script)?;
    match commands.as_slice() {
        [] => None,
        [command] => match extract_bash_command(command) {
            Some(inner) => read(inner),
            None => Some(commands),
        },
        _ => Some(commands),
    }
}

fn extract_bash_command(command: &[String]) -> Option<&str> {
    let [shell, flag, script] = command else {
        return None;
    };
    let name = Path::new(shell).file_name()?.to_str()?;
    (matches!(name, "bash" | "zsh" | "sh") && matches!(flag.as_str(), "-lc" | "-c"))
        .then_some(script.as_str())
}

fn parse_shell_script_into_commands(script: &str) -> Option<Vec<Vec<String>>> {
    let tree = try_parse_shell(script)?;
    try_parse_word_only_commands_sequence(&tree, script)
}

fn try_parse_shell(src: &str) -> Option<Tree> {
    let mut parser = Parser::new();
    parser.set_language(&BASH.into()).ok()?;
    parser.parse(src, None)
}

fn try_parse_word_only_commands_sequence(tree: &Tree, src: &str) -> Option<Vec<Vec<String>>> {
    if tree.root_node().has_error() {
        return None;
    }

    const ALLOWED_KINDS: &[&str] = &[
        "program",
        "list",
        "pipeline",
        "command",
        "command_name",
        "word",
        "string",
        "string_content",
        "raw_string",
        "number",
        "concatenation",
    ];
    const ALLOWED_PUNCT_TOKENS: &[&str] = &["&&", "||", ";", "|", "\"", "'"];

    let root = tree.root_node();
    let mut cursor = root.walk();
    let mut stack = vec![root];
    let mut command_nodes = Vec::new();
    let mut quoted = Vec::new();
    let mut covered = Vec::new();
    while let Some(node) = stack.pop() {
        let kind = node.kind();
        if node.child_count() == 0 {
            covered.push(node.byte_range());
        }
        if node.is_named() {
            if !ALLOWED_KINDS.contains(&kind) {
                return None;
            }
            if matches!(kind, "word" | "number") && !is_literal_word_or_number(node, src) {
                return None;
            }
            if kind == "command" {
                command_nodes.push(node);
            }
            if matches!(kind, "string" | "raw_string") {
                quoted.push(node.byte_range());
            }
        } else {
            if kind.chars().any(|c| "&;|".contains(c)) && !ALLOWED_PUNCT_TOKENS.contains(&kind) {
                return None;
            }
            if !(ALLOWED_PUNCT_TOKENS.contains(&kind) || kind.trim().is_empty()) {
                return None;
            }
        }
        for child in node.children(&mut cursor) {
            stack.push(child);
        }
    }

    quoted.sort_by_key(|range| range.start);
    if !backslashes_only_continue_lines(src, &quoted) {
        return None;
    }
    covered.extend(quoted.iter().cloned());
    covered.sort_by_key(|range| range.start);
    if !skipped_only_blank(src, &covered) {
        return None;
    }

    command_nodes.sort_by_key(Node::start_byte);

    command_nodes
        .into_iter()
        .map(|node| parse_plain_command_from_node(node, src))
        .collect()
}

fn backslashes_only_continue_lines(src: &str, quoted: &[Range<usize>]) -> bool {
    let bytes = src.as_bytes();
    bytes.iter().enumerate().all(|(at, &byte)| {
        byte != b'\\'
            || inside(quoted, at)
            || (bytes.get(at + 1) == Some(&b'\n')
                && at
                    .checked_sub(1)
                    .is_none_or(|before| matches!(bytes[before], b' ' | b'\t' | b'\n')))
    })
}

fn skipped_only_blank(src: &str, covered: &[Range<usize>]) -> bool {
    let blank = |text: &[u8]| {
        text.iter()
            .all(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\\'))
    };
    let bytes = src.as_bytes();
    let mut at = 0;
    for range in covered {
        if range.start > at && !blank(&bytes[at..range.start]) {
            return false;
        }
        at = at.max(range.end);
    }
    blank(&bytes[at..])
}

fn inside(sorted: &[Range<usize>], at: usize) -> bool {
    let after = sorted.partition_point(|range| range.start <= at);
    after > 0 && at < sorted[after - 1].end
}

fn parse_plain_command_from_node(cmd: Node, src: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut cursor = cmd.walk();
    let mut previous_end = None;
    for child in cmd.named_children(&mut cursor) {
        if let Some(end) = previous_end {
            let gap = src.get(end..child.start_byte())?.replace("\\\n", "");
            if gap.is_empty() || !gap.chars().all(|c| matches!(c, ' ' | '\t')) {
                return None;
            }
        }
        previous_end = Some(child.end_byte());
        match child.kind() {
            "command_name" => {
                let word_node = child.named_child(0)?;
                if word_node.kind() != "word" {
                    return None;
                }
                words.push(word_node.utf8_text(src.as_bytes()).ok()?.to_owned());
            }
            "word" | "number" => {
                words.push(child.utf8_text(src.as_bytes()).ok()?.to_owned());
            }
            "string" => words.push(parse_double_quoted_string(child, src)?),
            "raw_string" => words.push(parse_raw_string(child, src)?),
            "concatenation" => {
                let mut concatenated = String::new();
                let mut concat_cursor = child.walk();
                for part in child.named_children(&mut concat_cursor) {
                    match part.kind() {
                        "word" | "number" => {
                            concatenated.push_str(part.utf8_text(src.as_bytes()).ok()?)
                        }
                        "string" => concatenated.push_str(&parse_double_quoted_string(part, src)?),
                        "raw_string" => concatenated.push_str(&parse_raw_string(part, src)?),
                        _ => return None,
                    }
                }
                if concatenated.is_empty() {
                    return None;
                }
                words.push(concatenated);
            }
            _ => return None,
        }
    }
    Some(words)
}

fn is_literal_word_or_number(node: Node<'_>, src: &str) -> bool {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).next().is_none()
        && node.utf8_text(src.as_bytes()).is_ok_and(|word| {
            !word.starts_with('=')
                && !word.contains(['{', '}', '*', '?', '[', ']', '\\', '~', '^', '#', '$', '`'])
        })
}

fn parse_double_quoted_string(node: Node, src: &str) -> Option<String> {
    let mut cursor = node.walk();
    for part in node.named_children(&mut cursor) {
        if part.kind() != "string_content" {
            return None;
        }
    }
    let raw = node.utf8_text(src.as_bytes()).ok()?;
    let stripped = raw
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))?;
    if stripped
        .as_bytes()
        .windows(2)
        .any(|pair| pair[0] == b'\\' && matches!(pair[1], b'$' | b'`' | b'"' | b'\\' | b'\n'))
    {
        return None;
    }
    Some(stripped.to_owned())
}

fn parse_raw_string(node: Node, src: &str) -> Option<String> {
    let raw_string = node.utf8_text(src.as_bytes()).ok()?;
    raw_string
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .map(str::to_owned)
}
