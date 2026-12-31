use std::sync::LazyLock;

use attn_documents::document::LineError;
use attn_foundation::machinename::{HOME_NAME, Machine, read_path};
use attn_markdown::goldmark::{Kind, NodeId, Tree, parse_with_cell_paragraphs};
use attn_protocol::AskReference;
use attn_protocol::go_values::ASK_SHELLS;
use attn_rt::golang::filepath::{clean, is_abs, join};
use attn_rt::golang::tolerant_text;
use attn_rt::golang::url::path_unescape;
use regex::Regex;

use super::commands::read_block_words;
use super::links::written_target;

/// Where the ask was written: its machine's id and its folder.
#[derive(Clone, Copy, Debug, Default)]
pub struct Place<'a> {
    pub host: &'a str,
    pub base_dir: &'a str,
}

static SCHEME: LazyLock<Regex> = LazyLock::new(|| pattern("^[A-Za-z][A-Za-z0-9+.-]*:"));
static WEB_URL: LazyLock<Regex> = LazyLock::new(|| pattern("^[A-Za-z][A-Za-z0-9+.-]*://"));
static FILE_AT_LINE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^[^:]*\.[A-Za-z0-9_]{1,8}(:[0-9]{1,7}){1,2}$"));

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is valid")
}

/// The files and folders that the ask's links and code blocks name.
pub fn references(
    markdown: &str,
    machines: &[Machine],
    place: Place,
) -> Result<Vec<AskReference>, LineError> {
    let markdown = markdown.replace("\r\n", "\n");
    let source = markdown.as_bytes();
    let document = parse_with_cell_paragraphs(&markdown);
    let tree = &document.tree;
    let line_at = |offset: isize| {
        let before = &source[..offset as usize];
        before.iter().filter(|byte| **byte == b'\n').count() + 1
    };
    let mut found = Vec::new();
    for node in tree.within(document.root) {
        let (line, reference) = match tree.kind(node) {
            Kind::Link { destination } => {
                let written = written_target(destination);
                let line = line_at(node_offset(tree, node));
                (line, file_reference(&written, machines, place))
            }
            Kind::FencedCodeBlock { info: Some(info) } => {
                let line = line_at(info.start);
                (line, block_reference(&info.text(source), machines, place))
            }
            _ => continue,
        };
        match reference {
            Ok(Some(reference)) => found.push(AskReference {
                line: line as i64,
                ..reference
            }),
            Ok(None) => {}
            Err(message) => return Err(LineError { line, message }),
        }
    }
    Ok(found)
}

fn block_reference(
    info: &str,
    machines: &[Machine],
    place: Place,
) -> Result<Option<AskReference>, String> {
    let fields: Vec<&str> = info.split_whitespace().collect();
    let Some((&language, words)) = fields.split_first() else {
        return Ok(None);
    };
    let is_shell = ASK_SHELLS.contains(&language);
    let named = match words.first() {
        Some(path) if !WEB_URL.is_match(path) => {
            read_path(path, machines).map_err(|err| err.to_string())?
        }
        _ => None,
    };
    let Some(named) = named else {
        return if is_shell {
            Err(unplaced(language, machines, place))
        } else {
            Ok(None)
        };
    };
    if is_shell {
        read_block_words(language, &words[1..])?;
    }
    Ok(Some(AskReference {
        kind: attn_protocol::AskReferenceKind::Command,
        text: words[0].into(),
        host: Some(named.machine.id),
        path: clean_path(&named.rest),
        ..AskReference::default()
    }))
}

fn unplaced(language: &str, machines: &[Machine], place: Place) -> String {
    let named = machines.iter().map(|machine| {
        let name = match machine.name.as_str() {
            "" => HOME_NAME,
            name => name,
        };
        if machine.id == place.host {
            format!("{name} (ask's machine)")
        } else {
            name.to_string()
        }
    });
    let named: Vec<String> = named.collect();
    format!(
        "say where this {language} block runs, after its language: ```{language} <machine>:<folder>; machines: {}",
        named.join(", ")
    )
}

fn file_reference(
    written: &str,
    machines: &[Machine],
    place: Place,
) -> Result<Option<AskReference>, String> {
    let target = written.trim();
    if target.is_empty()
        || target.starts_with('#')
        || target.starts_with("//")
        || WEB_URL.is_match(target)
    {
        return Ok(None);
    }
    let (host, rest) = match read_path(target, machines).map_err(|err| err.to_string())? {
        Some(named) => (named.machine.id, named.rest),
        None if SCHEME.is_match(target) && !FILE_AT_LINE.is_match(target) => return Ok(None),
        None => (place.host.to_string(), target.to_string()),
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let mut path = match path_unescape(rest) {
        Ok(path) => tolerant_text(&path).into_owned(),
        Err(_) => rest.to_string(),
    };
    if path.is_empty() {
        return Ok(None);
    }
    if !is_abs(&path) && path != "~" && !path.starts_with("~/") {
        if place.base_dir.is_empty() {
            return Ok(None);
        }
        path = join(&[place.base_dir, &path]);
    }
    Ok(Some(AskReference {
        kind: attn_protocol::AskReferenceKind::File,
        text: written.into(),
        host: Some(host),
        path: clean_path(&path),
        ..AskReference::default()
    }))
}

fn clean_path(path: &str) -> String {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let rest = clean(&format!("/{rest}"));
            format!("~{}", rest.strip_suffix('/').unwrap_or(&rest))
        }
        _ => clean(path),
    }
}

/// Where the node's first words are, or the lines of the block that it is in.
fn node_offset(tree: &Tree, node: NodeId) -> isize {
    let mut words = tree.within(node).filter_map(|node| match tree.kind(node) {
        Kind::Text(text) => Some(text.segment.start),
        _ => None,
    });
    let of_block = || {
        let mut holders = std::iter::successors(Some(node), |&node| tree.parent(node));
        holders.find_map(|holder| Some(tree.lines(holder).first()?.start))
    };
    words.next().or_else(of_block).unwrap_or_default()
}
