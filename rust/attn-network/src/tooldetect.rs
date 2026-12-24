//! What a tool call of an agent edited or created, from its input and output.

use std::collections::BTreeMap;

use attn_rt::golang::filepath;
use attn_rt::golang::text::to_lower;
use attn_rt::golang::tolerant_text;
use attn_rt::golang::url::Url;

use crate::json::{self, Raw};

type ToolInput = BTreeMap<String, Raw>;

fn text(input: &ToolInput, key: &str) -> String {
    let value = input.get(key).map(Raw::read);
    value.and_then(Result::ok).unwrap_or_default()
}

pub fn markdown_edits(name: &str, raw: &[u8], cwd: &str, home: &str) -> Vec<String> {
    let Ok(input) = json::read::<ToolInput>(raw) else {
        return Vec::new();
    };
    let paths = match name {
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "edit" | "write" => {
            ["file_path", "notebook_path", "path"]
                .map(|key| text(&input, key))
                .to_vec()
        }
        "apply_patch" => ["patch", "command", "input"]
            .map(|key| text(&input, key))
            .iter()
            .find(|patch| !patch.trim().is_empty())
            .map(|patch| patch_targets(patch))
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    markdown_files(&paths, cwd, home)
}

pub fn markdown_files(paths: &[String], cwd: &str, home: &str) -> Vec<String> {
    let is_markdown = |path: &&String| {
        let ext = to_lower(filepath::ext(path.trim()));
        matches!(&ext[..], ".md" | ".markdown" | ".attndoc")
    };
    let mut resolved = Vec::new();
    for path in paths.iter().filter(is_markdown) {
        if let Some(path) = resolve_tool_path(path.trim(), cwd, home)
            && !resolved.contains(&path)
        {
            resolved.push(path);
        }
    }
    resolved
}

fn patch_targets(patch: &str) -> Vec<String> {
    let mut targets = Vec::new();
    for line in patch.split('\n').map(str::trim) {
        let added = line.strip_prefix("*** Add File: ");
        if let Some(path) = added.or_else(|| line.strip_prefix("*** Update File: ")) {
            targets.push(path.trim().to_string());
        } else if let Some(path) = line.strip_prefix("*** Move to: ") {
            targets.pop();
            targets.push(path.trim().to_string());
        }
    }
    targets
}

fn resolve_tool_path(path: &str, cwd: &str, home: &str) -> Option<String> {
    let mut path = path.to_string();
    if path.is_empty() {
        return None;
    }
    if path == "~" || path.starts_with("~/") {
        if home.is_empty() {
            return None;
        }
        path = format!("{home}{}", &path[1..]);
    } else if path.starts_with("file://")
        && let Ok(url) = Url::parse(&path)
        && (url.host.is_empty() || url.host == b"localhost")
    {
        path = tolerant_text(&url.path).into_owned();
    }
    if filepath::is_abs(&path) {
        return Some(filepath::clean(&path));
    }
    (!cwd.is_empty()).then(|| filepath::join(&[cwd, &path]))
}

pub fn pull_requests_created(name: &str, raw: &[u8], output: &str) -> Vec<String> {
    let mut urls: Vec<String> = Vec::new();
    if !is_shell_tool(name) || !has_gh_pr_create(&shell_command(raw)) {
        return urls;
    }
    let mut from = 0;
    while let Some(found) = output[from..].find("https://") {
        let start = from + found;
        let Some(end) = pull_request_url_end(output.as_bytes(), start) else {
            from = start + 1;
            continue;
        };
        let url = &output[start..end];
        if !urls.iter().any(|seen| seen == url) {
            urls.push(url.into());
        }
        from = end;
    }
    urls
}

fn is_shell_tool(name: &str) -> bool {
    let name = to_lower(name.trim());
    matches!(&name[..], "bash" | "shell" | "exec_command") || name.ends_with(".exec_command")
}

fn shell_command(raw: &[u8]) -> String {
    let input = json::read::<ToolInput>(raw).unwrap_or_default();
    for value in ["command", "cmd"].iter().filter_map(|key| input.get(*key)) {
        if let Ok(text) = value.read::<String>() {
            return text;
        }
        if let Ok(parts) = value.read::<Vec<String>>() {
            return parts.join(" ");
        }
    }
    String::new()
}

fn is_word_byte(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

fn has_gh_pr_create(command: &str) -> bool {
    let command = command.as_bytes();
    (0..command.len()).any(|start| {
        let begins_word = start == 0 || !is_word_byte(command[start - 1]);
        begins_word && gh_pr_create_at(&command[start..])
    })
}

fn gh_pr_create_at(command: &[u8]) -> bool {
    let Some(mut rest) = command.strip_prefix(b"gh") else {
        return false;
    };
    for word in [&b"pr"[..], b"create"] {
        let after = rest.trim_ascii_start();
        if after.len() == rest.len() {
            return false;
        }
        match after.strip_prefix(word) {
            Some(after) => rest = after,
            None => return false,
        }
    }
    !rest.first().is_some_and(|byte| is_word_byte(*byte))
}

/// Where https://<host>/<owner>/<repository>/pull/<number> ends.
fn pull_request_url_end(text: &[u8], start: usize) -> Option<usize> {
    let run = |at: usize, allowed: fn(&u8) -> bool| {
        let rest = text.get(at..).unwrap_or_default();
        rest.iter().take_while(|byte| allowed(byte)).count()
    };
    let literal = |at: usize, want: &[u8]| {
        let rest = text.get(at..).unwrap_or_default();
        rest.starts_with(want).then_some(at + want.len())
    };
    let host = |byte: &u8| byte.is_ascii_alphanumeric() || b".-".contains(byte);
    let segment = |byte: &u8| byte.is_ascii_alphanumeric() || b"._-".contains(byte);
    let digit = |byte: &u8| byte.is_ascii_digit();
    let mut at = start + "https://".len();
    if !text.get(at)?.is_ascii_alphanumeric() {
        return None;
    }
    at = literal(at + 1 + run(at + 1, host), b"/")?;
    for _ in 0..2 {
        let length = run(at, segment);
        if length == 0 {
            return None;
        }
        at = literal(at + length, b"/")?;
    }
    at = literal(at, b"pull/")?;
    let digits = run(at, digit);
    (digits > 0).then_some(at + digits)
}
