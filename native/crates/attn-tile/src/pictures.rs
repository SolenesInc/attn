//! The pictures module screens draw with `ui.image`: what the host gives a screen, and what each
//! of its drawings showed.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use rune::{Image, ImageCache, ImageLimits, SurfaceFit};

/// The pictures a host gives the screens of one module, by the `src` a screen names: the image
/// once it is there, `None` when the host cannot show it. A `src` the map lacks is still coming.
pub type Pictures = Rc<HashMap<String, Option<Image>>>;

/// The pictures one drawing showed, each with the widest it drew it, in points.
pub type Drawn = BTreeMap<String, f32>;

/// What `ui.image` shows for its `src`.
pub(crate) enum Shown {
    Coming,
    Missing,
    Image(Image),
}

pub(crate) fn shown(pictures: Option<&Pictures>, src: &str) -> Shown {
    match pictures.map(|p| p.get(src)) {
        None | Some(Some(None)) => Shown::Missing,
        Some(None) => Shown::Coming,
        Some(Some(Some(image))) => Shown::Image(image.clone()),
    }
}

/// Whether `src` shows something else with `now` than with `before`.
pub(crate) fn moved(before: Option<&Pictures>, now: Option<&Pictures>, src: &str) -> bool {
    let state = |pictures| match shown(pictures, src) {
        Shown::Coming => (0, None),
        Shown::Missing => (1, None),
        Shown::Image(image) => (2, Some(image.id())),
    };
    state(before) != state(now)
}

pub(crate) fn draw(drawn: &mut Drawn, src: &str, w: f32) {
    let widest = drawn.entry(src.to_owned()).or_insert(w);
    *widest = widest.max(w);
}

/// `bytes` for a picture that draws at most `width` points wide at `scale`, as tall as its own
/// shape makes it: it holds no more pixels than that takes.
pub fn load_across(
    cache: &ImageCache,
    bytes: impl Into<Arc<[u8]>>,
    width: f32,
    scale: f32,
) -> Image {
    let every_frame = ImageLimits::default().with_stream_animations_over(u64::MAX);
    sized_across(cache, bytes, width, scale, every_frame)
}

/// [`load_across`], with an animation held as its first frame alone.
pub fn load_across_still(
    cache: &ImageCache,
    bytes: impl Into<Arc<[u8]>>,
    width: f32,
    scale: f32,
) -> Image {
    let limits = ImageLimits::default().with_first_frame_only(true);
    sized_across(cache, bytes, width, scale, limits)
}

fn sized_across(
    cache: &ImageCache,
    bytes: impl Into<Arc<[u8]>>,
    width: f32,
    scale: f32,
    limits: ImageLimits,
) -> Image {
    let bytes = bytes.into();
    if is_drawing(&bytes) {
        return cache.load_with_limits(bytes, limits);
    }
    let any_height = [width, f32::MAX / scale];
    cache.load_resized_with_limits(bytes, any_height, scale, SurfaceFit::Fit, limits)
}

/// Whether `bytes` are an SVG, plain or gzipped: no photo format starts as either does.
fn is_drawing(bytes: &[u8]) -> bool {
    let markup = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    bytes.starts_with(&[0x1f, 0x8b]) || markup.trim_ascii_start().starts_with(b"<")
}
