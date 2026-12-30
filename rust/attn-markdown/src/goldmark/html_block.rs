use std::sync::LazyLock;

use regex::bytes::Regex;

use super::ast::{Kind, NodeId};
use super::parser::{CLOSE, CONTINUE, Context, NO_CHILDREN};
use super::text::Reader;
use super::util::{index_of, is_blank};

const ALLOWED_BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "base",
    "basefont",
    "blockquote",
    "body",
    "caption",
    "center",
    "col",
    "colgroup",
    "dd",
    "details",
    "dialog",
    "dir",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "frame",
    "frameset",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "head",
    "header",
    "hr",
    "html",
    "iframe",
    "legend",
    "li",
    "link",
    "main",
    "menu",
    "menuitem",
    "meta",
    "nav",
    "noframes",
    "ol",
    "optgroup",
    "option",
    "p",
    "param",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "title",
    "tr",
    "track",
    "ul",
];

fn is_block_tag(name: &str) -> bool {
    ALLOWED_BLOCK_TAGS.binary_search(&name).is_ok()
}

macro_rules! pattern {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new($pattern).expect("static HTML block regex literal is valid")
        });
    };
}

pattern!(
    TYPE_1_OPEN,
    r"^(?i-u)[ ]{0,3}<((?:s|\xC5\xBF)cript|pre|(?:s|\xC5\xBF)tyle|textarea)(?:[\t\n\f\r ].*|>.*|/>.*|)(?:\r\n|\n)?$"
);
pattern!(
    TYPE_1_CLOSE,
    r"(?i-u)</(?:(?:s|\xC5\xBF)cript|pre|(?:s|\xC5\xBF)tyle|textarea)>"
);
pattern!(TYPE_4_OPEN, r"^(?-u)[ ]{0,3}<![A-Z]+.*(?:\r\n|\n)?$");
pattern!(
    TYPE_6,
    r"^(?-u)[ ]{0,3}<(?:/[ ]*)?([a-zA-Z]+[a-zA-Z0-9\-]*)(?:[ ].*|>.*|/>.*|)(?:\r\n|\n)?$"
);
pattern!(
    TYPE_7,
    r#"^(?-u)[ ]{0,3}<(/[ ]*)?([a-zA-Z]+[a-zA-Z0-9\-]*)((?:[\r\n \t]+[a-zA-Z_:][a-zA-Z0-9:._-]*(?:[\r\n \t]*=[\r\n \t]*(?:[^"'=<>`\x00-\x20]+|'[^']*'|"[^"]*"))?)*)[ ]*(?:>|/>)[ ]*(?:\r\n|\n)?$"#
);

fn opened_type(line: &[u8], after_paragraph: bool) -> Option<u8> {
    let indent = line.iter().take_while(|&&b| b == b' ').count();
    let tag = if indent > 3 { &[][..] } else { &line[indent..] };
    if TYPE_1_OPEN.is_match(line) {
        return Some(1);
    }
    if tag.starts_with(b"<!--") {
        return Some(2);
    }
    if tag.starts_with(b"<?") {
        return Some(3);
    }
    if TYPE_4_OPEN.is_match(line) {
        return Some(4);
    }
    if tag.starts_with(b"<![CDATA[") {
        return Some(5);
    }
    let name = |found: &regex::bytes::Captures, group: usize| {
        String::from_utf8_lossy(&found[group]).to_ascii_lowercase()
    };
    if let Some(found) = TYPE_7.captures(line) {
        let tag_name = name(&found, 2);
        if is_block_tag(&tag_name) {
            return Some(6);
        }
        let is_close_tag = found.get(1).is_some_and(|slash| slash.as_bytes() == b"/");
        let has_attributes = !found[3].is_empty();
        if !matches!(tag_name.as_str(), "script" | "style" | "pre")
            && !after_paragraph
            && !(is_close_tag && has_attributes)
        {
            return Some(7);
        }
    }
    let found = TYPE_6.captures(line)?;
    is_block_tag(&name(&found, 1)).then_some(6)
}

pub(super) fn open(reader: &mut Reader, pc: &mut Context) -> Option<(NodeId, u8)> {
    let (line, segment) = reader.peek_line()?;
    let after_paragraph = pc
        .last_opened()
        .is_some_and(|last| pc.tree.is_paragraph(last.node));
    let html_type = opened_type(&line, after_paragraph)?;
    reader.advance_to_eol();
    let node = pc.tree.add(Kind::HtmlBlock {
        html_type,
        closure: None,
    });
    pc.tree.lines_mut(node).push(segment);
    Some((node, NO_CHILDREN))
}

fn closes(html_type: u8, line: &[u8]) -> bool {
    match html_type {
        1 => TYPE_1_CLOSE.is_match(line),
        2 => index_of(line, b"-->").is_some(),
        3 => index_of(line, b"?>").is_some(),
        4 => line.contains(&b'>'),
        5 => index_of(line, b"]]>").is_some(),
        _ => false,
    }
}

pub(super) fn continue_block(node: NodeId, reader: &mut Reader, pc: &mut Context) -> u8 {
    let Some((line, segment)) = reader.peek_line() else {
        return CLOSE;
    };
    let only_line = match pc.tree.lines(node) {
        [only] => Some(only.value(reader.source)),
        _ => None,
    };
    let Kind::HtmlBlock { html_type, closure } = pc.tree.kind_mut(node) else {
        panic!("only HTML blocks continue here");
    };
    if *html_type >= 6 && is_blank(&line) {
        return CLOSE;
    }
    if only_line.is_some_and(|first| closes(*html_type, &first)) {
        return CLOSE;
    }
    if closes(*html_type, &line) {
        *closure = Some(segment);
        reader.advance_to_eol();
        return CLOSE;
    }
    pc.tree.lines_mut(node).push(segment);
    reader.advance_to_eol();
    CONTINUE
}
