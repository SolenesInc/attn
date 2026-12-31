use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::{AttachmentOwner, ChatPicture};
use attn_ui::Tokens;
use attn_ui::blocks::{chat_pictures, said_chip};
use attn_ui::glyph;
use attn_ui::system::{IconSize, icon_button, image_tile, tile_number};
use rune::{ClipboardImage, El, PillStyle, Pixels, SurfaceFit, Tx};
use serde_json::Value;

use super::composer_md::{self, picture_label};
use super::talk::{self, Attached, Held};
use crate::State;
use crate::files::brought_name;
use crate::markdown::images::{self, CHAT_PICTURE_WIDTH, Pictures};
use crate::markdown::links::{Target, resolve};
use crate::requests::Failure;
use crate::uploads::{Chunked, TILE, Uploaded, discard_upload, read_chunk, upload};

const SAID_HEIGHT: f32 = 210.0;
const SAID_LEAST: f32 = 24.0;
const LINK: &str = "chat-picture:";

pub(super) fn of(value: &Value) -> Vec<ChatPicture> {
    (value.get("pictures").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|picture| serde_json::from_value(picture.clone()).ok())
        .collect()
}

pub(super) fn counted(count: usize) -> String {
    match count {
        1 => "1 picture".to_owned(),
        count => format!("{count} pictures"),
    }
}

pub(super) fn add(state: &mut State, session: &str, image: &ClipboardImage, tx: &mut Tx) {
    talk::clear_refused(state, session);
    let png: Arc<[u8]> = image.png().into();
    if png.len() > crate::scripts::PASTE_LIMIT {
        let said = format!(
            "The picture is {} MB, over the {} MB a chat takes",
            png.len().div_ceil(1024 * 1024),
            crate::scripts::PASTE_LIMIT / (1024 * 1024)
        );
        talk::refuse(state, session, "Could not attach the picture", said);
        state.tick(tx);
        return;
    }
    let (width, height) = image.size();
    let held = hold(state, session, png, (width.into(), height.into()));
    talk::uploading(state, session, &held.picture.id);
    talk::attach(state, session, held);
}

/// A new picture of the chat, drawn from `png`.
pub(super) fn hold(
    state: &mut State,
    session: &str,
    png: Arc<[u8]>,
    (width, height): (i64, i64),
) -> Held {
    let id = uuid::Uuid::new_v4().to_string();
    images::hold_chat(state, session, &id, png.clone());
    let picture = ChatPicture {
        id,
        media_type: "image/png".into(),
        width,
        height,
    };
    Held {
        picture,
        png: Some(png),
    }
}

/// Uploads a picture its chat's composer holds, from `path`, so a message can name it.
pub(super) fn send_up(
    state: &mut State,
    session: &str,
    (id, path): (String, PathBuf),
    tx: &mut Tx,
) {
    let (wanting, wanted) = (session.to_owned(), id.clone());
    let (sender, sent) = (session.to_owned(), id.clone());
    let file = Chunked {
        owner: AttachmentOwner {
            kind: attn_protocol::AttachmentOwnerKind::Chat,
            id: session.to_owned(),
        },
        id,
        name: "Pasted screenshot.png".into(),
        size: path.metadata().map_or(0, |meta| meta.len()),
        wanted: Box::new(move |state| talk::uploads(state, &wanting, &wanted)),
        read: Box::new(move |offset| read_chunk(&path, offset)),
        ended: Box::new(move |state, how, tx| {
            if !talk::transfer_ended(state, &sender, &sent) {
                return;
            }
            match how {
                Uploaded::Done => talk::uploaded(state, &sender, &sent, None, tx),
                Uploaded::Failed(Failure::Lost(_)) => {}
                Uploaded::Failed(Failure::Refused(why)) => {
                    talk::uploaded(state, &sender, &sent, Some(why), tx)
                }
                Uploaded::Unwanted => discard_upload(state, &sent, tx),
            }
        }),
    };
    upload(state, Rc::new(file), 0, tx);
}

/// The pictures and files that go with the next message, each with the button that takes it off.
pub(super) fn tray(
    (pane, session): (&str, &str),
    attached: &[Attached],
    pictures: &Pictures,
    files: Vec<El>,
    t: &Tokens,
) -> Option<El> {
    let tiles: Vec<El> = (attached.iter())
        .map(|Attached { number, held }| {
            let picture = &held.picture;
            let name = picture_label(*number);
            let (owner, id) = (session.to_owned(), picture.id.clone());
            let remove = icon_button(
                format!("tile.{pane}.chat.picture.{}.remove", picture.id),
                format!("Remove {}", name.to_lowercase()),
                glyph::TIMES,
                IconSize::Small,
            )
            .on_press(move |state: &mut State| talk::detach(state, &owner, &id))
            .build(t);
            tile(
                (pane, session),
                picture,
                (&name, (attached.len() > 1).then_some(*number)),
                pictures,
                TILE,
                Some(remove.into()),
                t,
            )
        })
        .chain(files)
        .collect();
    (!tiles.is_empty()).then(|| {
        chat_pictures(tiles)
            .key(format!("tile.{pane}.chat.attached"))
            .role("list")
            .label("Attached to your message")
    })
}

pub(super) fn said(
    (pane, session): (&str, &str),
    sent: &[ChatPicture],
    pictures: &Pictures,
    t: &Tokens,
) -> Option<El> {
    let tiles: Vec<El> = (sent.iter().enumerate())
        .map(|(i, picture)| {
            let number = i + 1;
            tile(
                (pane, session),
                picture,
                (&picture_label(number), (sent.len() > 1).then_some(number)),
                pictures,
                said_size(picture),
                None,
                t,
            )
        })
        .collect();
    (!tiles.is_empty()).then(|| chat_pictures(tiles).role("list").label("Pictures"))
}

pub(super) fn thumbnails(
    session: &str,
    attached: &[Attached],
    pictures: &Pictures,
) -> HashMap<String, Pixels> {
    (attached.iter())
        .filter_map(|attached| {
            let id = &attached.held.picture.id;
            Some((id.clone(), thumbnail(session, id, pictures)?))
        })
        .collect()
}

pub(super) fn thumbnail(session: &str, id: &str, pictures: &Pictures) -> Option<Pixels> {
    let shown = pictures.of_chat(session, id).flatten()?;
    Some(shown.pixels().clone())
}

/// A sent message's words, with a link where they name one of its pictures.
pub(super) fn linked(text: &str, sent: &[ChatPicture]) -> String {
    composer_md::link_pictures(text, sent.len(), |index| {
        format!("{LINK}{}", sent[index].id)
    })
}

pub(super) fn in_link(href: &str) -> Option<&str> {
    href.strip_prefix(LINK)
}

/// Which links of a sent message draw as chips: its pictures and the files brought for it.
pub(super) fn link_chips(
    session: &str,
    sent: &[ChatPicture],
    pictures: &Pictures,
    t: &Tokens,
) -> impl Fn(&str) -> Option<(PillStyle, Option<Pixels>)> + 'static {
    let chip = said_chip(t);
    let shown: HashMap<String, Pixels> = (sent.iter())
        .filter_map(|picture| {
            let id = &picture.id;
            Some((id.clone(), thumbnail(session, id, pictures)?))
        })
        .collect();
    move |href| match (in_link(href), resolve("", href)) {
        (Some(id), _) => Some((chip, shown.get(id).cloned())),
        (None, Some(Target::Local(path))) => brought_name(&path).map(|_| (chip, None)),
        _ => None,
    }
}

pub(super) fn open(state: &mut State, session: &str, id: &str, tx: &mut Tx) {
    match state.pictures.of_chat(session, id).flatten() {
        Some(image) => images::show(state, image, "Picture", tx),
        None => images::read_chat(state, session, id, tx),
    }
}

fn said_size(picture: &ChatPicture) -> (f32, f32) {
    let (w, h) = (picture.width.max(1) as f32, picture.height.max(1) as f32);
    let scale = (CHAT_PICTURE_WIDTH / w).min(SAID_HEIGHT / h).min(1.0);
    ((w * scale).max(SAID_LEAST), (h * scale).max(SAID_LEAST))
}

fn tile(
    (pane, session): (&str, &str),
    picture: &ChatPicture,
    (name, number): (&str, Option<usize>),
    pictures: &Pictures,
    size: (f32, f32),
    remove: Option<El>,
    t: &Tokens,
) -> El {
    let shown = pictures.of_chat(session, &picture.id).flatten();
    let frame = shown.as_ref().map(|image| {
        rune::el()
            .role("image")
            .label(name.to_owned())
            .size(size.0, size.1)
            .pixels_fit(image.pixels(), SurfaceFit::Fill)
    });
    let (drawn_in, drawn) = (session.to_owned(), picture.id.clone());
    let (pressed_in, pressed) = (session.to_owned(), picture.id.clone());
    let key = format!("tile.{pane}.chat.picture.{}", picture.id);
    image_tile(key, name, frame, size, remove, t)
        .children(number.map(|number| tile_number(number, t)))
        .on_layout_tx(move |state: &mut State, _, tx: &mut Tx| {
            images::want_chat(state, &drawn_in, &drawn, tx)
        })
        .on_press(move |state: &mut State, tx: &mut Tx| open(state, &pressed_in, &pressed, tx))
}
