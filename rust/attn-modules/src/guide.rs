//! Go's docs/guide: the user guide as `attn guide` prints it.

use std::sync::LazyLock;

use attn_rt::golang::{filepath, quote};
use regex::{Captures, Regex};

pub const FILES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/guide.rs"));

const SECTIONS: [&str; 2] = ["tutorials", "reference"];

const READING_ORDER: [&str; 2] = ["getting-started", "building-with-roles"];

static IMAGE_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(([^)]+)\)").expect("the pattern compiles"));
static SUMMARY_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<summary>(.*?)</summary>").expect("the pattern compiles"));
static HTML_COMMENT_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^<!--[^\n]*-->\n?").expect("the pattern compiles"));

/// The guide over the files of a folder laid out as `docs/guide` is, sorted by path as Go reads a folder.
#[derive(Clone, Copy)]
pub struct Guide<'a> {
    pub files: &'a [(&'a str, &'a str)],
}

pub const SHIPPED: Guide<'static> = Guide { files: FILES };

struct Page<'a> {
    topic: &'a str,
    text: &'a str,
}

fn reading_rank(topic: &str) -> usize {
    let rank = READING_ORDER.iter().position(|known| *known == topic);
    rank.unwrap_or(READING_ORDER.len())
}

pub fn topics() -> Vec<&'static str> {
    SHIPPED.topics()
}

pub fn topic(name: &str) -> Result<String, String> {
    SHIPPED.topic(name)
}

pub fn index() -> String {
    SHIPPED.index()
}

impl<'a> Guide<'a> {
    fn content(&self, path: &str) -> Option<&'a str> {
        let found = self.files.iter().find(|(known, _)| *known == path);
        found.map(|(_, text)| *text)
    }

    fn section_pages(&self, section: &str) -> Vec<Page<'a>> {
        let mut pages: Vec<Page<'a>> = self
            .files
            .iter()
            .filter_map(|&(path, text)| {
                let name = path.strip_prefix(section)?.strip_prefix('/')?;
                let topic = name.strip_suffix(".md").unwrap_or(name);
                Some(Page { topic, text })
            })
            .collect();
        pages.sort_by_key(|page| reading_rank(page.topic));
        pages
    }

    pub fn topics(&self) -> Vec<&'a str> {
        SECTIONS
            .iter()
            .flat_map(|section| self.section_pages(section))
            .map(|page| page.topic)
            .collect()
    }

    pub fn topic(&self, name: &str) -> Result<String, String> {
        if !name.contains(['/', '\\']) {
            for section in SECTIONS {
                if let Some(text) = self.content(&format!("{section}/{name}.md")) {
                    return Ok(self.for_terminal(section, text));
                }
            }
        }
        Err(format!(
            "no topic {}; topics: {}\nattn <command> --help prints a command's usage",
            quote(name),
            self.topics().join(", ")
        ))
    }

    fn for_terminal(&self, section: &str, text: &str) -> String {
        let text = HTML_COMMENT_LINE.replace_all(text, "");
        IMAGE_LINK
            .replace_all(&text, |found: &Captures<'_>| {
                let (alt, target) = (&found[1], filepath::join(&[section, &found[2]]));
                if target.starts_with("diagrams/") {
                    let stem = &target[..target.len() - filepath::ext(&target).len()];
                    if let Some(diagram) = self.content(&format!("{stem}.txt")) {
                        return format!("\n```text\n{}\n```\n", diagram.trim_end_matches('\n'));
                    }
                }
                alt.to_string()
            })
            .into_owned()
    }

    pub fn index(&self) -> String {
        let mut out = String::from("The Attn guide\n\nRead a page with attn guide <topic>.\n");
        for section in SECTIONS {
            let (first, rest) = section.split_at(1);
            out.push_str(&format!("\n{}{rest}\n", first.to_uppercase()));
            for page in self.section_pages(section) {
                write_outline(&mut out, &page);
            }
        }
        out
    }
}

fn write_outline(out: &mut String, page: &Page<'_>) {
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
