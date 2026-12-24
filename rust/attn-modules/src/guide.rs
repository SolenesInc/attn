//! Go's docs/guide: the user guide as `attn guide` prints it.

use std::sync::LazyLock;

use attn_rt::golang::{filepath, quote};
use regex::{Captures, Regex};

macro_rules! embedded {
    ($($path:literal),* $(,)?) => {
        &[$(($path, include_str!(concat!("../../../docs/guide/", $path)))),*]
    };
}

pub const FILES: &[(&str, &str)] = embedded![
    "diagrams/queue-loop.txt",
    "diagrams/turns.txt",
    "reference/annotations.md",
    "reference/automations.md",
    "reference/callouts.md",
    "reference/chief.md",
    "reference/code-review.md",
    "reference/colors.md",
    "reference/crew.md",
    "reference/delegation.md",
    "reference/desktops.md",
    "reference/harnesses.md",
    "reference/machines.md",
    "reference/phone-app.md",
    "reference/queue.md",
    "reference/quick-capture.md",
    "reference/remote-home.md",
    "reference/sessions.md",
    "reference/telemetry.md",
    "reference/using-brout.md",
    "reference/using-claude-mod.md",
    "reference/using-outposts.md",
    "reference/using-shared-codex.md",
    "reference/writing-harness-plugins.md",
    "tutorials/building-with-roles.md",
    "tutorials/getting-started.md",
];

const SECTIONS: [&str; 2] = ["tutorials", "reference"];

const READING_ORDER: [&str; 2] = ["getting-started", "building-with-roles"];

static IMAGE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(([^)]+)\)").expect("the pattern compiles"));
static SUMMARY_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<summary>(.*?)</summary>").expect("the pattern compiles"));
static HTML_COMMENT_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^<!--[^\n]*-->\n?").expect("the pattern compiles"));

struct Page {
    topic: &'static str,
    text: &'static str,
}

fn content(path: &str) -> Option<&'static str> {
    let found = FILES.iter().find(|(known, _)| *known == path);
    found.map(|(_, text)| *text)
}

fn section_pages(section: &str) -> Vec<Page> {
    let mut pages: Vec<Page> = FILES
        .iter()
        .filter_map(|(path, text)| {
            let name = path.strip_prefix(section)?.strip_prefix('/')?;
            let topic = name.strip_suffix(".md").unwrap_or(name);
            Some(Page { topic, text })
        })
        .collect();
    pages.sort_by_key(|page| reading_rank(page.topic));
    pages
}

fn reading_rank(topic: &str) -> usize {
    let rank = READING_ORDER.iter().position(|known| *known == topic);
    rank.unwrap_or(READING_ORDER.len())
}

pub fn topics() -> Vec<&'static str> {
    SECTIONS
        .iter()
        .flat_map(|section| section_pages(section))
        .map(|page| page.topic)
        .collect()
}

pub fn topic(name: &str) -> Result<String, String> {
    if !name.contains(['/', '\\']) {
        for section in SECTIONS {
            if let Some(text) = content(&format!("{section}/{name}.md")) {
                return Ok(for_terminal(section, text));
            }
        }
    }
    Err(format!(
        "no topic {}; topics: {}\nattn <command> --help prints a command's usage",
        quote(name),
        topics().join(", ")
    ))
}

fn for_terminal(section: &str, text: &str) -> String {
    let text = HTML_COMMENT_LINE.replace_all(text, "");
    IMAGE_LINK
        .replace_all(&text, |found: &Captures<'_>| {
            let (alt, target) = (&found[1], filepath::join(&[section, &found[2]]));
            if target.starts_with("diagrams/") {
                let stem = &target[..target.len() - filepath::ext(&target).len()];
                if let Some(diagram) = content(&format!("{stem}.txt")) {
                    return format!("\n```text\n{}\n```\n", diagram.trim_end_matches('\n'));
                }
            }
            alt.to_string()
        })
        .into_owned()
}

pub fn index() -> String {
    let mut out = String::from("The Attn guide\n\nRead a page with attn guide <topic>.\n");
    for section in SECTIONS {
        let (first, rest) = section.split_at(1);
        out.push_str(&format!("\n{}{rest}\n", first.to_uppercase()));
        for page in section_pages(section) {
            write_outline(&mut out, &page);
        }
    }
    out
}

fn write_outline(out: &mut String, page: &Page) {
    let mut lines = page.text.split('\n');
    let title = lines.next().unwrap_or_default();
    let title = title.strip_prefix("# ").unwrap_or(title);
    out.push_str(&format!("  {}  {title}\n", page.topic));
    let mut in_code = false;
    for line in lines {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        if in_code {
            continue;
        }
        if line.starts_with("##") {
            let level = line.len() - line.trim_start_matches('#').len();
            out.push_str(&format!("{}{}\n", "  ".repeat(level), line[level..].trim()));
        }
        if let Some(found) = SUMMARY_LINE.captures(line) {
            out.push_str(&format!("      {}\n", &found[1]));
        }
    }
}
