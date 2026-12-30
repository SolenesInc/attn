use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::LazyLock;

use attn_protocol::go_values::MAX_ICON_SVG_BYTES;
use attn_rt::golang::text::{is_digit, is_letter, to_lower};
use attn_rt::panics;
use regex::{Captures, Regex};
use resvg::tiny_skia::{Pixmap, Transform};
use resvg::usvg;

use super::color::is_color;
use super::xml::{Attr, Decoder, Name, Token, escape_into};

/// The side in pixels of the PNG a phone draws: its 15 point mark at 3x.
pub const ICON_PNG_SIDE: u32 = 48;

/// The side in pixels of a harness logo PNG for a phone: 24 pt at 3x.
pub const HARNESS_LOGO_PNG_SIDE: u32 = 72;

const SVG_NAMESPACE: &str = "http://www.w3.org/2000/svg";
const XLINK_NAMESPACE: &str = "http://www.w3.org/1999/xlink";
const CURRENT_COLOR_ON_ANY_THEME: &str = "#808080";

const SHAPES: [&str; 7] = [
    "path", "circle", "ellipse", "rect", "line", "polyline", "polygon",
];
const NON_RENDERING_CONTAINERS: [&str; 4] = ["defs", "clipPath", "mask", "symbol"];
const OTHER_ELEMENTS: [&str; 12] = [
    "svg",
    "g",
    "defs",
    "symbol",
    "use",
    "title",
    "desc",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
];
const STYLE_PROPERTIES: [&str; 18] = [
    "color",
    "fill",
    "fill-opacity",
    "fill-rule",
    "clip-rule",
    "opacity",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stop-color",
    "stop-opacity",
    "clip-path",
    "mask",
];
const PAINT_PROPERTIES: [&str; 4] = ["color", "fill", "stroke", "stop-color"];
const OTHER_ATTRIBUTES: [&str; 29] = [
    "id",
    "viewBox",
    "width",
    "height",
    "preserveAspectRatio",
    "transform",
    "d",
    "cx",
    "cy",
    "r",
    "rx",
    "ry",
    "x",
    "y",
    "x1",
    "y1",
    "x2",
    "y2",
    "fx",
    "fy",
    "points",
    "offset",
    "gradientUnits",
    "gradientTransform",
    "spreadMethod",
    "clipPathUnits",
    "maskUnits",
    "maskContentUnits",
    "href",
];

/// An icon that draws only from its own file, with the picture of it for a phone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IconSvg {
    pub svg: String,
    pub png: Vec<u8>,
}

/// Draws on the caller's thread, which needs to be one of its own: an icon of 32 KB of shapes takes 9 ms to 0.9 s, and a `<use>`
/// that multiplies takes up to 10 s before the renderer's limit of a million nodes refuses it.
pub fn parse_icon_svg(raw: &str) -> Result<IconSvg, String> {
    if raw.len() as i64 > MAX_ICON_SVG_BYTES {
        return Err(format!(
            "the SVG is {} bytes; an icon is at most {MAX_ICON_SVG_BYTES}",
            raw.len()
        ));
    }
    let clean = sanitize(raw).map_err(|err| format!("the SVG is not an icon: {err}"))?;
    let png =
        rasterize(&clean.drawn()).map_err(|err| format!("attn cannot draw this SVG: {err}"))?;
    Ok(IconSvg {
        svg: clean.kept(),
        png,
    })
}

struct Sanitized {
    root: String,
    /// The root without the size and the fit that it asks for, because the picture shows its viewBox and no more.
    root_to_draw: String,
    gradients: String,
    rest: String,
}

impl Sanitized {
    fn kept(&self) -> String {
        [&self.root[..], &self.gradients, &self.rest].concat()
    }

    /// Without masks and clip paths. Go's picture has none, and a chain of them doubles the work with each link: one
    /// of 20 masks in 3 KB draws for over a minute.
    fn drawn(&self) -> String {
        let drawn = [&self.root_to_draw[..], &self.gradients, &self.rest].concat();
        MASKED.replace_all(&drawn, "").into_owned()
    }
}

struct Open {
    name: String,
    id: String,
    keeps_text: bool,
    color: String,
    non_rendering: bool,
    has_shape: bool,
    uses: Vec<String>,
}

fn is_shape(name: &str) -> bool {
    SHAPES.contains(&name)
}

fn is_use_target(name: &str) -> bool {
    matches!(name, "g" | "symbol" | "svg" | "use") || is_shape(name)
}

fn sanitize(raw: &str) -> Result<Sanitized, String> {
    let mut decoder = Decoder::new(raw);
    let mut root: Option<(String, String)> = None;
    let (mut rest, mut gradients) = (String::new(), String::new());
    let (mut depth, mut skipping, mut non_rendering, mut in_gradient) = (0, 0, 0, 0);
    let mut keeps_shape = false;
    let mut drawable: HashSet<String> = HashSet::new();
    let mut uses_of: HashMap<String, Vec<String>> = HashMap::new();
    let mut rendered_uses: Vec<String> = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    while let Some(token) = decoder.token()? {
        match token {
            Token::Start { name, attrs } => {
                depth += 1;
                if skipping > 0 {
                    skipping += 1;
                    continue;
                }
                let tag = &name.local[..];
                if depth == 1 {
                    if tag != "svg" || root.is_some() {
                        return Err("its root element is not <svg>".into());
                    }
                    if !attrs.iter().any(|attr| is_plain(&attr.name, "viewBox")) {
                        return Err("<svg> needs a viewBox".into());
                    }
                }
                let of_svg = name.space.is_empty() || name.space == SVG_NAMESPACE;
                if !of_svg || !is_shape(tag) && !OTHER_ELEMENTS.contains(&tag) {
                    if depth == 1 {
                        root = Some(Default::default());
                    }
                    skipping = 1;
                    continue;
                }
                let is_non_rendering = NON_RENDERING_CONTAINERS.contains(&tag);
                if is_non_rendering {
                    non_rendering += 1;
                }
                let renders = non_rendering == 0 && in_gradient == 0;
                keeps_shape |= is_shape(tag) && renders;
                let attrs = kept_attributes(&attrs);
                let mut uses = Vec::new();
                if tag == "use" {
                    let target = value_of(&attrs, "href").strip_prefix('#');
                    if let Some(target) = target.filter(|target| !target.is_empty()) {
                        match renders {
                            true => rendered_uses.push(target.into()),
                            false => uses.push(target.into()),
                        }
                    }
                }
                let own = value_of(&attrs, "color");
                let inherits = ["", "currentColor", "inherit"]
                    .iter()
                    .any(|word| own.eq_ignore_ascii_case(word));
                let color = match (inherits, open.last()) {
                    (false, _) => own.to_string(),
                    (true, Some(parent)) => parent.color.clone(),
                    (true, None) => CURRENT_COLOR_ON_ANY_THEME.into(),
                };
                if in_gradient > 0 || tag.ends_with("Gradient") {
                    in_gradient += 1;
                }
                if depth == 1 {
                    let mut to_draw = attrs.clone();
                    to_draw.retain(|(name, _)| {
                        !matches!(&name[..], "width" | "height" | "preserveAspectRatio")
                    });
                    root = Some((
                        start_tag(tag, &attrs, &color, true),
                        start_tag(tag, &to_draw, &color, true),
                    ));
                } else {
                    let body = if in_gradient > 0 {
                        &mut gradients
                    } else {
                        &mut rest
                    };
                    body.push_str(&start_tag(tag, &attrs, &color, false));
                }
                open.push(Open {
                    id: value_of(&attrs, "id").into(),
                    keeps_text: matches!(tag, "title" | "desc"),
                    color,
                    non_rendering: is_non_rendering,
                    has_shape: is_shape(tag),
                    uses,
                    name: name.local,
                });
            }
            Token::End { name } => {
                depth -= 1;
                if skipping > 0 {
                    skipping -= 1;
                    continue;
                }
                let body = if in_gradient > 0 {
                    &mut gradients
                } else {
                    &mut rest
                };
                body.push_str(&format!("</{}>", name.local));
                in_gradient = (in_gradient - 1).max(0);
                let Some(mut closed) = open.pop() else {
                    continue;
                };
                if closed.non_rendering {
                    non_rendering -= 1;
                }
                if !closed.id.is_empty() && is_use_target(&closed.name) {
                    if closed.has_shape {
                        drawable.insert(closed.id.clone());
                    }
                    let uses = uses_of.entry(closed.id).or_default();
                    uses.extend(closed.uses.iter().cloned());
                }
                let parent = open.last_mut().filter(|parent| is_use_target(&parent.name));
                if let Some(parent) = parent.filter(|_| !closed.non_rendering) {
                    parent.has_shape |= closed.has_shape;
                    parent.uses.append(&mut closed.uses);
                }
            }
            Token::Text(text) => {
                if skipping == 0 && open.last().is_some_and(|open| open.keeps_text) {
                    let body = if in_gradient > 0 {
                        &mut gradients
                    } else {
                        &mut rest
                    };
                    escape_into(body, &text);
                }
            }
        }
    }
    let Some((root, root_to_draw)) = root else {
        return Err("it holds no <svg> element".into());
    };
    if !keeps_shape && !use_draws_shape(rendered_uses, &drawable, &uses_of) {
        return Err(
            "nothing in it draws: attn keeps shapes and paths only, so convert <text> to paths"
                .into(),
        );
    }
    Ok(Sanitized {
        root,
        root_to_draw,
        gradients,
        rest,
    })
}

type Kept = Vec<(String, String)>;

fn start_tag(tag: &str, attrs: &Kept, color: &str, is_root: bool) -> String {
    let mut text = format!("<{tag}");
    if is_root {
        text.push_str(&format!(r#" xmlns="{SVG_NAMESPACE}""#));
    }
    for (name, value) in attrs.iter().filter(|(name, _)| name != "color") {
        let current = value.eq_ignore_ascii_case("currentColor");
        text.push_str(&format!(r#" {name}=""#));
        escape_into(&mut text, if current { color } else { value });
        text.push('"');
    }
    text.push('>');
    text
}

fn use_draws_shape(
    targets: Vec<String>,
    drawable: &HashSet<String>,
    uses_of: &HashMap<String, Vec<String>>,
) -> bool {
    let mut seen = HashSet::new();
    let mut queue = VecDeque::from(targets);
    while let Some(id) = queue.pop_front() {
        if drawable.contains(&id) {
            return true;
        }
        if seen.insert(id.clone()) {
            queue.extend(uses_of.get(&id).into_iter().flatten().cloned());
        }
    }
    false
}

fn value_of<'a>(attrs: &'a Kept, name: &str) -> &'a str {
    let mut attrs = attrs.iter();
    let named = attrs.find(|(held, _)| held == name);
    named.map_or("", |(_, value)| value)
}

fn is_plain(name: &Name, local: &str) -> bool {
    name.space.is_empty() && name.local == local
}

/// The attributes that stay, and after them those that a style declares. A later one takes an earlier one's place.
fn kept_attributes(attrs: &[Attr]) -> Kept {
    let mut kept = Kept::new();
    let mut keep = |attr: &Attr| {
        let Some(value) = kept_attribute(attr) else {
            return;
        };
        let name = &attr.name.local;
        match kept.iter_mut().find(|(held, _)| held == name) {
            Some((_, held)) => *held = value,
            None => kept.push((name.clone(), value)),
        }
    };
    attrs.iter().for_each(&mut keep);
    for style in attrs.iter().filter(|attr| is_plain(&attr.name, "style")) {
        for declaration in style.value.split(';') {
            let (property, value) = declaration.split_once(':').unwrap_or((declaration, ""));
            let property = to_lower(property.trim());
            let value = value.split('!').next().unwrap_or(value).trim();
            if STYLE_PROPERTIES.contains(&&property[..]) && renderer_reads(&property, value) {
                keep(&Attr {
                    name: Name {
                        space: String::new(),
                        local: property,
                    },
                    value: value.into(),
                });
            }
        }
    }
    kept
}

/// What follows `url(`, in either case.
fn after_url(value: &str) -> Option<&str> {
    let (start, after) = value.split_at_checked(4)?;
    start.eq_ignore_ascii_case("url(").then_some(after)
}

fn takes_paint(property: &str) -> bool {
    matches!(property, "fill" | "stroke")
}

fn renderer_reads(property: &str, value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    if !PAINT_PROPERTIES.contains(&property) || value.eq_ignore_ascii_case("currentColor") {
        return true;
    }
    if after_url(value).is_some() {
        return local_url(value, takes_paint(property)).is_some();
    }
    if value.eq_ignore_ascii_case("transparent") {
        return takes_paint(property);
    }
    is_color(value)
}

fn kept_attribute(attr: &Attr) -> Option<String> {
    let (space, name) = (&attr.name.space[..], &attr.name.local[..]);
    let value = attr.value.trim();
    if name == "href" {
        let kept = value.starts_with('#') && matches!(space, "" | XLINK_NAMESPACE | "xlink");
        return kept.then(|| value.into());
    }
    if !space.is_empty() || !STYLE_PROPERTIES.contains(&name) && !OTHER_ATTRIBUTES.contains(&name) {
        return None;
    }
    if name == "d" {
        return Some(space_arc_flags(value));
    }
    if to_lower(value).contains("url(") {
        return local_url(value, takes_paint(name));
    }
    if takes_paint(name) && value.eq_ignore_ascii_case("transparent") {
        return Some("none".into());
    }
    Some(value.into())
}

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("the pattern is valid")
}

static ARC_COMMAND: LazyLock<Regex> = LazyLock::new(|| pattern("[aA][^A-DF-Za-df-z]*"));
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"^[\t\n\f\r ,]*([-+]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][-+]?[0-9]+)?)")
});
static ARC_FLAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[\t\n\f\r ,]*([01])"));

/// The next arc's arguments and what follows it. Each argument is as long as it can be, whatever that leaves the next.
fn cut_arc(path: &str) -> Option<([&str; 7], &str)> {
    let (number, flag) = (&*NUMBER, &*ARC_FLAG);
    let mut arc = [""; 7];
    let mut rest = path;
    for (at, argument) in [number, number, number, flag, flag, number, number]
        .iter()
        .enumerate()
    {
        let found = argument.captures(rest)?;
        arc[at] = found.get(1)?.as_str();
        rest = &rest[found[0].len()..];
    }
    Some((arc, rest))
}

static MASKED: LazyLock<Regex> = LazyLock::new(|| pattern(r#" (?:mask|clip-path)="[^"]*""#));

/// Puts a space between the two flags of an arc and what follows them, which not every renderer reads without one.
fn space_arc_flags(path: &str) -> String {
    let spaced = ARC_COMMAND.replace_all(path, |command: &Captures| {
        let (letter, mut rest) = command[0].split_at(1);
        let mut spaced = letter.to_string();
        while let Some((arc, after)) = cut_arc(rest) {
            spaced = spaced + " " + &arc.join(" ");
            rest = after;
        }
        format!("{spaced} {rest}")
    });
    spaced.into_owned()
}

/// A reference into the file itself, without the quotes and the fallback that it was written with.
fn local_url(value: &str, takes_fallback: bool) -> Option<String> {
    let (inner, fallback) = after_url(value)?.split_once(')')?;
    let inner = inner.trim();
    let unquoted = ['\'', '"'].iter().find_map(|quote| {
        let inner = inner.strip_prefix(*quote)?;
        inner.strip_suffix(*quote)
    });
    let id = unquoted.unwrap_or(inner).strip_prefix('#')?;
    let named = |c| matches!(c, '-' | '_' | '.' | ':') || is_letter(c) || is_digit(c);
    if id.is_empty() || !id.chars().all(named) {
        return None;
    }
    let fallback = fallback.trim();
    let known = ["none", "currentColor", "transparent"]
        .iter()
        .any(|word| fallback.eq_ignore_ascii_case(word));
    let kept = fallback.is_empty() || takes_fallback && (known || is_color(fallback));
    kept.then(|| format!("url(#{id})"))
}

/// The renderer walks a drawing as deep as it nests, 1,024 levels at most.
const RENDERER_STACK: usize = 64 << 20;

fn rasterize(svg: &str) -> Result<Vec<u8>, String> {
    let drawn = stacker::grow(RENDERER_STACK, || panics::catch(|| draw(svg)));
    drawn.unwrap_or_else(|crash| {
        Err(format!(
            "the renderer crashed on it ({crash}); simplify it, for instance by pointing each <use> at a shape that is not nested inside a group in <defs>"
        ))
    })
}

fn has_area(view_box: &str) -> bool {
    let mut sides = Vec::new();
    let mut rest = view_box;
    while let Some(found) = NUMBER.captures(rest) {
        sides.push(found[1].parse().unwrap_or(0.0));
        rest = &rest[found[0].len()..];
    }
    let positive = |side: f32| side.is_finite() && side > 0.0;
    rest.trim().is_empty()
        && matches!(sides[..], [_, _, width, height] if positive(width) && positive(height))
}

fn render_pixmap(
    document: &usvg::roxmltree::Document,
    side: u32,
    options: &usvg::Options,
) -> Result<Pixmap, String> {
    let icon = usvg::Tree::from_xmltree(document, options).map_err(|err| err.to_string())?;
    let target = side as f32;
    let (width, height) = (icon.size().width(), icon.size().height());
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        return Err("the picture has no area".into());
    }
    let scale = (target / width).min(target / height);
    let place = Transform::from_translate(
        (target - width * scale) / 2.0,
        (target - height * scale) / 2.0,
    )
    .pre_scale(scale, scale);
    let mut picture =
        Pixmap::new(side, side).ok_or_else(|| "the picture has no area".to_string())?;
    resvg::render(&icon, place, &mut picture.as_mut());
    Ok(picture)
}

fn draw(svg: &str) -> Result<Vec<u8>, String> {
    let document = usvg::roxmltree::Document::parse(svg).map_err(|err| err.to_string())?;
    let view_box = document.root_element().attribute("viewBox");
    if !view_box.is_some_and(has_area) {
        return Err("its viewBox has no area".into());
    }
    let picture = render_pixmap(&document, ICON_PNG_SIDE, &usvg::Options::default())?;
    picture.encode_png().map_err(|err| err.to_string())
}

/// Rasterizes a square harness logo SVG fragment (`view` and `body`) into a monochrome black-alpha PNG.
pub fn rasterize_monochrome_svg(view: f64, body: &str, side: u32) -> Result<Vec<u8>, String> {
    if !view.is_finite() || view <= 0.0 {
        return Err("the logo view must be positive".into());
    }
    if body.trim().is_empty() {
        return Err("the logo body is empty".into());
    }
    if side == 0 {
        return Err("the output size must be positive".into());
    }
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{view}" height="{view}" viewBox="0 0 {view} {view}" color="#000">{body}</svg>"##
    );
    let drawn = stacker::grow(RENDERER_STACK, || {
        panics::catch(|| draw_monochrome(&svg, side))
    });
    drawn.unwrap_or_else(|crash| Err(format!("the renderer crashed on the logo ({crash})")))
}

fn draw_monochrome(svg: &str, side: u32) -> Result<Vec<u8>, String> {
    let document = usvg::roxmltree::Document::parse(svg).map_err(|err| err.to_string())?;
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        ..usvg::Options::default()
    };
    let mut picture = render_pixmap(&document, side, &options)?;
    let mut drew = false;
    for px in picture.data_mut().as_chunks_mut::<4>().0 {
        if px[3] > 0 {
            drew = true;
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        }
    }
    if !drew {
        return Err("the logo drew nothing".into());
    }
    picture.encode_png().map_err(|err| err.to_string())
}
