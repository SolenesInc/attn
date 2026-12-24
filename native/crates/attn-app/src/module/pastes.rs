use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use attn_client::TileKey;
use attn_protocol::AttachmentOwner;
use attn_tile::{Called, Data};
use rune::{ClipboardImage, Tx};

use crate::State;
use crate::asks::attach::{Chunked, Uploaded, upload};

/// Pictures pasted into module screens' fields on their way to the home, and the commands each
/// screen ran meanwhile, by the screen.
#[derive(Default)]
pub(crate) struct Pastes {
    screens: HashMap<TileKey, Sending>,
}

#[derive(Default)]
struct Sending {
    uploading: HashSet<String>,
    failed: Vec<String>,
    waiting: Vec<Called<TileKey>>,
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
    let module = super::module_of(&state.facts, key).ok_or("the screen's module is gone")?;
    let id = uuid::Uuid::new_v4().to_string();
    let src = format!("pasted/{id}.png");
    let profile = state.facts.profiles.selected.clone();
    let (width, height) = image.size();
    let side = f32::from(u16::try_from(width.max(height)).unwrap_or(u16::MAX));
    (state.pictures).hold_module(&profile, &module, &src, png.clone(), side);
    let sending = state.module_pastes.screens.entry(key.clone()).or_default();
    sending.failed.clear();
    sending.uploading.insert(id.clone());
    let (at, sent) = (key.clone(), id.clone());
    let file = Chunked {
        owner: AttachmentOwner {
            kind: "module".into(),
            id: module,
        },
        id,
        name: src.clone(),
        size: png.len() as u64,
        wanted: Box::new(|_| true),
        read: Box::new(move |_, offset| {
            let start = (offset as usize).min(png.len());
            let end = (start + crate::asks::attach::CHUNK as usize).min(png.len());
            Ok(png[start..end].to_vec())
        }),
        ended: Box::new(move |state, how, tx| arrived(state, &at, &sent, how, tx)),
    };
    upload(state, Rc::new(file), 0, tx);
    Ok(src)
}

fn arrived(state: &mut State, key: &TileKey, id: &str, how: Uploaded, tx: &mut Tx) {
    let Some(sending) = state.module_pastes.screens.get_mut(key) else {
        return;
    };
    sending.uploading.remove(id);
    if let Uploaded::Failed(why) = how {
        let why = String::from(why);
        sending
            .failed
            .push(format!("a pasted picture did not reach the home: {why}"));
    }
    if !sending.uploading.is_empty() {
        return;
    }
    let waiting = std::mem::take(&mut sending.waiting);
    let failed = sending.failed.join("; ");
    if waiting.is_empty() && !failed.is_empty() {
        return;
    }
    state.module_pastes.screens.remove(key);
    for called in waiting {
        match failed.is_empty() {
            true => super::carry_out(state, called, tx),
            false => called.outcome.refused(failed.clone()),
        }
    }
}

impl Pastes {
    /// `called` back when the screen that ran it has no pasted picture on its way to the home.
    /// While one is, it waits; when one did not arrive, it is refused with the reason, once.
    pub(super) fn hold(&mut self, called: Called<TileKey>) -> Option<Called<TileKey>> {
        if called.unprompted {
            return Some(called);
        }
        let Some(sending) = self.screens.get_mut(&called.tile) else {
            return Some(called);
        };
        if !sending.uploading.is_empty() {
            sending.waiting.push(called);
            return None;
        }
        let why = sending.failed.join("; ");
        self.screens.remove(&called.tile);
        called.outcome.refused(why);
        None
    }
}
