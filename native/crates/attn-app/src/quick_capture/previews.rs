use std::collections::HashMap;
use std::path::PathBuf;

use attn_protocol::{FileOpenMessage, QuickCaptureRecord};
use rune::{Image, ImageCache, Tx};

use super::{Message, Panel, replied};
use crate::files::{self, Files};
use crate::requests::Answer;

/// The largest an image draws in the panel, in points at the largest text size: each picture
/// holds only the pixels that fill a square this size, however large the image.
const LARGEST: f32 = 132.0 * crate::settings::LARGEST_TEXT_SCALE;

#[derive(Default)]
pub(crate) struct Previews {
    cache: Option<ImageCache>,
    files: Files<Panel>,
    drafted: HashMap<PathBuf, Picture>,
}

pub(crate) enum Sent {
    Loading,
    Downloaded(Picture),
    Failed(String),
}

pub(crate) enum Picture {
    Decoding(Image),
    Ready(Image),
    Broken,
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
    }

    pub(crate) fn drafted(&self, path: &std::path::Path) -> Option<&Picture> {
        self.drafted.get(path)
    }
}

impl Panel {
    pub fn decoding(&self) -> bool {
        if self.previews.files.reading() {
            return true;
        }
        let sent = self.history.images.values().filter_map(|s| match s {
            Sent::Downloaded(picture) => Some(picture),
            _ => None,
        });
        self.previews
            .drafted
            .values()
            .chain(sent)
            .any(|picture| matches!(picture, Picture::Decoding(_)))
    }
}

pub(super) fn follow(panel: &mut Panel, tx: &mut Tx) -> bool {
    let arrived = panel.previews.files.arrived();
    let read = !arrived.is_empty();
    for (then, contents) in arrived {
        then(panel, contents, tx);
    }
    let wanted: Vec<PathBuf> = panel
        .draft
        .files
        .iter()
        .filter(|_| panel.shown)
        .filter_map(|f| f.image().map(PathBuf::from))
        .collect();
    let previews = &mut panel.previews;
    previews.drafted.retain(|path, _| wanted.contains(path));
    if let Some(cache) = &previews.cache {
        for path in wanted {
            previews.drafted.entry(path).or_insert_with_key(|path| {
                Picture::Decoding(cache.file(path, LARGEST, crate::PICTURE_SCALE))
            });
        }
    }
    let sent = panel.history.images.values_mut().filter_map(|s| match s {
        Sent::Downloaded(picture) => Some(picture),
        _ => None,
    });
    previews
        .drafted
        .values_mut()
        .chain(sent)
        .fold(read, |seen, picture| picture.see() | seen)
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
        panel.history.images.insert(key.clone(), Sent::Loading);
        download(panel, key, media_type, tx);
    }
}

pub(crate) fn retry(panel: &mut Panel, key: (String, String), media_type: String, tx: &mut Tx) {
    panel.history.images.insert(key.clone(), Sent::Loading);
    download(panel, key, media_type, tx);
}

fn images_of(record: &QuickCaptureRecord) -> impl Iterator<Item = ((String, String), String)> + '_ {
    record
        .attachments
        .iter()
        .filter(|a| a.media_type.starts_with("image/"))
        .map(|a| ((record.id.clone(), a.id.clone()), a.media_type.clone()))
}

fn download(panel: &mut Panel, key: (String, String), media_type: String, tx: &mut Tx) {
    let generation = panel.history.generation;
    let address = files::attachment(key.1.clone());
    let show =
        move |panel: &mut Panel, contents: files::Contents, _: &mut Tx| {
            if generation != panel.history.generation {
                return;
            }
            let sent =
                match (contents, &panel.previews.cache) {
                    (Ok(bytes), Some(cache)) => Sent::Downloaded(Picture::Decoding(
                        cache.load_mime(bytes, &media_type, LARGEST, crate::PICTURE_SCALE),
                    )),
                    (Ok(_), None) => Sent::Failed("Images cannot be shown here.".to_owned()),
                    (Err(why), _) => Sent::Failed(why),
                };
            panel.history.images.insert(key, sent);
        };
    panel.ask(
        |request_id| {
            Message::Open(FileOpenMessage {
                request_id,
                address,
                ..FileOpenMessage::new()
            })
        },
        move |panel, answer, tx| {
            let file = replied(answer)
                .map_err(|failure| failure.say())
                .and_then(|reply| files::opened(Answer::Reply(reply), panel.daemon.daemon()));
            match file {
                Ok(file) => panel.previews.files.download(file, show),
                Err(why) => show(panel, Err(why), tx),
            }
        },
        tx,
    );
}
