#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use attn_markdown::json::Value;
use attn_modules::guide::{self, Guide};
use regex::Regex;

fn folder(name: &str) -> PathBuf {
    PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../docs/guide")
    .join(name)
}

fn files(name: &str) -> Vec<String> {
    let entries = fs::read_dir(folder(name)).unwrap();
    let mut files: Vec<String> = entries
        .map(|entry| entry.unwrap())
        .filter(|entry| entry.file_type().unwrap().is_file())
        .map(|entry| entry.file_name().into_string().unwrap())
        .collect();
    files.sort();
    files
}

fn pages() -> impl Iterator<Item = (String, String)> {
    ["tutorials", "reference"].into_iter().flat_map(|section| {
        let markdown = files(section)
            .into_iter()
            .filter(|name| name.ends_with(".md"));
        markdown.map(move |name| {
            let path = format!("{section}/{name}");
            let text = fs::read_to_string(folder(&path)).unwrap();
            (path, text)
        })
    })
}

#[test]
fn pages_are_shown_and_looked_up_as_go_does() {
    let go = Value::parse(include_str!("../testdata/guide.json")).unwrap();
    let files: Vec<(&str, &str)> = go
        .get("files")
        .and_then(Value::as_object)
        .unwrap()
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str().unwrap()))
        .collect();
    let guide = Guide { files: &files };
    let topics: Vec<&str> = go
        .get("topics")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(guide.topics(), topics);
    assert_eq!(
        Some(guide.index().as_str()),
        go.get("index").and_then(Value::as_str)
    );
    let pages = go.get("pages").and_then(Value::as_object).unwrap();
    assert!(pages.len() > topics.len());
    for (name, want) in pages {
        let want = want.as_array().unwrap();
        match guide.topic(name) {
            Ok(page) => assert_eq!(want[0].as_str(), Some(page.as_str()), "{name:?}"),
            Err(err) => assert_eq!(
                want.get(1).and_then(Value::as_str),
                Some(err.as_str()),
                "{name:?}"
            ),
        }
    }
}

#[test]
fn every_page_of_the_folders_can_be_looked_up() {
    let topics = guide::topics();
    for (path, _) in pages() {
        let (_, name) = path.split_once('/').unwrap();
        let topic = name.trim_end_matches(".md");
        assert!(topics.contains(&topic), "{path} is not a topic");
        assert!(guide::topic(topic).is_ok(), "{path} cannot be looked up");
    }
}

#[test]
fn every_diagram_has_both_sources_and_rendered_outputs() {
    let mut stems: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for name in files("diagrams") {
        if name == "AGENTS.md" || name == "CLAUDE.md" {
            continue;
        }
        let (stem, extension) = name.rsplit_once('.').unwrap_or((&name, ""));
        stems
            .entry(stem.into())
            .or_default()
            .insert(extension.into());
    }
    for (stem, extensions) in stems {
        for wanted in ["d2", "svg", "mmd", "txt"] {
            assert!(
                extensions.contains(wanted),
                "docs/guide/diagrams/{stem} is missing .{wanted} (every diagram keeps .d2, .svg, .mmd and .txt together)"
            );
        }
    }
}

#[test]
fn diagram_images_have_alt_text_and_targets() {
    let link = Regex::new(r"!\[([^\]]*)\]\(\.\./diagrams/([^)]+\.svg)\)").unwrap();
    for (path, text) in pages() {
        for found in link.captures_iter(&text) {
            let (alt, file) = (found[1].trim(), &found[2]);
            assert!(
                !alt.is_empty(),
                "{path} embeds ../diagrams/{file} with empty alt text"
            );
            assert!(
                folder("diagrams").join(file).exists(),
                "{path} embeds missing ../diagrams/{file}"
            );
        }
    }
}

#[test]
fn guide_pages_do_not_link_internal_docs_or_go_paths() {
    let internal =
        Regex::new(r"\]\((?:\.\./)+internal/[^)]+\)|`internal/[a-zA-Z0-9_./-]+`").unwrap();
    for (path, text) in pages() {
        let found = internal.find(&text).map(|found| found.as_str());
        assert_eq!(
            found, None,
            "{path}: user guide pages stay self-contained, in user terms"
        );
    }
}
