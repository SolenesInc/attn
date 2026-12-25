//! Folds the files beside a page into it, so that a phone can show the page alone.

use std::sync::LazyLock;

use attn_rt::files::Fs;
use attn_rt::golang::filepath::{dir as folder_of, ext, is_abs, join};
use attn_rt::golang::html::{self, Kind, Tag, Tokenizer};
use attn_rt::golang::mime;
use attn_rt::golang::text::{PathError, to_lower};
use attn_rt::golang::tolerant_text;
use attn_rt::golang::url::Url;
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use regex::bytes::{Captures, Regex};

use crate::disk;

static CSS_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?-u)url\([\t\n\f\r ]*(?:"([^"]*)"|'([^']*)'|([^)\t\n\f\r ]*))[\t\n\f\r ]*\)"#)
        .expect("the pattern is valid")
});

static CSS_IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?-u)@import[\t\n\f\r ]+(?:url\([\t\n\f\r ]*)?["']?([^"');\t\n\f\r ]+)["']?[\t\n\f\r ]*\)?[^;]*;"#,
    )
    .expect("the pattern is valid")
});

const CSS_IMPORT_DEPTH: usize = 4;

/// Refuses a version the phone cannot show: its web view shows 14 MiB and goes blank at 15 to 16 MiB on Android; the largest
/// of 243 real pages is 6.5 MB, 15.2 MB only with a video inlined.
pub const MAX_BYTES: usize = 12 << 20;

/// Warns on a version that reaches a phone slowly: 90% of real pages are under 1.2 MB, and 2 MB takes 0.9 s to reach a phone
/// on broadband.
pub const WARN_BYTES: usize = 2 << 20;

fn type_of(fs: &Fs, path: &str) -> &'static str {
    match &to_lower(ext(path))[..] {
        ".svg" => "image/svg+xml",
        ".png" => "image/png",
        ".jpg" | ".jpeg" => "image/jpeg",
        ".gif" => "image/gif",
        ".webp" => "image/webp",
        ".avif" => "image/avif",
        ".ico" => "image/x-icon",
        ".woff" => "font/woff",
        ".woff2" => "font/woff2",
        ".ttf" => "font/ttf",
        ".otf" => "font/otf",
        ".mp4" => "video/mp4",
        ".webm" => "video/webm",
        ".mp3" => "audio/mpeg",
        ".wav" => "audio/wav",
        ".json" => "application/json",
        ".css" => "text/css",
        ".js" => "text/javascript",
        _ => match mime::by_extension(fs, ext(path)) {
            "" => "application/octet-stream",
            kind => kind,
        },
    }
}

/// Whether the reference names a file beside the page.
fn relative(reference: &str) -> bool {
    let reference = reference.trim();
    if reference.is_empty() || reference.starts_with('#') || reference.starts_with("//") {
        return false;
    }
    Url::parse(reference)
        .is_ok_and(|url| url.scheme.is_empty() && url.host.is_empty() && !url.path.is_empty())
}

fn replace(text: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(first) = rest.first() {
        if let Some(after) = rest.strip_prefix(from) {
            out.extend(to);
            rest = after;
        } else {
            out.push(*first);
            rest = &rest[1..];
        }
    }
    out
}

struct Snapshot<'a> {
    fs: &'a Fs,
    warnings: Vec<String>,
}

impl Snapshot<'_> {
    fn warn(&mut self, text: String) {
        if !self.warnings.contains(&text) {
            self.warnings.push(text);
        }
    }

    fn read(&mut self, dir: &str, reference: &str) -> Option<(String, Vec<u8>)> {
        let url = Url::parse(reference.trim()).ok()?;
        if url.path.is_empty() {
            return None;
        }
        let mut path = tolerant_text(&url.path).into_owned();
        if !is_abs(&path) {
            path = join(&[dir, &path]);
        }
        match self.fs.read(&path) {
            Ok(data) => Some((path, data)),
            Err(_) => {
                self.warn(format!(
                    "{reference} is missing, so the artifact shows it broken"
                ));
                None
            }
        }
    }

    fn data_uri(&mut self, dir: &str, reference: &[u8]) -> Option<String> {
        let reference = tolerant_text(reference);
        if !relative(&reference) {
            return None;
        }
        let (path, data) = self.read(dir, &reference)?;
        let kind = type_of(self.fs, &path);
        Some(format!(
            "data:{kind};base64,{}",
            BASE64_STANDARD.encode(data)
        ))
    }

    fn css(&mut self, dir: &str, text: &[u8], depth: usize) -> Vec<u8> {
        let imported = CSS_IMPORT.replace_all(text, |found: &Captures| {
            let whole = found[0].to_vec();
            let reference = tolerant_text(&found[1]);
            if depth >= CSS_IMPORT_DEPTH || !relative(&reference) {
                return whole;
            }
            match self.read(dir, &reference) {
                Some((path, data)) => self.css(&folder_of(&path), &data, depth + 1),
                None => whole,
            }
        });
        let folded = CSS_URL.replace_all(&imported, |found: &Captures| {
            let mut quoted = found.iter().skip(1).flatten();
            let reference = quoted
                .next()
                .map_or(&b""[..], |reference| reference.as_bytes());
            match self.data_uri(dir, reference) {
                Some(uri) => format!("url(\"{uri}\")").into_bytes(),
                None => found[0].to_vec(),
            }
        });
        folded.into_owned()
    }

    /// Whether the attribute now holds a file.
    fn inline(&mut self, dir: &str, tag: &mut Tag, key: &str) -> bool {
        let Some(value) = value_mut(tag, key) else {
            return false;
        };
        match self.data_uri(dir, value) {
            Some(uri) => {
                *value = uri.into_bytes();
                true
            }
            None => false,
        }
    }

    fn inline_srcset(&mut self, dir: &str, tag: &mut Tag) -> bool {
        let Some(value) = value_mut(tag, "srcset") else {
            return false;
        };
        let mut changed = false;
        let mut candidates: Vec<Vec<u8>> =
            value.split(|byte| *byte == b',').map(Vec::from).collect();
        for candidate in &mut candidates {
            let text = tolerant_text(candidate).into_owned();
            let mut fields = text.split_whitespace();
            let first = fields.next().unwrap_or_default();
            if let Some(uri) = self.data_uri(dir, first.as_bytes()) {
                let fields: Vec<&str> = std::iter::once(&uri[..]).chain(fields).collect();
                *candidate = fields.join(" ").into_bytes();
                changed = true;
            }
        }
        *value = candidates.join(&b", "[..]);
        changed
    }

    fn fold(&mut self, dir: &str, page: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(page.len());
        let mut tokens = Tokenizer::new(page);
        let mut in_style = false;
        while let Some(kind) = tokens.next_token() {
            let raw = tokens.raw();
            match kind {
                Kind::Text if in_style => out.extend(self.css(dir, raw, 0)),
                Kind::StartTag | Kind::SelfClosingTag => {
                    let tag = tokens.tag(kind);
                    if tag.name == b"style" {
                        in_style = kind == Kind::StartTag;
                    }
                    match self.fold_tag(dir, tag) {
                        Some(folded) => out.extend(folded),
                        None => out.extend(raw),
                    }
                }
                _ => {
                    in_style &= kind != Kind::EndTag;
                    out.extend(raw);
                }
            }
        }
        out
    }

    /// What takes the tag's place, or nothing when it stays as it is.
    fn fold_tag(&mut self, dir: &str, mut tag: Tag) -> Option<Vec<u8>> {
        let mut changed = false;
        if let Some(style) = value_mut(&mut tag, "style")
            && style.windows(4).any(|part| part == b"url(")
        {
            let folded = self.css(dir, style, 0);
            changed = folded != *style;
            *style = folded;
        }
        match &tag.name.clone()[..] {
            b"img" | b"source" | b"audio" | b"video" | b"track" | b"input" => {
                changed |= self.inline(dir, &mut tag, "src");
                changed |= self.inline(dir, &mut tag, "poster");
                changed |= self.inline_srcset(dir, &mut tag);
            }
            b"image" | b"feimage" => {
                changed |= self.inline(dir, &mut tag, "href");
                changed |= self.inline(dir, &mut tag, "xlink:href");
            }
            b"iframe" | b"frame" | b"object" | b"embed" => {
                for framed in ["src", "data"].map(|key| text_of(&tag, key)) {
                    if relative(&framed) {
                        self.warn(format!(
                            "the frame of {framed} is not folded in, so it shows empty"
                        ));
                    }
                }
            }
            b"a" | b"area" => {
                let target = text_of(&tag, "href");
                if relative(&target) {
                    self.warn(format!("link to {target} is dead"));
                }
            }
            b"link" => {
                let (rel, href) = (to_lower(&text_of(&tag, "rel")), text_of(&tag, "href"));
                if rel.contains("stylesheet") && relative(&href) {
                    if let Some((sheet, data)) = self.read(dir, &href) {
                        return Some(self.style_element(&sheet, &data, &tag));
                    }
                } else if rel.contains("icon") || rel.contains("preload") {
                    changed |= self.inline(dir, &mut tag, "href");
                }
            }
            b"script" => {
                let src = text_of(&tag, "src");
                if relative(&src)
                    && let Some((_, data)) = self.read(dir, &src)
                {
                    return Some(script_element(tag, &data));
                }
            }
            _ => {}
        }
        changed.then(|| tag.write())
    }

    fn style_element(&mut self, sheet: &str, data: &[u8], link: &Tag) -> Vec<u8> {
        let mut out = b"<style".to_vec();
        let media = value_of(link, "media").unwrap_or_default();
        if !media.is_empty() {
            out.extend(b" media=\"");
            out.extend(html::escape(media));
            out.push(b'"');
        }
        out.push(b'>');
        let css = self.css(&folder_of(sheet), data, 0);
        out.extend(replace(&css, b"</style", b"<\\/style"));
        out.extend(b"</style>");
        out
    }
}

fn script_element(mut tag: Tag, data: &[u8]) -> Vec<u8> {
    let dropped: [&[u8]; 3] = [b"src", b"integrity", b"crossorigin"];
    tag.attributes
        .retain(|attribute| !dropped.contains(&&attribute.key[..]));
    let mut out = tag.write();
    let body = replace(data, b"</script", b"<\\/script");
    out.extend(replace(&body, b"<!--", b"<\\!--"));
    if tag.closes_itself {
        out.extend(b"</script>");
    }
    out
}

fn value_of<'a>(tag: &'a Tag, key: &str) -> Option<&'a [u8]> {
    let mut attributes = tag.attributes.iter();
    let found = attributes.find(|attribute| attribute.key == key.as_bytes());
    found.map(|attribute| &attribute.value[..])
}

fn text_of(tag: &Tag, key: &str) -> String {
    tolerant_text(value_of(tag, key).unwrap_or_default()).into_owned()
}

fn value_mut<'a>(tag: &'a mut Tag, key: &str) -> Option<&'a mut Vec<u8>> {
    let mut attributes = tag.attributes.iter_mut();
    let found = attributes.find(|attribute| attribute.key == key.as_bytes());
    found.map(|attribute| &mut attribute.value)
}

/// The page with its files in it, and what the reader will miss.
pub fn snapshot(fs: &Fs, path: &str) -> Result<(Vec<u8>, Vec<String>), PathError> {
    let page = disk::read(fs, path)?;
    let mut snapshot = Snapshot {
        fs,
        warnings: Vec::new(),
    };
    let folded = snapshot.fold(&folder_of(path), &page);
    Ok((folded, snapshot.warnings))
}
