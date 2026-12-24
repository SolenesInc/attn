#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use attn_markdown::json::Value;
use attn_modules::guide;
use regex::Regex;
use sha2::{Digest, Sha256};

fn folder(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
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
fn every_page_and_diagram_text_of_the_folders_is_in_the_program() {
    let mut found = BTreeSet::new();
    for (section, ending) in [
        ("tutorials", ".md"),
        ("reference", ".md"),
        ("diagrams", ".txt"),
    ] {
        for name in files(section) {
            let hidden = name.starts_with('.');
            let other = section == "diagrams" && !name.ends_with(ending);
            assert!(
                hidden || other || name.ends_with(ending),
                "docs/guide/{section}/{name} is not a {ending} file"
            );
            if name.ends_with(ending) {
                found.insert(format!("{section}/{name}"));
            }
        }
    }
    let embedded: BTreeSet<String> = guide::FILES
        .iter()
        .map(|(path, _)| path.to_string())
        .collect();
    assert_eq!(
        embedded, found,
        "keep the list in src/guide.rs as the folders are"
    );
    let ordered = guide::FILES.windows(2).all(|pair| pair[0].0 < pair[1].0);
    assert!(
        ordered,
        "keep the list in src/guide.rs sorted, as Go reads a folder"
    );
}

#[test]
fn lookups_answer_as_go_does() {
    let go = Value::parse(include_str!("../testdata/guide.json")).unwrap();
    let topics: Vec<&str> = go
        .get("topics")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(guide::topics(), topics);
    assert_eq!(
        Some(guide::index().as_str()),
        go.get("index").and_then(Value::as_str)
    );
    for (name, want) in go.get("pages").and_then(Value::as_object).unwrap() {
        let want = want.as_array().unwrap();
        match guide::topic(name) {
            Ok(page) => {
                let digest: String = Sha256::digest(page.as_bytes())
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                assert_eq!(want[0].as_str(), Some(digest.as_str()), "{name:?}:\n{page}");
            }
            Err(err) => assert_eq!(
                want.get(1).and_then(Value::as_str),
                Some(err.as_str()),
                "{name:?}"
            ),
        }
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
