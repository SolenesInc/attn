use std::collections::HashSet;

use attn_foundation::protocol::RefusedError;
use attn_markdown::goldmark::{Kind, Segment, escape_url, parse_with_cell_paragraphs};
use attn_protocol::AskPart;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_rt::golang::filepath::{ext, join};
use attn_rt::golang::html::{self, Tokenizer};
use attn_rt::golang::text::{equal_fold, to_lower};
use attn_rt::golang::url::Url;
use attn_rt::golang::{quote, tolerant_text};

use super::links::written_target;
use super::plain::plain;
use super::questions;

/// The media type of an image that the app and the phone draw.
pub fn image_type(path: &str) -> Option<&'static str> {
    Some(match to_lower(ext(path.trim_end_matches('/'))).as_str() {
        ".bmp" => "image/bmp",
        ".gif" => "image/gif",
        ".jpeg" | ".jpg" => "image/jpeg",
        ".png" => "image/png",
        ".tif" | ".tiff" => "image/tiff",
        ".webp" => "image/webp",
        _ => return None,
    })
}

/// The file of each image that the ask shows, once.
pub fn image_paths(parts: &[AskPart], base_dir: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    let targets = rendered_markdown(parts).flat_map(image_targets);
    let paths = targets.filter_map(|target| resolve(base_dir, &target.src).ok());
    paths.filter(|path| seen.insert(path.clone())).collect()
}

const WHAT_ASKS_SHOW: &str = "an ask shows a diagram drawn in a ```mermaid code block, and a local PNG, JPEG, GIF, WebP, BMP or TIFF file written ![alt](path)";

/// Refuses an image that the app or the phone would not show.
pub fn shown_images(
    subject: &str,
    parts: &[AskPart],
    base_dir: &str,
) -> Result<Vec<String>, RefusedError> {
    let refused = |text| Err(RefusedError::new(REFUSAL_INVALID_INPUT, text));
    for InlineField { place, text } in inline_fields(subject, parts) {
        if let Some(target) = image_targets(text).first() {
            return refused(format!(
                "the ask shows the image {} in {place}, which shows only its alt text there; put the image in the ask's markdown or in the question's context lines below its first line",
                quote(&target.src)
            ));
        }
    }
    for target in rendered_markdown(parts).flat_map(image_targets) {
        if target.html {
            return refused(format!(
                "the ask shows {} in an HTML <img> tag, which the app leaves out; {WHAT_ASKS_SHOW}",
                target.src
            ));
        }
        if let Err(err) = resolve(base_dir, &target.src) {
            return refused(format!("{err}; {WHAT_ASKS_SHOW}"));
        }
    }
    Ok(image_paths(parts, base_dir))
}

/// A text of the ask that shows as one line.
struct InlineField<'a> {
    place: String,
    text: &'a str,
}

fn inline_fields<'a>(subject: &'a str, parts: &'a [AskPart]) -> Vec<InlineField<'a>> {
    let mut fields = vec![InlineField {
        place: "the subject".into(),
        text: subject,
    }];
    for (question, number) in questions(parts).zip(1..) {
        fields.push(InlineField {
            place: format!("the first line of question {number}"),
            text: &question.prompt,
        });
        for choice in &question.choices {
            let label = quote(&plain(&choice.label));
            fields.push(InlineField {
                place: format!("the choice {label} of question {number}"),
                text: &choice.label,
            });
            if let Some(description) = &choice.description {
                fields.push(InlineField {
                    place: format!("the note of choice {label} in question {number}"),
                    text: description,
                });
            }
        }
    }
    fields
}

fn rendered_markdown(parts: &[AskPart]) -> impl Iterator<Item = &str> {
    parts.iter().filter_map(|part| {
        let context = || part.question.as_ref()?.context.as_deref();
        part.markdown.as_deref().or_else(context)
    })
}

pub(super) struct ImageTarget {
    pub(super) src: String,
    html: bool,
}

pub(super) fn image_targets(markdown: &str) -> Vec<ImageTarget> {
    let document = parse_with_cell_paragraphs(markdown);
    let tree = &document.tree;
    let mut targets = Vec::new();
    let raw = |segments: &mut dyn Iterator<Item = &Segment>| {
        let values = segments.map(|segment| segment.value(markdown.as_bytes()));
        html_image_sources(&values.collect::<Vec<_>>().concat())
    };
    for node in tree.within(document.root) {
        match tree.kind(node) {
            Kind::Image { destination } => targets.push(ImageTarget {
                src: written_target(destination),
                html: false,
            }),
            Kind::RawHtml { segments } => targets.extend(raw(&mut segments.iter())),
            Kind::HtmlBlock { closure, .. } => {
                targets.extend(raw(&mut tree.lines(node).iter().chain(closure)));
            }
            _ => {}
        }
    }
    targets
}

fn html_image_sources(raw: &[u8]) -> Vec<ImageTarget> {
    let mut sources = Vec::new();
    let mut tokens = Tokenizer::new(raw);
    while let Some(kind) = tokens.next_token() {
        if !matches!(kind, html::Kind::StartTag | html::Kind::SelfClosingTag) {
            continue;
        }
        let tag = tokens.tag(kind);
        if tag.name != b"img" {
            continue;
        }
        let named = tag.attributes.iter().filter(|held| held.key == b"src");
        sources.extend(named.map(|src| ImageTarget {
            src: tolerant_text(&src.value).into(),
            html: true,
        }));
    }
    sources
}

/// The file that an image's target names, when the app and the phone show it.
pub fn resolve_image(base_dir: &str, target: &str) -> Option<String> {
    resolve(base_dir, target).ok()
}

fn resolve(base_dir: &str, target: &str) -> Result<String, String> {
    let given = target.trim();
    let target = escape_url(given);
    let remote = || {
        Err(format!(
            "the ask shows the remote image {given}, which the app and the phone do not fetch"
        ))
    };
    if target.is_empty() || target.starts_with('#') {
        return Err(format!(
            "the ask shows an image with no file ({})",
            quote(given)
        ));
    }
    if target.starts_with("//") {
        return remote();
    }
    let Ok(reference) = Url::parse(&target) else {
        return Err(format!(
            "the ask shows the image {}, which is no path",
            quote(given)
        ));
    };
    match reference.scheme.as_str() {
        "" | "file" => {}
        "data" => {
            return Err("the ask shows an image written as a data: URL, which the app and the phone do not draw".into());
        }
        _ => return remote(),
    }
    let resolved = Url::file(&join(&[base_dir, "ask.md"])).resolve_reference(&reference);
    if !resolved.host.is_empty() {
        return Err(format!(
            "the ask shows the image {given} from another machine, which the app and the phone do not fetch"
        ));
    }
    let path = tolerant_text(&resolved.path);
    if image_type(&path).is_some() {
        return Ok(path.into());
    }
    if equal_fold(ext(&path), ".svg") {
        return Err(format!(
            "the ask shows the SVG image {given}, which the app and the phone do not draw"
        ));
    }
    Err(format!(
        "the ask shows {given} as an image, which is no image file the app and the phone show"
    ))
}
