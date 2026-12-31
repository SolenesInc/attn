use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use attn_client::TileKey;
use attn_protocol::AttachmentOwner;
use attn_tile::{Called, Data};
use rune::{ClipboardImage, Tx};

use crate::State;
use crate::uploads::{Chunked, Uploaded, read_png, upload};

/// Pictures pasted into module screens' fields that are on their way to the home or did not reach
/// it, by the id in their `src`, and the commands that wait for one.
#[derive(Default)]
pub(crate) struct Pastes {
    pictures: HashMap<String, Picture>,
    waiting: Vec<Called<TileKey>>,
}

struct Picture {
    screen: TileKey,
    failed: Option<String>,
}

/// What a field's `onPaste` hears of `image`, pasted into the module screen at `key`: its size
/// and `src`, the name it has in the module's files folder, where the app sends it; or why it
/// sends none. `ui.image` draws `src` from the bytes the app holds.
pub(crate) fn pasted(
    state: &mut State,
    key: &TileKey,
    image: &ClipboardImage,
    tx: &mut Tx,
) -> Vec<(&'static str, Data)> {
    let (width, height) = image.size();
    let mut pasted = vec![
        ("kind", Data::from("image")),
        ("width", Data::Integer(width.into())),
        ("height", Data::Integer(height.into())),
    ];
    match send(state, key, image, tx) {
        Ok(src) => pasted.push(("src", Data::from(src))),
        Err(why) => pasted.push(("error", Data::from(why))),
    }
    pasted
}

fn send(
    state: &mut State,
    key: &TileKey,
    image: &ClipboardImage,
    tx: &mut Tx,
) -> Result<String, String> {
    let png: Arc<[u8]> = image.png().into();
    if png.len() > crate::scripts::PASTE_LIMIT {
        return Err(format!(
            "the image is {} MB, over the {} MB a screen takes",
            png.len().div_ceil(1024 * 1024),
            crate::scripts::PASTE_LIMIT / (1024 * 1024)
        ));
    }
    let module = super::module_of(state, key).ok_or("the screen's module is gone")?;
    let id = uuid::Uuid::new_v4().to_string();
    let src = format!("pasted/{id}.png");
    let profile = state.facts.profiles.selected.clone();
    let (width, height) = image.size();
    let side = f32::from(u16::try_from(width.max(height)).unwrap_or(u16::MAX));
    (state.pictures).hold_module(&profile, &module, &src, png.clone(), side);
    let picture = Picture {
        screen: key.clone(),
        failed: None,
    };
    state.module_pastes.pictures.insert(id.clone(), picture);
    let sent = id.clone();
    let file = Chunked {
        owner: AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::Module,
            id: module,
        },
        id,
        name: src.clone(),
        size: png.len() as u64,
        wanted: Box::new(|_| true),
        read: read_png(png),
        ended: Box::new(move |state, how, tx| arrived(state, &sent, how, tx)),
    };
    upload(state, Rc::new(file), 0, tx);
    Ok(src)
}

fn arrived(state: &mut State, id: &str, how: Uploaded, tx: &mut Tx) {
    let pastes = &mut state.module_pastes;
    match how {
        Uploaded::Failed(why) => {
            if let Some(picture) = pastes.pictures.get_mut(id) {
                let why = String::from(why);
                picture.failed = Some(format!("a pasted picture did not reach the home: {why}"));
            }
        }
        _ => {
            pastes.pictures.remove(id);
        }
    }
    for called in std::mem::take(&mut pastes.waiting) {
        super::carry_out(state, called, tx);
    }
}

impl Pastes {
    /// `called` back when it names no pasted picture that the home lacks. One that names a picture
    /// on its way waits for it, and one that names a picture that did not arrive is refused with
    /// the reason. A screen's writes keep their order: one waits behind an earlier one that waits.
    pub(super) fn hold(&mut self, called: Called<TileKey>) -> Option<Called<TileKey>> {
        let named: Vec<&Picture> = (self.pictures.iter())
            .filter(|(id, _)| names(&called, id))
            .map(|(_, picture)| picture)
            .collect();
        let behind = called.write.is_some()
            && (self.waiting.iter()).any(|w| w.write.is_some() && w.tile == called.tile);
        if behind || named.iter().any(|picture| picture.failed.is_none()) {
            self.waiting.push(called);
            return None;
        }
        let why: Vec<&str> = (named.iter())
            .filter_map(|picture| picture.failed.as_deref())
            .collect();
        if why.is_empty() {
            return Some(called);
        }
        called.outcome.refused(why.join("; "));
        None
    }

    pub(crate) fn moved(&mut self, moves: &[(TileKey, TileKey)]) {
        let screens = (self.pictures.values_mut()).map(|picture| &mut picture.screen);
        for screen in screens.chain(self.waiting.iter_mut().map(|called| &mut called.tile)) {
            if let Some((_, to)) = moves.iter().find(|(from, _)| from == screen) {
                *screen = to.clone();
            }
        }
    }

    /// Forgets the pictures that did not arrive of every screen not in `keep`.
    pub(crate) fn keep_only(&mut self, keep: &HashSet<TileKey>) {
        (self.pictures).retain(|_, p| p.failed.is_none() || keep.contains(&p.screen));
    }
}

fn names(called: &Called<TileKey>, id: &str) -> bool {
    let puts = called.write.as_ref().and_then(|change| {
        let value = change.value.as_ref()?;
        Some(says(value, id) || change.path.iter().any(|part| part.contains(id)))
    });
    says(&called.args, id) || puts.unwrap_or(false)
}

fn says(data: &Data, id: &str) -> bool {
    match data {
        Data::String(text) => text.contains(id),
        Data::List(items) => items.iter().any(|item| says(item, id)),
        Data::Map(fields) => {
            (fields.iter()).any(|(key, value)| key.contains(id) || says(value, id))
        }
        Data::Nil | Data::Bool(_) | Data::Integer(_) | Data::Number(_) => false,
    }
}
