use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use attn_protocol::{AttachmentDiscardMessage, AttachmentOwner, ChatPicture};
use attn_ui::Tokens;
use attn_ui::blocks::chat_pictures;
use attn_ui::glyph;
use attn_ui::system::{IconSize, icon_button, image_tile, tile_number};
use rune::{ClipboardImage, El, SurfaceFit, Tx};
use serde_json::Value;

use super::composer_md::picture_label;
use super::talk::{self, Attached};
use crate::State;
use crate::asks::attach::{self, Chunked, Uploaded, upload};
use crate::markdown::images::{self, CHAT_PICTURE_WIDTH, Pictures};

const SAID_HEIGHT: f32 = 210.0;
const SAID_LEAST: f32 = 24.0;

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
    let png: Arc<[u8]> = image.png().into();
    if png.len() > crate::scripts::PASTE_LIMIT {
        let said = format!(
            "The picture is {} MB, over the {} MB a chat takes",
            png.len().div_ceil(1024 * 1024),
            crate::scripts::PASTE_LIMIT / (1024 * 1024)
        );
        state.window.notify(said, tx);
        return;
    }
    let id = uuid::Uuid::new_v4().to_string();
    images::hold_chat(state, session, &id, png.clone());
    let (width, height) = image.size();
    let picture = ChatPicture {
        id: id.clone(),
        media_type: "image/png".into(),
        width: width.into(),
        height: height.into(),
    };
    talk::attach(state, session, picture);
    let (wanting, wanted) = (session.to_owned(), id.clone());
    let (sender, sent) = (session.to_owned(), id.clone());
    let file = Chunked {
        owner: AttachmentOwner {
            kind: "chat".into(),
            id: session.to_owned(),
        },
        id,
        name: "Pasted screenshot.png".into(),
        size: png.len() as u64,
        wanted: Box::new(move |state| talk::uploads(state, &wanting, &wanted)),
        read: Box::new(move |_, offset| {
            let start = (offset as usize).min(png.len());
            let end = (start + attach::CHUNK as usize).min(png.len());
            Ok(png[start..end].to_vec())
        }),
        ended: Box::new(move |state, how, tx| match how {
            Uploaded::Done => talk::uploaded(state, &sender, &sent, None, tx),
            Uploaded::Failed(why) => talk::uploaded(state, &sender, &sent, Some(why), tx),
            Uploaded::Unwanted => discard(state, &sent, tx),
        }),
    };
    upload(state, Rc::new(file), 0, tx);
}

pub(super) fn discard(state: &mut State, id: &str, tx: &mut Tx) {
    state.ask(
        |request_id| AttachmentDiscardMessage {
            request_id: Some(request_id),
            attachment_id: id.to_owned(),
            ..AttachmentDiscardMessage::new()
        },
        |_, _, _| {},
        tx,
    );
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
        .map(|Attached { number, picture }| {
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
                attach::TILE,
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
) -> HashMap<String, rune::Pixels> {
    (attached.iter())
        .filter_map(|held| {
            let shown = pictures.of_chat(session, &held.picture.id).flatten()?;
            Some((held.picture.id.clone(), shown.pixels().clone()))
        })
        .collect()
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
        .on_press_tx(move |state: &mut State, tx: &mut Tx| open(state, &pressed_in, &pressed, tx))
}
