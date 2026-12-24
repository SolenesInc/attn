use std::collections::HashMap;

use attn_protocol::{FileOpenMessage, QuickCaptureRecord};
use rune::{Image, ImageCache, Tx};

use super::{Panel, replied};
use crate::draft_keeping::Keeper;
use crate::files::{self, Files};
use crate::requests::Answer;
use crate::uploads::{File, Source};

/// The largest an image draws in the panel, in points at the largest text size: each picture
/// holds only the pixels that fill a square this size, however large the image.
const LARGEST: f32 = 132.0 * crate::settings::LARGEST_TEXT_SCALE;

#[derive(Default)]
pub(crate) struct Previews {
    cache: Option<ImageCache>,
    files: Files<Panel>,
    drafted: HashMap<String, Sent>,
}

pub(crate) enum Sent {
    Loading,
    Shown(Picture),
    Failed(String),
}

pub(crate) enum Picture {
    Decoding(Image),
    Ready(Image),
    Broken,
}

impl Sent {
    fn picture(&self) -> Option<&Picture> {
        match self {
            Sent::Shown(picture) => Some(picture),
            Sent::Loading | Sent::Failed(_) => None,
        }
    }

    fn see(&mut self) -> bool {
        match self {
            Sent::Shown(picture) => picture.see(),
            Sent::Loading | Sent::Failed(_) => false,
        }
    }
}

impl Picture {
    fn see(&mut self) -> bool {
        let Picture::Decoding(image) = self else {
            return false;
        };
        if !image.is_ready() {
            return false;
        }
        *self = match image.error() {
            None => Picture::Ready(image.clone()),
            Some(_) => Picture::Broken,
        };
        true
    }
}

impl Previews {
    pub(super) fn start(&mut self, wake: rune::Waker) {
        self.cache = Some(ImageCache::new(wake.clone()));
        self.files.start(wake);
    }

    pub(super) fn forget(&mut self) {
        self.files.forget();
        self.drafted.clear();
    }

    pub(crate) fn drafted(&self, file: &str) -> Option<&Picture> {
        self.drafted.get(file)?.picture()
    }

    /// Draws a draft's image from what this machine has of it.
    fn here(&self, file: &File) -> Option<Picture> {
        let cache = self.cache.as_ref()?;
        let scale = crate::PICTURE_SCALE;
        let image = match file.source() {
            Source::Path(path) if path.exists() => cache.file(path, LARGEST, scale),
            Source::Png(png) => cache.load_mime(png.clone(), "image/png", LARGEST, scale),
            Source::Path(_) | Source::Daemon => return None,
        };
        Some(Picture::Decoding(image))
    }
}

impl Panel {
    pub fn decoding(&self) -> bool {
        if self.previews.files.reading() {
            return true;
        }
        (self.previews.drafted.values())
            .chain(self.history.images.values())
            .any(|sent| matches!(sent, Sent::Shown(Picture::Decoding(_))))
    }
}

pub(super) fn follow(panel: &mut Panel, tx: &mut Tx) -> bool {
    let arrived = panel.previews.files.arrived();
    let read = !arrived.is_empty();
    for (then, contents) in arrived {
        then(panel, contents, tx);
    }
    draw_drafted(panel, tx);
    (panel.previews.drafted.values_mut())
        .chain(panel.history.images.values_mut())
        .fold(read, |seen, sent| sent.see() | seen)
}

fn draw_drafted(panel: &mut Panel, tx: &mut Tx) {
    let previews = &mut panel.previews;
    let wanted: Vec<&File> = (panel.draft.files.iter())
        .filter(|file| panel.shown && file.image())
        .collect();
    (previews.drafted).retain(|id, _| wanted.iter().any(|file| file.id == *id));
    let mut away = Vec::new();
    for file in wanted {
        if previews.drafted.contains_key(&file.id) {
            continue;
        }
        let sent = match previews.here(file) {
            Some(picture) => Sent::Shown(picture),
            None => {
                away.push((file.id.clone(), file.media_type.clone()));
                Sent::Loading
            }
        };
        previews.drafted.insert(file.id.clone(), sent);
    }
    for (id, media_type) in away {
        let at = id.clone();
        let show = move |panel: &mut Panel, sent| {
            if let Some(drafted) = panel.previews.drafted.get_mut(&at) {
                *drafted = sent;
            }
        };
        download(panel, id, media_type, show, tx);
    }
}

pub(super) fn fetch(panel: &mut Panel, tx: &mut Tx) {
    if panel.face != super::Face::Recent {
        return;
    }
    let wanted: Vec<((String, String), String)> = panel
        .history
        .ordered()
        .into_iter()
        .flat_map(images_of)
        .filter(|(key, _)| !panel.history.images.contains_key(key))
        .collect();
    for (key, media_type) in wanted {
        retry(panel, key, media_type, tx);
    }
}

pub(crate) fn retry(panel: &mut Panel, key: (String, String), media_type: String, tx: &mut Tx) {
    panel.history.images.insert(key.clone(), Sent::Loading);
    let generation = panel.history.generation;
    let id = key.1.clone();
    let show = move |panel: &mut Panel, sent| {
        if generation == panel.history.generation {
            panel.history.images.insert(key, sent);
        }
    };
    download(panel, id, media_type, show, tx);
}

fn images_of(record: &QuickCaptureRecord) -> impl Iterator<Item = ((String, String), String)> + '_ {
    record
        .attachments
        .iter()
        .filter(|a| a.media_type.starts_with("image/"))
        .map(|a| ((record.id.clone(), a.id.clone()), a.media_type.clone()))
}

/// Reads an image the home has, and hands `show` what came of it.
fn download(
    panel: &mut Panel,
    id: String,
    media_type: String,
    show: impl FnOnce(&mut Panel, Sent) + 'static,
    tx: &mut Tx,
) {
    let address = files::attachment(id);
    let arrived = move |panel: &mut Panel, contents: files::Contents, _: &mut Tx| {
        let sent = match (contents, &panel.previews.cache) {
            (Ok(bytes), Some(cache)) => Sent::Shown(Picture::Decoding(cache.load_mime(
                bytes,
                &media_type,
                LARGEST,
                crate::PICTURE_SCALE,
            ))),
            (Ok(_), None) => Sent::Failed("Images cannot be shown here.".to_owned()),
            (Err(why), _) => Sent::Failed(why),
        };
        show(panel, sent);
    };
    panel.ask(
        |request_id| FileOpenMessage {
            request_id,
            address,
            ..FileOpenMessage::new()
        },
        move |panel, answer, tx| {
            let file = replied(answer)
                .map_err(|failure| failure.say())
                .and_then(|reply| files::opened(Answer::Reply(reply), panel.daemon.daemon()));
            match file {
                Ok(file) => panel.previews.files.download(file, arrived),
                Err(why) => arrived(panel, Err(why), tx),
            }
        },
        tx,
    );
}
