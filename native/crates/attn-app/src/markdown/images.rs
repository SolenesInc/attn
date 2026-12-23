use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::{
    Ask, AskImageMessage, AskImageResultMessage, AttachmentGetMessage, AttachmentResultMessage,
    SeedFileTargetMessage, SeedFileTargetResultMessage, TileAssetReadMessage,
    TileAssetReadResultMessage,
};
use base64::Engine;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use rune::{Cx, El, Icon, Image, ImageCache, ImageLimits, SurfaceFit, Tx, el};
use rune_kit::mermaid::{self, Drawing};
use rune_kit::{ImageZoom, MarkdownStyle, Preview, image_zoom};

use super::Shows;
use super::links::{self, Target};
use attn_client::TileKey;

use crate::State;
use crate::requests::Answer;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Source {
    pub(super) reader: Reader,
    pub(super) path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) enum Reader {
    Tile { host: Option<String> },
    Ask(String),
    Seed(String),
    Notebook { root: Option<String> },
    Module { profile: String, module: String },
    Chat(String),
}

/// The widest a picture sent to a chat draws in its message, in points.
pub(crate) const CHAT_PICTURE_WIDTH: f32 = 280.0;

enum Load {
    Asked(Option<Image>),
    Decoding(Image, Option<Image>),
    Ready(Image),
    Kept(Image),
    Failed,
}

impl Load {
    fn shown(&self) -> Option<&Image> {
        match self {
            Load::Ready(image)
            | Load::Kept(image)
            | Load::Asked(Some(image))
            | Load::Decoding(_, Some(image)) => Some(image),
            _ => None,
        }
    }

    fn failed(shown: Option<Image>) -> Load {
        shown.map_or(Load::Failed, Load::Kept)
    }
}

#[derive(Default)]
pub struct Pictures {
    pub(super) cache: Option<ImageCache>,
    pub(super) gallery: Option<super::gallery::Gallery>,
    loads: HashMap<Source, Load>,
    pub(crate) revision: u64,
    followed: Option<u64>,
    documents: HashMap<TileKey, u64>,
    seed_files: HashMap<String, u64>,
    shown_in: HashMap<Source, HashSet<Shows>>,
    notebook_changes: HashMap<Option<String>, u64>,
    shown: Option<Shown>,
    logo: Option<Image>,
    zoom: ImageZoom,
    pub(crate) window: [f32; 2],
    modules: Modules,
}

impl Pictures {
    pub(crate) fn clear_overlays(&mut self) {
        self.shown = None;
        self.gallery = None;
    }
}

/// What module screens draw with `ui.image`: the pictures they draw now, each at its widest, and
/// those they drew before while the screen that last drew one still shows, the least recently
/// drawn first to go once the kept ones pass [`KEPT_BYTES`].
#[derive(Default)]
struct Modules {
    followed: Option<(u64, String, usize)>,
    shown: HashSet<TileKey>,
    drawn: HashMap<Source, f32>,
    drawn_at: HashMap<Source, (u64, TileKey)>,
    turn: u64,
    given: RefCell<HashMap<(String, String), attn_tile::Pictures>>,
}

enum Shown {
    Image {
        image: Image,
        alt: String,
        whole: Option<Box<(Source, Load)>>,
    },
    Diagram(WholeDiagram),
}

/// A diagram drawn at its natural size.
#[derive(Clone)]
pub(crate) struct WholeDiagram {
    source: String,
    style: Rc<MarkdownStyle>,
}

impl WholeDiagram {
    /// `source` at its natural size, when a document in `style` draws it at under `least` of it.
    pub(super) fn too_large(
        source: &str,
        style: &MarkdownStyle,
        least: f32,
    ) -> Option<(WholeDiagram, Drawing)> {
        let room = mermaid::diagram_style(style).max_width;
        let fitted = mermaid::drawing(source, style, room)?;
        let whole = WholeDiagram {
            source: source.to_owned(),
            style: Rc::new(style.clone().diagram_min_scale(1.0)),
        };
        let drawing = whole.drawing()?;
        (fitted.size[0] < drawing.size[0] * least).then_some((whole, drawing))
    }

    fn drawing(&self) -> Option<Drawing> {
        let room = mermaid::diagram_style(&self.style).max_width;
        mermaid::drawing(&self.source, &self.style, room)
    }
}

/// A picture of nothing, which holds the place of an image whose own picture is not there.
pub(super) fn stand_in() -> Image {
    thread_local! {
        static STAND_IN: Image = {
            let image = ImageCache::new(std::sync::Arc::new(|| {})).rgba(1, 1, vec![0; 4]);
            image.wait().expect("one clear pixel decodes");
            image
        };
    }
    STAND_IN.with(Image::clone)
}

static ZOOM_OUT: Icon = Icon {
    name: "zoom-out",
    view: 20.0,
    body: r#"<rect x="5" y="9.5" width="10" height="1" fill="currentColor"/>"#,
};
static ZOOM_IN: Icon = Icon {
    name: "zoom-in",
    view: 20.0,
    body: r#"<rect x="5" y="9.5" width="10" height="1" fill="currentColor"/><rect x="9.5" y="5" width="1" height="10" fill="currentColor"/>"#,
};

impl Pictures {
    pub(crate) fn start(&mut self, wake: rune::Waker) {
        let cache = ImageCache::new(wake);
        self.logo = Some(cache.load(crate::home::LOGO));
        self.cache = Some(cache);
    }

    pub(crate) fn logo(&self) -> Option<&Image> {
        self.logo.as_ref()
    }

    pub(crate) fn of_png(&self, png: std::sync::Arc<[u8]>, side: f32) -> Option<Image> {
        let cache = self.cache.as_ref()?;
        Some(cache.load_mime(png, "image/png", side, crate::PICTURE_SCALE))
    }

    pub(crate) fn of_svg(&self, svg: &str, side: f32) -> Option<Image> {
        let cache = self.cache.as_ref()?;
        Some(cache.svg(svg.as_bytes(), side, crate::PICTURE_SCALE))
    }

    pub fn decoding(&self) -> bool {
        self.loads
            .values()
            .chain(self.whole())
            .any(|l| matches!(l, Load::Decoding(..)))
    }

    fn whole(&self) -> Option<&Load> {
        match &self.shown {
            Some(Shown::Image {
                whole: Some(whole), ..
            }) => Some(&whole.1),
            _ => None,
        }
    }

    pub(crate) fn get(&self, host: Option<&str>, path: &str) -> Option<Option<Image>> {
        self.get_by(
            Reader::Tile {
                host: host.map(str::to_owned),
            },
            path,
        )
    }

    pub(crate) fn get_notebook(&self, root: Option<&str>, path: &str) -> Option<Option<Image>> {
        self.get_by(
            Reader::Notebook {
                root: root.map(str::to_owned),
            },
            path,
        )
    }

    fn get_by(&self, reader: Reader, path: &str) -> Option<Option<Image>> {
        let load = self.loads.get(&Source {
            reader,
            path: path.to_owned(),
        })?;
        match load {
            Load::Failed => Some(None),
            _ => Some(Some(load.shown()?.clone())),
        }
    }

    pub(crate) fn of(&self, host: Option<&str>) -> Rc<HashMap<String, Option<Image>>> {
        Rc::new(self.read_by(&Reader::Tile {
            host: host.map(str::to_owned),
        }))
    }

    pub(crate) fn of_ask(&self, ask: &str) -> Rc<HashMap<String, Option<Image>>> {
        Rc::new(self.read_by(&Reader::Ask(ask.to_owned())))
    }

    pub(crate) fn of_seed(&self, seed: &str) -> Rc<HashMap<String, Option<Image>>> {
        Rc::new(self.read_by(&Reader::Seed(seed.to_owned())))
    }

    pub(crate) fn of_chat(&self, session: &str, id: &str) -> Option<Option<Image>> {
        self.get_by(Reader::Chat(session.to_owned()), id)
    }

    pub(crate) fn of_notebook(&self, root: Option<&str>) -> HashMap<String, Option<Image>> {
        self.read_by(&Reader::Notebook {
            root: root.map(str::to_owned),
        })
    }

    fn read_by(&self, reader: &Reader) -> HashMap<String, Option<Image>> {
        self.loads
            .iter()
            .filter(|(source, _)| source.reader == *reader)
            .filter_map(|(source, load)| match load {
                Load::Failed => Some((source.path.clone(), None)),
                _ => Some((source.path.clone(), Some(load.shown()?.clone()))),
            })
            .collect()
    }
}

pub(crate) fn ask_document(ask: &Ask) -> String {
    format!("{}/{}.md", ask.base_dir, ask.id)
}

pub(super) fn pictures_of_ask(ask: &Ask) -> Vec<(String, String)> {
    let document = ask_document(ask);
    let mut seen = HashSet::new();
    ask.parts
        .iter()
        .flat_map(|part| {
            part.markdown
                .iter()
                .chain(part.question.iter().filter_map(|q| q.context.as_ref()))
        })
        .flat_map(|source| pictures_in(&document, None, source))
        .filter(|(path, _)| seen.insert(path.clone()))
        .collect()
}

fn images_of_seed(body: &str) -> Vec<String> {
    Parser::new_ext(body, super::anchors::OPTIONS)
        .filter_map(|event| match event {
            Event::Start(Tag::Image { dest_url, .. }) => links::seed_file(&dest_url),
            _ => None,
        })
        .filter(|file| links::is_image(file))
        .collect()
}

fn images_in(document: &str, notebook_root: Option<&str>, source: &str) -> Vec<String> {
    pictures_in(document, notebook_root, source)
        .into_iter()
        .map(|(path, _)| path)
        .collect()
}

fn pictures_in(document: &str, notebook_root: Option<&str>, source: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut open: Option<(String, String)> = None;
    for event in Parser::new_ext(source, super::anchors::OPTIONS) {
        match event {
            Event::Start(Tag::Image { dest_url, .. }) => {
                open = match links::resolve_with_root(document, notebook_root, &dest_url) {
                    Some(Target::Local(path)) if links::is_image(&path) => {
                        Some((path, String::new()))
                    }
                    _ => None,
                };
            }
            Event::Text(text) | Event::Code(text) => {
                if let Some((_, alt)) = &mut open {
                    alt.push_str(&text);
                }
            }
            Event::End(TagEnd::Image) => found.extend(open.take()),
            _ => {}
        }
    }
    found
}

pub(crate) fn follow(
    state: &mut State,
    now: f64,
    vis: &crate::visibility::SurfaceVisibility,
    tx: &mut Tx,
) -> bool {
    let contents = state.facts.tile_contents.clone();
    let shown_ask = crate::asks::is_open(state)
        .then(|| state.window.asks.selected.clone())
        .flatten();
    let notebook = crate::notebook::images(state);
    let tile_notebook_key = crate::notebook::tile_images_key(state);
    let tile_surface_key = crate::surface::tile_images_key(state);
    let nb_root = crate::notebook::notebook_root(state);
    let seeds = crate::garden::read_bodies(state);
    let panel = crate::asks::panel::shown_markdown(state);
    let followed = hash(&(
        &panel,
        &seeds,
        contents.revision,
        state.readings.reviews.widenings(),
        std::sync::Arc::as_ptr(&state.facts.asks) as usize,
        &shown_ask,
        &notebook,
        tile_notebook_key,
        tile_surface_key,
        &nb_root,
        state.scripts.pictures_drawn(),
        crate::chat::shown(state),
    ));
    if state.pictures.followed != Some(followed) {
        state.pictures.followed = Some(followed);
        let mut wanted: HashMap<Source, HashSet<Shows>> = HashMap::new();
        let mut want = |source: Source, shows: Shows| {
            wanted.entry(source).or_default().insert(shows);
        };
        let mut changed = HashSet::new();
        let mut documents = HashMap::new();
        for (key, c) in &contents.tiles {
            let c = &c.message;
            if c.error.as_deref().is_some_and(|e| !e.is_empty()) {
                continue;
            }
            if state
                .notebook
                .tiles
                .get(&key.tile)
                .is_some_and(|s| s.on_notebook())
            {
                continue;
            }
            let host = c.host.clone().filter(|h| !h.is_empty());
            let stops = c.review.as_ref().map_or_else(Vec::new, |bundle| {
                crate::review::documents(&state.readings.reviews, &key.tile, bundle)
            });
            let tile_nb_root = if host.is_none() {
                crate::notebook::notebook_root_for_path(&state.facts.settings, &c.path)
            } else {
                None
            };
            let read = hash(&(&c.path, &host, &tile_nb_root, &c.content, &stops));
            let self_write = c
                .hash
                .as_deref()
                .filter(|h| !h.is_empty())
                .is_some_and(|h| crate::notebook::tile_saved_hash(state, &key.tile) == Some(h));
            let fresh = state.pictures.documents.get(key) != Some(&read) && !self_write;
            documents.insert(key.clone(), read);
            let shown = std::iter::once((c.path.as_str(), c.content.as_str())).chain(
                stops
                    .iter()
                    .map(|(path, text)| (path.as_str(), text.as_str())),
            );
            for path in shown
                .flat_map(|(document, source)| images_in(document, tile_nb_root.as_deref(), source))
            {
                let source = Source {
                    reader: Reader::Tile { host: host.clone() },
                    path,
                };
                if fresh {
                    changed.insert(source.clone());
                }
                want(source, Shows::Tile(key.tile.clone()));
            }
        }
        state.pictures.documents = documents;
        if let Some((host, document, source)) = &panel {
            let panel_nb_root = if host.is_none() {
                crate::notebook::notebook_root_for_path(&state.facts.settings, document)
            } else {
                None
            };
            for path in images_in(document, panel_nb_root.as_deref(), source) {
                let source = Source {
                    reader: Reader::Tile { host: host.clone() },
                    path,
                };
                want(source, Shows::Panel);
            }
        }
        if let Some(ask) = shown_ask.and_then(|id| state.facts.asks.iter().find(|a| a.id == id)) {
            for (path, _) in pictures_of_ask(ask) {
                let source = Source {
                    reader: Reader::Ask(ask.id.clone()),
                    path,
                };
                want(source, Shows::Ask(ask.id.clone()));
            }
        }
        let mut seed_files = HashMap::new();
        for read in &seeds {
            let files = hash(&read.files);
            let fresh = state.pictures.seed_files.get(&read.seed) != Some(&files);
            seed_files.insert(read.seed.clone(), files);
            for path in images_of_seed(&read.body) {
                let source = Source {
                    reader: Reader::Seed(read.seed.clone()),
                    path,
                };
                if fresh {
                    changed.insert(source.clone());
                }
                want(source, Shows::Seed(read.seed.clone()));
            }
        }
        state.pictures.seed_files = seed_files;
        let mut seen = HashMap::new();
        for (root, path, changes) in notebook {
            let source = Source {
                reader: Reader::Notebook { root: root.clone() },
                path,
            };
            if state
                .pictures
                .notebook_changes
                .get(&root)
                .is_some_and(|c| *c != changes)
            {
                changed.insert(source.clone());
            }
            seen.insert(root, changes);
            wanted.entry(source).or_default();
        }
        for (tile, host, path) in crate::notebook::tile_images(state)
            .into_iter()
            .chain(crate::surface::tile_images(state))
        {
            wanted
                .entry(Source {
                    reader: Reader::Tile { host },
                    path,
                })
                .or_default()
                .insert(Shows::Tile(tile));
        }
        state.pictures.notebook_changes = seen;
        let chats = crate::chat::shown(state);
        let uploading = crate::chat::uploading(state);
        (state.pictures.loads).retain(|source, _| match &source.reader {
            Reader::Module { .. } => true,
            Reader::Chat(session) => chats.contains(session) || uploading.contains(&source.path),
            _ => wanted.contains_key(source),
        });
        let fetch: Vec<Source> = (wanted.keys())
            .filter(|s| !state.pictures.loads.contains_key(*s) || changed.contains(*s))
            .cloned()
            .collect();
        state.pictures.shown_in = wanted;
        for source in fetch {
            read(state, source, tx);
        }
    }
    let widths = crate::notebook::image_widths(state);
    let zoom = crate::settings::text_scale(&state.facts.settings);
    let blurred: Vec<Source> = state
        .pictures
        .loads
        .iter()
        .filter(|(source, load)| match load {
            Load::Ready(image) => holds_less(image, widest(state, source, &widths, zoom)),
            _ => false,
        })
        .map(|(source, _)| source.clone())
        .collect();
    for source in blurred {
        read(state, source, tx);
    }
    let pictures = &mut state.pictures;
    let whole = match &mut pictures.shown {
        Some(Shown::Image {
            whole: Some(whole), ..
        }) => Some(&mut whole.1),
        _ => None,
    };
    let mut changed = false;
    let loads = (pictures.loads.iter_mut()).map(|(source, load)| (Some(source), load));
    for (source, load) in loads.chain(whole.map(|load| (None, load))) {
        if let Load::Decoding(image, previous) = load
            && image.is_ready()
        {
            *load = match image.error() {
                None => Load::Ready(image.clone()),
                Some(_) => Load::failed(previous.take()),
            };
            changed = true;
            if let Some(source) = source {
                pictures.modules.moved(source);
            }
        }
    }
    if changed {
        state.pictures.revision += 1;
    }
    changed | state.pictures.zoom.poll(now, tx) | super::gallery::poll(state, now, vis, tx)
}

fn widest(state: &State, source: &Source, notes: &HashMap<Option<String>, f32>, zoom: f32) -> f32 {
    let column = match &source.reader {
        Reader::Notebook { root } => notes.get(root).copied(),
        Reader::Module { .. } => Some(
            state
                .pictures
                .modules
                .drawn
                .get(source)
                .copied()
                .unwrap_or(0.0),
        ),
        Reader::Chat(_) => Some(CHAT_PICTURE_WIDTH),
        Reader::Tile { .. } | Reader::Seed(_) | Reader::Ask(_) => (state.pictures.shown_in)
            .get(source)
            .into_iter()
            .flatten()
            .filter_map(|shows| state.readings.widest(shows))
            .reduce(f32::max),
    };
    column.unwrap_or(super::PROSE_MEASURE) * zoom
}

/// `bytes` for a picture that draws at most `width` points wide at `scale`, as tall as its own
/// shape makes it: it holds no more pixels than that takes.
fn load_across(cache: &ImageCache, bytes: impl Into<Arc<[u8]>>, width: f32, scale: f32) -> Image {
    sized_across(cache, bytes, width, scale, ImageLimits::default())
}

/// [`load_across`], with an animation held as its first frame alone.
pub(super) fn load_across_still(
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

/// The points `image` takes at its own size: a photo's own pixels, however few of them it holds,
/// and the pixels a drawing was drawn in.
pub(crate) fn natural_size(image: &Image) -> Option<[f32; 2]> {
    let held = image.size()?.map(|v| v as f32);
    let own = image.intrinsic_size()?;
    Some([held[0].max(own[0]), held[1].max(own[1])])
}

/// The most pixels Rune holds along either side of a picture.
const MOST_PIXELS: f32 = 8192.0;

/// Whether `image` holds fewer pixels across than reading it again to draw `width` points wide
/// would give it.
fn holds_less(image: &Image, width: f32) -> bool {
    let need = (width * crate::PICTURE_SCALE).ceil();
    match (image.size(), image.intrinsic_size()) {
        (Some([held, _]), Some([own, own_h])) => {
            let most = own * (MOST_PIXELS / own.max(own_h)).min(1.0);
            held as f32 + 1.0 < need.min(most).floor()
        }
        _ => false,
    }
}

fn read(state: &mut State, source: Source, tx: &mut Tx) {
    let before = state.pictures.loads.remove(&source);
    let previous = before.as_ref().and_then(Load::shown).cloned();
    state
        .pictures
        .loads
        .insert(source.clone(), Load::Asked(previous));
    fetch(state, source, arrived, tx);
}

pub(super) fn fetch(
    state: &mut State,
    source: Source,
    then: fn(&mut State, Source, Option<Vec<u8>>),
    tx: &mut Tx,
) {
    let path = source.path.clone();
    match source.reader.clone() {
        Reader::Tile { host } => state.ask(
            |id| TileAssetReadMessage {
                host,
                path,
                request_id: Some(id),
                ..TileAssetReadMessage::new()
            },
            move |state, answer: Answer, _| {
                let bytes = answer
                    .outcome()
                    .ok()
                    .and_then(|reply| reply.parse::<TileAssetReadResultMessage>())
                    .and_then(|result| result.data_uri)
                    .and_then(|uri| decoded(&uri));
                then(state, source, bytes);
            },
            tx,
        ),
        Reader::Notebook { root } => state.ask(
            |id| attn_protocol::FsReadAssetMessage {
                path,
                root,
                request_id: Some(id),
                ..attn_protocol::FsReadAssetMessage::new()
            },
            move |state, answer: Answer, _| {
                let bytes = answer
                    .outcome()
                    .ok()
                    .and_then(|reply| reply.parse::<attn_protocol::FsReadAssetResultMessage>())
                    .and_then(|result| result.result)
                    .and_then(|r| {
                        base64::engine::general_purpose::STANDARD
                            .decode(r.data_base64)
                            .ok()
                    });
                then(state, source, bytes);
            },
            tx,
        ),
        Reader::Seed(seed_id) => state.ask(
            |id| SeedFileTargetMessage {
                seed_id,
                relative_target: path,
                purpose: "image".into(),
                request_id: id,
                ..SeedFileTargetMessage::new()
            },
            move |state, answer: Answer, _| {
                let bytes = answer
                    .outcome()
                    .ok()
                    .and_then(|reply| reply.parse::<SeedFileTargetResultMessage>())
                    .filter(|result| result.success)
                    .and_then(|result| result.result?.data_base64)
                    .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok());
                then(state, source, bytes);
            },
            tx,
        ),
        Reader::Module { profile, module } => state.ask(
            |id| attn_protocol::ModulePictureReadMessage {
                profile_id: profile,
                module,
                path,
                request_id: Some(id),
                ..attn_protocol::ModulePictureReadMessage::new()
            },
            move |state, answer: Answer, _| {
                let bytes = answer
                    .outcome()
                    .ok()
                    .and_then(|reply| reply.parse::<attn_protocol::ModulePictureReadResultEvent>())
                    .and_then(|result| result.data_uri)
                    .and_then(|uri| decoded(&uri));
                then(state, source, bytes);
            },
            tx,
        ),
        Reader::Chat(_) => download(state, source, 0, Vec::new(), then, tx),
        Reader::Ask(ask_id) => state.ask(
            |id| AskImageMessage {
                ask_id,
                path,
                request_id: id,
                ..AskImageMessage::new()
            },
            move |state, answer: Answer, _| {
                let bytes = answer
                    .outcome()
                    .ok()
                    .and_then(|reply| reply.parse::<AskImageResultMessage>())
                    .filter(|result| result.success)
                    .and_then(|result| result.data_base64)
                    .and_then(|data| base64::engine::general_purpose::STANDARD.decode(data).ok());
                then(state, source, bytes);
            },
            tx,
        ),
    }
}

fn download(
    state: &mut State,
    source: Source,
    offset: i64,
    mut bytes: Vec<u8>,
    then: fn(&mut State, Source, Option<Vec<u8>>),
    tx: &mut Tx,
) {
    let attachment_id = source.path.clone();
    state.ask(
        |id| AttachmentGetMessage {
            attachment_id,
            offset,
            request_id: Some(id),
            ..AttachmentGetMessage::new()
        },
        move |state, answer: Answer, tx| {
            let chunk = answer
                .outcome()
                .ok()
                .and_then(|reply| reply.parse::<AttachmentResultMessage>())
                .and_then(|result| result.result?.download)
                .and_then(|chunk| {
                    let data = base64::engine::general_purpose::STANDARD
                        .decode(&chunk.data_base64)
                        .ok()?;
                    Some((data, chunk.next_offset, chunk.eof))
                });
            let Some((data, next, eof)) = chunk else {
                return then(state, source, None);
            };
            bytes.extend(data);
            match eof {
                true => then(state, source, Some(bytes)),
                false => download(state, source, next, bytes, then, tx),
            }
        },
        tx,
    );
}

fn of_chat(session: &str, id: &str) -> Source {
    Source {
        reader: Reader::Chat(session.to_owned()),
        path: id.to_owned(),
    }
}

/// Holds `png`, a picture pasted into the chat that the app sends to the home as attachment `id`,
/// so the chat draws it from these bytes without asking the home.
pub(crate) fn hold_chat(state: &mut State, session: &str, id: &str, png: std::sync::Arc<[u8]>) {
    let zoom = crate::settings::text_scale(&state.facts.settings);
    let Some(cache) = &state.pictures.cache else {
        return;
    };
    let image = load_across_still(cache, png, CHAT_PICTURE_WIDTH * zoom, crate::PICTURE_SCALE);
    (state.pictures.loads).insert(of_chat(session, id), Load::Decoding(image, None));
}

pub(crate) fn forget_chat(state: &mut State, session: &str, id: &str) {
    state.pictures.loads.remove(&of_chat(session, id));
}

/// Asks the home for a picture a chat draws, once for as long as the chat shows.
pub(crate) fn want_chat(state: &mut State, session: &str, id: &str, tx: &mut Tx) {
    let source = of_chat(session, id);
    match state.pictures.loads.contains_key(&source) {
        true => tx.live_only(),
        false => read(state, source, tx),
    }
}

pub(crate) fn read_chat(state: &mut State, session: &str, id: &str, tx: &mut Tx) {
    read(state, of_chat(session, id), tx);
}

fn arrived(state: &mut State, source: Source, bytes: Option<Vec<u8>>) {
    let Some(Load::Asked(previous)) = state.pictures.loads.get(&source) else {
        return;
    };
    let previous = previous.clone();
    let zoom = crate::settings::text_scale(&state.facts.settings);
    let width = widest(state, &source, &crate::notebook::image_widths(state), zoom);
    let load = match (bytes, &state.pictures.cache) {
        (Some(bytes), Some(cache)) => Load::Decoding(
            match source.reader {
                Reader::Ask(_) | Reader::Module { .. } | Reader::Chat(_) => {
                    load_across_still(cache, bytes, width, crate::PICTURE_SCALE)
                }
                _ => load_across(cache, bytes, width, crate::PICTURE_SCALE),
            },
            previous,
        ),
        _ => Load::failed(previous),
    };
    if matches!(load, Load::Failed) {
        state.pictures.revision += 1;
    }
    state.pictures.modules.moved(&source);
    state.pictures.loads.insert(source, load);
}

/// Decoded bytes the pictures module screens drew before and no longer draw may hold, together.
/// Glance's inline photos decode to 1.9 MB (800×450) and 2.6 MB (600×800) with their mipmaps
/// (pictures slice, 2026-12-20), and a chat keeps at most 15, about 38 MB: one chat's photos stay
/// whole while another chat shows.
const KEPT_BYTES: usize = 64 << 20;

impl Modules {
    fn moved(&self, source: &Source) {
        if let Reader::Module { profile, module } = &source.reader {
            self.given
                .borrow_mut()
                .remove(&(profile.clone(), module.clone()));
        }
    }
}

impl Pictures {
    /// Holds `png`, a picture pasted into a screen of `module` that the app sends to the home
    /// as `path`, so the screens draw it from these bytes without asking the home.
    pub(crate) fn hold_module(
        &mut self,
        profile: &str,
        module: &str,
        path: &str,
        png: std::sync::Arc<[u8]>,
        side: f32,
    ) {
        let Some(image) = self.of_png(png, side) else {
            return;
        };
        let source = Source {
            reader: Reader::Module {
                profile: profile.to_owned(),
                module: module.to_owned(),
            },
            path: path.to_owned(),
        };
        self.modules.moved(&source);
        self.loads.insert(source, Load::Decoding(image, None));
    }

    /// The pictures the screens of `module` in `profile` draw, for `ui.image`: the same map
    /// until one of them changes.
    pub(crate) fn of_module(&self, profile: &str, module: &str) -> attn_tile::Pictures {
        let at = (profile.to_owned(), module.to_owned());
        let reader = Reader::Module {
            profile: at.0.clone(),
            module: at.1.clone(),
        };
        (self.modules.given.borrow_mut().entry(at))
            .or_insert_with(|| Rc::new(self.read_by(&reader)))
            .clone()
    }
}

/// Asks the home for the pictures the module screens in `shown` draw, and keeps those they drew
/// before up to [`KEPT_BYTES`]. Costs nothing while no screen comes to draw other pictures.
pub(crate) fn follow_modules(state: &mut State, shown: &HashSet<TileKey>, tx: &mut Tx) {
    let profile = state.facts.profiles.selected.clone();
    let followed = (
        state.scripts.pictures_drawn(),
        profile.clone(),
        std::sync::Arc::as_ptr(&state.facts.modules) as usize,
    );
    let modules = &state.pictures.modules;
    if modules.followed.as_ref() == Some(&followed) && modules.shown == *shown {
        return;
    }
    let mut drawn: HashMap<Source, f32> = HashMap::new();
    let mut drawn_by: HashMap<Source, TileKey> = HashMap::new();
    for key in shown {
        let Some((screen, _)) = crate::module::running_at(state, key) else {
            continue;
        };
        for (path, w) in state.scripts.pictures(key) {
            let source = Source {
                reader: Reader::Module {
                    profile: profile.clone(),
                    module: screen.module.clone(),
                },
                path,
            };
            drawn_by.insert(source.clone(), key.clone());
            let widest = drawn.entry(source).or_insert(w);
            *widest = widest.max(w);
        }
    }
    let installed = state.facts.modules.clone();
    let pictures = &mut state.pictures;
    let modules = &mut pictures.modules;
    modules.followed = Some(followed);
    modules.shown.clone_from(shown);
    modules.turn += 1;
    for (source, key) in drawn_by {
        modules.drawn_at.insert(source, (modules.turn, key));
    }
    modules.drawn = drawn;
    let ours = |source: &Source| match &source.reader {
        Reader::Module { profile: p, module } => *p == profile && installed.contains_key(module),
        _ => true,
    };
    pictures.loads.retain(|source, _| ours(source));
    modules.drawn_at.retain(|source, _| ours(source));
    modules
        .given
        .borrow_mut()
        .retain(|(p, module), _| *p == profile && installed.contains_key(module));
    let undrawn: Vec<Source> = (pictures.loads.keys())
        .filter(|source| matches!(source.reader, Reader::Module { .. }))
        .filter(|source| !modules.drawn.contains_key(*source))
        .cloned()
        .collect();
    let mut kept: Vec<(u64, Source, usize)> = Vec::new();
    for source in undrawn {
        match modules.drawn_at.get(&source) {
            Some((at, key)) if shown.contains(key) => {
                let bytes = pictures.loads[&source]
                    .shown()
                    .map_or(0, Image::decoded_bytes);
                kept.push((*at, source, bytes));
            }
            _ => {
                pictures.loads.remove(&source);
                modules.drawn_at.remove(&source);
                modules.moved(&source);
            }
        }
    }
    kept.sort_by_key(|(at, _, _)| *at);
    let mut held: usize = kept.iter().map(|(_, _, bytes)| bytes).sum();
    for (_, source, bytes) in kept {
        if held <= KEPT_BYTES {
            break;
        }
        held -= bytes;
        pictures.loads.remove(&source);
        modules.drawn_at.remove(&source);
        modules.moved(&source);
    }
    let fetch: Vec<Source> = (modules.drawn.keys())
        .filter(|source| !pictures.loads.contains_key(*source))
        .cloned()
        .collect();
    for source in fetch {
        read(state, source, tx);
    }
}

/// The pictures module screens hold, for the automation's `pictures` slice: each with whether a
/// screen draws it now and the bytes it holds decoded, and how many the screens themselves hold.
pub(crate) fn automation_state(state: &State) -> serde_json::Value {
    let modules = &state.pictures.modules;
    let mut held: Vec<serde_json::Value> = (state.pictures.loads.iter())
        .filter_map(|(source, load)| match &source.reader {
            Reader::Module { module, .. } => Some(serde_json::json!({
                "module": module,
                "path": source.path,
                "drawn": modules.drawn.contains_key(source),
                "state": match load {
                    Load::Asked(_) => "asked",
                    Load::Decoding(..) => "decoding",
                    Load::Ready(_) | Load::Kept(_) => "ready",
                    Load::Failed => "failed",
                },
                "bytes": load.shown().map_or(0, Image::decoded_bytes),
            })),
            _ => None,
        })
        .collect();
    held.sort_by(|a, b| {
        (a["module"].as_str(), a["path"].as_str()).cmp(&(b["module"].as_str(), b["path"].as_str()))
    });
    let bytes: u64 = held.iter().filter_map(|p| p["bytes"].as_u64()).sum();
    serde_json::json!({
        "module": held,
        "bytes": bytes,
        "kept_budget": KEPT_BYTES,
        "in_screens": state.scripts.pictures_held(),
    })
}

fn hash(value: &impl std::hash::Hash) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(value)
}

fn decoded(data_uri: &str) -> Option<Vec<u8>> {
    let (_, data) = data_uri.split_once(";base64,")?;
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

pub(crate) fn show(state: &mut State, image: Image, alt: &str, tx: &mut Tx) {
    let source = state
        .pictures
        .loads
        .iter()
        .find(|(_, load)| load.shown().is_some_and(|i| i.id() == image.id()))
        .map(|(source, _)| source.clone());
    if let Some(Source {
        reader: Reader::Ask(ask),
        path,
    }) = &source
        && super::gallery::open(state, ask, path, tx)
    {
        return;
    }
    state.pictures.zoom.reset();
    let smaller = holds_less(&image, f32::INFINITY);
    let source = source.filter(|_| smaller);
    state.pictures.shown = Some(Shown::Image {
        image,
        alt: alt.to_owned(),
        whole: source.clone().map(|s| Box::new((s, Load::Asked(None)))),
    });
    if let Some(source) = source {
        fetch(state, source, opened, tx);
    }
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state.window.open_overlay_focus(
        crate::focus::Overlay::ImagePreview,
        image_zoom::KEY,
        false,
        ret,
        tx,
    );
}

fn opened(state: &mut State, source: Source, bytes: Option<Vec<u8>>) {
    let pictures = &mut state.pictures;
    let Some(Shown::Image {
        whole: Some(whole), ..
    }) = &mut pictures.shown
    else {
        return;
    };
    let (shown, load) = &mut **whole;
    if *shown != source || !matches!(load, Load::Asked(_)) {
        return;
    }
    *load = match (bytes, &pictures.cache) {
        (Some(bytes), Some(cache)) => Load::Decoding(cache.load(bytes), None),
        _ => Load::Failed,
    };
}

/// The room above and below the previewed picture, for its zoom bar.
const ZOOM_BAR_BAND: f32 = 44.0;

/// Opens `zoom` on a drawing `natural` points large, its left and top edges at the window's, as
/// a page shows a wide figure scrolled to its beginning. A drawing that fits opens fitted.
fn open_at_natural_size(zoom: &mut ImageZoom, natural: [f32; 2], window: [f32; 2]) {
    let mut before_it_shows = Tx::default();
    zoom.reset();
    zoom.measure(window, natural, ZOOM_BAR_BAND);
    zoom.set_reduced_motion(true);
    zoom.actual_size(&mut before_it_shows);
    zoom.pan_by(natural, &mut before_it_shows);
}

pub(crate) fn show_diagram(state: &mut State, diagram: WholeDiagram, size: [f32; 2], tx: &mut Tx) {
    open_at_natural_size(&mut state.pictures.zoom, size, state.pictures.window);
    state.pictures.shown = Some(Shown::Diagram(diagram));
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state.window.open_overlay_focus(
        crate::focus::Overlay::ImagePreview,
        image_zoom::KEY,
        false,
        ret,
        tx,
    );
}

pub(crate) fn over(
    root: El,
    layers: Vec<El>,
    state: &State,
    cx: &Cx<State>,
    t: &attn_ui::Tokens,
) -> El {
    let reduced_motion = cx.is_reduced_motion();
    let root = root.on_layout_tx(|state: &mut State, [_, _, w, h], tx: &mut Tx| {
        if state.pictures.window == [w, h] {
            tx.live_only();
            return;
        }
        state.pictures.window = [w, h];
    });
    let preview = super::gallery::view(state, cx.chrome_insets().leading, t)
        .or_else(|| preview(state, reduced_motion, t));
    if crate::asks::is_open(state) {
        root.children(layers).children(preview)
    } else {
        root.children(preview).children(layers)
    }
}

fn close_preview(state: &mut State, tx: &mut Tx) {
    state.pictures.shown = None;
    state
        .window
        .pop_overlay(crate::focus::Overlay::ImagePreview, tx);
}

fn preview(state: &State, reduced_motion: bool, t: &attn_ui::Tokens) -> Option<El> {
    fn lens(s: &mut State) -> &mut ImageZoom {
        &mut s.pictures.zoom
    }
    let preview = match state.pictures.shown.as_ref()? {
        Shown::Image { image, alt, whole } => {
            let image = match whole.as_deref() {
                Some((_, Load::Ready(whole))) => whole,
                _ => image,
            };
            let natural = natural_size(image)?;
            let label = if alt.is_empty() {
                "Image preview"
            } else {
                alt.as_str()
            };
            let picture = el()
                .key("image-preview.picture")
                .role("image")
                .label(label)
                .pixels(image.pixels());
            Preview::new(lens, natural, picture)
        }
        Shown::Diagram(diagram) => {
            let drawing = diagram.drawing()?;
            let [w, h] = drawing.size;
            let drawn = attn_ui::blocks::Surface::ground(
                el().key("diagram-preview.drawing")
                    .size(w, h)
                    .child(drawing.el),
                drawing.surface,
                drawing.surface_border,
            );
            let zoom = &state.pictures.zoom;
            let (_, fitted) = zoom.measure(state.pictures.window, drawing.size, ZOOM_BAR_BAND);
            let level = fitted[0] / w.max(f32::EPSILON) * zoom.scale();
            let scaled = el().child(
                drawn
                    .absolute(w * (level - 1.0) * 0.5, h * (level - 1.0) * 0.5)
                    .size(w, h)
                    .scale(level)
                    .instant_changes(),
            );
            let kit = attn_ui::kit(t);
            let actual_size = rune_kit::Button::new("100%")
                .variant(rune_kit::ButtonVariant::GhostMuted)
                .size(rune_kit::ButtonSize::Small)
                .help("Actual size")
                .on_press(|s: &mut State, tx: &mut Tx| lens(s).actual_size(tx))
                .build(kit)
                .key("image-preview-zoom-actual");
            Preview::new(lens, drawing.size, scaled)
                .trailing(actual_size)
                .on_key(
                    |s: &mut State, ev: &rune::KeyEvent, tx: &mut Tx| match &ev.key {
                        rune::Key::Escape => {
                            close_preview(s, tx);
                            true
                        }
                        rune::Key::Text(typed) if typed == "1" => {
                            lens(s).actual_size(tx);
                            true
                        }
                        _ => false,
                    },
                )
                .format_level(|_| "Fit".to_owned())
        }
    };
    let preview = preview
        .icons(&ZOOM_OUT, &ZOOM_IN)
        .on_close(close_preview)
        .build(
            &state.pictures.zoom,
            attn_ui::kit(t),
            state.pictures.window,
            reduced_motion,
        );
    Some(
        el().key("image-preview.scrim")
            .absolute(0.0, 0.0)
            .w_full()
            .h_full()
            .fill(t.bg_overlay)
            .child(preview),
    )
}
